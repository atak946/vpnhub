import Foundation
import NetworkExtension

/// OpenVPN profili için tünel: OpenVPN 3 çekirdeği (ovpnglue) uzantının içinde çalışır.
///
/// Çekirdek sistem ayarlarına dokunmaz ("tun builder"): sunucunun gönderdiği adres, rota ve
/// DNS bilgisini `establish` callback'iyle verir; burada NEPacketTunnelNetworkSettings'e
/// çevrilir. Paketler socketpair üzerinden ham IP olarak (AF başlığı olmadan) taşınır.
///
/// Kimlik bilgileri (şifre, OTP cevabı) uygulamadan startTunnel seçenekleriyle gelir; çekirdeğin
/// loglarına yazılmaz, yine de LogRing'de maskelenir.
final class OpenVPNTunnel {
    static let protocolName = "openvpn"
    /// Sunucu dinamik challenge (CRV1) istediğinde hata mesajının başı; uygulama bunu yakalar,
    /// kullanıcıya sorar ve cevapla yeniden bağlanır.
    static let challengeMarker = "OVPN_DYNAMIC_CHALLENGE "

    private static let socketBufferBytes: Int32 = 4 * 1024 * 1024
    private static let maxPacket = 65536
    private static let settingsTimeoutSeconds = 15
    private static let stopTimeout: TimeInterval = 5

    private unowned let provider: PacketTunnelProvider
    private let queue = DispatchQueue(label: "com.vpnhub.tunnel.openvpn")
    private var session: OpaquePointer?
    private var bridgeFd: Int32 = -1
    private var readSource: DispatchSourceRead?
    private var startCompletion: ((Error?) -> Void)?
    private var connectedOnce = false
    private var stopping = false
    private var challenge: String?
    private var authFailure: String?
    private var userRoutes: [String] = []
    private var userDomains: [String] = []
    private let finished = DispatchSemaphore(value: 0)

    init(provider: PacketTunnelProvider) {
        self.provider = provider
    }

    // MARK: - Yaşam döngüsü

    func start(options: [String: NSObject], completionHandler: @escaping (Error?) -> Void) {
        func opt(_ k: String) -> String? { (options[k] as? String).flatMap { $0.isEmpty ? nil : $0 } }
        guard let config = opt("config") else {
            return completionHandler(PacketTunnelProvider.TunnelError.missingOption.error(
                "Bağlantı bilgisi eksik: OpenVPN profili. Uygulamadan yeniden bağlanın."))
        }
        let creds = Credentials(
            username: opt("username"), password: opt("password"), response: opt("response"),
            dynamicCookie: opt("dynamic_cookie"), keyPassword: opt("key_password"))
        userRoutes = PacketTunnelProvider.csv(opt("routes"))
        userDomains = PacketTunnelProvider.csv(opt("dnsDomains"))
        let profile = opt("profile_name") ?? opt("profile_id") ?? "VPN"

        provider.logs.setSecrets([creds.password, creds.response, creds.dynamicCookie, creds.keyPassword].compactMap { $0 })
        startCompletion = completionHandler
        provider.record("== \(profile) bağlanıyor (OpenVPN)")
        Thread.detachNewThread { [self] in run(config: config, creds: creds) }
    }

    func stop(completionHandler: @escaping () -> Void) {
        queue.sync { stopping = true }
        if let s = session { ovg_stop(s) }
        DispatchQueue.global().async { [self] in
            _ = finished.wait(timeout: .now() + Self.stopTimeout)
            completionHandler()
        }
    }

    func reconnect() {
        if let s = session { ovg_reconnect(s) }
    }

    /// Ağ yok: bağlantı zaman aşımı saymadan bekler
    func pause() {
        if let s = session { ovg_pause(s) }
    }

    func resume() {
        if let s = session { ovg_resume(s) }
    }

    private struct Credentials {
        let username: String?
        let password: String?
        let response: String?
        let dynamicCookie: String?
        let keyPassword: String?
    }

    /// Çekirdek thread'i: bağlanır, oturum bitene kadar bloklanır
    private func run(config: String, creds: Credentials) {
        defer { finished.signal() }
        var err = [CChar](repeating: 0, count: 1024)
        let ctx = Unmanaged.passUnretained(self).toOpaque()

        let created: OpaquePointer? = withOptionalCString(creds.username) { user in
            withOptionalCString(creds.password) { pass in
                withOptionalCString(creds.response) { resp in
                    withOptionalCString(creds.dynamicCookie) { cookie in
                        withOptionalCString(creds.keyPassword) { keyPass in
                            config.withCString { cfg in
                                var params = ovg_params(
                                    config: cfg, username: user, password: pass, response: resp,
                                    dynamic_cookie: cookie, key_password: keyPass,
                                    log: ovpnLogCallback, establish: ovpnEstablishCallback,
                                    event: ovpnEventCallback, ctx: ctx)
                                return ovg_new(&params, &err, Int32(err.count))
                            }
                        }
                    }
                }
            }
        }
        guard let s = created else {
            return finishStart(error: "OpenVPN profili kullanılamadı: \(String(cString: err))")
        }
        queue.sync { session = s }
        if queue.sync(execute: { stopping }) {
            ovg_free(s)
            queue.sync { session = nil }
            return finishStart(error: "İptal edildi")
        }

        err = [CChar](repeating: 0, count: 1024)
        let rc = ovg_run(s, &err, Int32(err.count))
        let detail = String(cString: err)
        provider.record("== OpenVPN oturumu bitti (\(rc == 0 ? "durduruldu" : detail))")

        queue.sync {
            session = nil
            closeBridge()
        }
        ovg_free(s)
        provider.logs.setSecrets([])

        let (wasConnected, stopped) = queue.sync { (connectedOnce, stopping) }
        if !wasConnected {
            return finishStart(error: startFailureMessage(detail))
        }
        guard !stopped else { return }
        provider.stopObservingNetwork()
        let reason = authFailure ?? (detail.isEmpty ? "Sunucu bağlantıyı sonlandırdı." : detail)
        provider.cancelTunnelWithError(PacketTunnelProvider.TunnelError.mainLoopEnded.error("OpenVPN bağlantısı kapandı: \(reason)"))
    }

    private func startFailureMessage(_ detail: String) -> String {
        if let challenge { return Self.challengeMarker + challenge }
        if let authFailure { return "Kimlik doğrulama başarısız: \(authFailure)" }
        let last = provider.logs.lastMatching(PacketTunnelProvider.looksLikeError).map { " (\($0))" } ?? ""
        return "OpenVPN bağlantısı kurulamadı: \(detail.isEmpty ? "bilinmeyen hata" : detail)\(last)"
    }

    /// startTunnel'ın completion'ı bir kez çağrılır
    private func finishStart(error message: String?) {
        let completion: ((Error?) -> Void)? = queue.sync {
            defer { startCompletion = nil }
            return startCompletion
        }
        guard let completion else { return }
        if let message {
            provider.record("hata: \(message.hasPrefix(Self.challengeMarker) ? "sunucu ek doğrulama istiyor" : message)")
            provider.logs.setSecrets([])
            completion(PacketTunnelProvider.TunnelError.connectFailed.error(message))
        } else {
            completion(nil)
        }
    }

    // MARK: - Çekirdek callback'leri

    fileprivate func onLog(_ line: String) {
        provider.record(line)
    }

    fileprivate func onEvent(name: String, info: String, error: Bool, fatal: Bool) {
        switch name {
        case "CONNECTED":
            let first = queue.sync { () -> Bool in
                defer { connectedOnce = true }
                return !connectedOnce
            }
            provider.record("== tünel kuruldu")
            if first {
                finishStart(error: nil)
                provider.observeNetwork()
            } else {
                provider.didReconnect()
            }
        case "RECONNECTING":
            provider.reasserting = true
        case "DYNAMIC_CHALLENGE":
            queue.sync { challenge = info }
        case "AUTH_FAILED":
            queue.sync { authFailure = info.isEmpty ? "sunucu kullanıcı adı ya da şifreyi kabul etmedi" : info }
        default:
            if error || fatal { provider.record("\(name): \(info)") }
        }
    }

    /// Ayarları uygular ve paket köprüsünü kurar. Dönüş: çekirdeğe verilecek fd ya da -1.
    fileprivate func onEstablish(_ json: String) -> Int32 {
        guard let data = json.data(using: .utf8),
              let pushed = try? JSONDecoder().decode(PushedSettings.self, from: data) else {
            provider.record("hata: sunucu ayarları okunamadı")
            return -1
        }
        let settings = networkSettings(pushed)
        let done = DispatchSemaphore(value: 0)
        var applyError: Error?
        provider.setTunnelNetworkSettings(settings) { error in
            applyError = error
            done.signal()
        }
        if done.wait(timeout: .now() + .seconds(Self.settingsTimeoutSeconds)) == .timedOut {
            provider.record("hata: macOS tünel ayarlarını zamanında uygulamadı")
            return -1
        }
        if let applyError {
            provider.record("hata: macOS tünel ayarlarını kabul etmedi: \(applyError.localizedDescription)")
            return -1
        }
        return queue.sync { openBridge() }
    }

    // MARK: - Ağ ayarları

    struct Prefix: Decodable {
        let address: String
        let prefix: Int
        let ipv6: Bool
    }

    struct PushedSettings: Decodable {
        let remote: String
        let remote_ipv6: Bool
        let addresses: [Prefix]
        let reroute_ipv4: Bool
        let reroute_ipv6: Bool
        let routes: [Prefix]
        let excluded_routes: [Prefix]
        let dns_servers: [String]
        let search_domains: [String]
        let split_domains: [String]
        let mtu: Int
    }

    /// Rota ve DNS kararı openconnect yoluyla aynı (PacketTunnelProvider.networkSettings):
    /// kullanıcının split listesi > sunucunun rotaları > tüm trafik; DNS alan adları da öyle.
    private func networkSettings(_ p: PushedSettings) -> NEPacketTunnelNetworkSettings {
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: p.remote.isEmpty ? "127.0.0.1" : p.remote)

        let v4 = p.addresses.filter { !$0.ipv6 }
        let fullTunnel = userRoutes.isEmpty && p.reroute_ipv4
        let servers = p.dns_servers.filter { !$0.contains(":") }
        if !v4.isEmpty {
            let ipv4 = NEIPv4Settings(addresses: v4.map(\.address), subnetMasks: v4.map { Self.mask($0.prefix) })
            if fullTunnel {
                ipv4.includedRoutes = [NEIPv4Route.default()]
            } else {
                let specs = userRoutes.isEmpty ? p.routes.filter { !$0.ipv6 }.map { "\($0.address)/\($0.prefix)" } : userRoutes
                var routes = specs.compactMap(PacketTunnelProvider.route)
                let covered = Set(routes.map { "\($0.destinationAddress)/\($0.destinationSubnetMask)" })
                for dns in servers where !covered.contains("\(dns)/255.255.255.255") {
                    routes.append(NEIPv4Route(destinationAddress: dns, subnetMask: "255.255.255.255"))
                }
                ipv4.includedRoutes = routes
            }
            let excluded = p.excluded_routes.filter { !$0.ipv6 }.compactMap { PacketTunnelProvider.route("\($0.address)/\($0.prefix)") }
            if !excluded.isEmpty { ipv4.excludedRoutes = excluded }
            settings.ipv4Settings = ipv4
        }

        let v6 = p.addresses.filter(\.ipv6)
        if !v6.isEmpty {
            let ipv6 = NEIPv6Settings(addresses: v6.map(\.address), networkPrefixLengths: v6.map { NSNumber(value: $0.prefix) })
            if userRoutes.isEmpty {
                if p.reroute_ipv6 {
                    ipv6.includedRoutes = [NEIPv6Route.default()]
                } else {
                    ipv6.includedRoutes = p.routes.filter(\.ipv6).map {
                        NEIPv6Route(destinationAddress: $0.address, networkPrefixLength: NSNumber(value: $0.prefix))
                    }
                }
            }
            settings.ipv6Settings = ipv6
        }

        if !servers.isEmpty {
            let dns = NEDNSSettings(servers: servers)
            let match: [String]
            if !userDomains.isEmpty {
                match = userDomains
            } else if !p.split_domains.isEmpty {
                match = p.split_domains
            } else if fullTunnel || p.search_domains.isEmpty {
                match = [""]
            } else {
                match = p.search_domains
            }
            dns.matchDomains = match
            if !p.search_domains.isEmpty { dns.searchDomains = p.search_domains }
            settings.dnsSettings = dns
            provider.record("DNS: \(servers.joined(separator: ", ")) → \(match == [""] ? "tüm sorgular" : match.joined(separator: ", "))")
        }
        if p.mtu > 0 { settings.mtu = NSNumber(value: p.mtu) }
        let addr = v4.first.map { "\($0.address)/\($0.prefix)" } ?? "-"
        provider.record("tünel ayarları: ip=\(addr) \(fullTunnel ? "tüm trafik" : "rotalar=" + (userRoutes.isEmpty ? p.routes.map { "\($0.address)/\($0.prefix)" } : userRoutes).joined(separator: ","))")
        return settings
    }

    private static func mask(_ prefix: Int) -> String {
        let len = UInt32(max(0, min(32, prefix)))
        let m: UInt32 = len == 0 ? 0 : UInt32.max << (32 - len)
        return [24, 16, 8, 0].map { String((m >> UInt32($0)) & 0xff) }.joined(separator: ".")
    }

    // MARK: - Paket köprüsü (queue üzerinde)

    private func openBridge() -> Int32 {
        closeBridge()
        var fds: [Int32] = [-1, -1]
        guard socketpair(AF_UNIX, SOCK_DGRAM, 0, &fds) == 0 else {
            provider.record("hata: paket köprüsü kurulamadı (socketpair: \(errno))")
            return -1
        }
        for fd in fds {
            var size = Self.socketBufferBytes
            setsockopt(fd, SOL_SOCKET, SO_SNDBUF, &size, socklen_t(MemoryLayout<Int32>.size))
            setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &size, socklen_t(MemoryLayout<Int32>.size))
        }
        bridgeFd = fds[1]
        _ = fcntl(bridgeFd, F_SETFL, fcntl(bridgeFd, F_GETFL) | O_NONBLOCK)
        let fd = bridgeFd
        let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: queue)
        source.setEventHandler { [weak self] in self?.drainFromCore(fd) }
        source.setCancelHandler { close(fd) }
        source.resume()
        readSource = source
        readFromSystem(fd)
        // fds[0] çekirdeğindir; o kapatır
        return fds[0]
    }

    private func closeBridge() {
        readSource?.cancel()
        readSource = nil
        bridgeFd = -1
    }

    /// Çekirdek -> macOS. Paketin ilk nibble'ı IP sürümüdür.
    private func drainFromCore(_ fd: Int32) {
        var packets: [Data] = []
        var protocols: [NSNumber] = []
        var buf = [UInt8](repeating: 0, count: Self.maxPacket)
        while true {
            let n = recv(fd, &buf, buf.count, 0)
            if n <= 0 { break }
            let af = (buf[0] >> 4) == 6 ? AF_INET6 : AF_INET
            packets.append(Data(buf[0..<n]))
            protocols.append(NSNumber(value: af))
        }
        if !packets.isEmpty { provider.packetFlow.writePackets(packets, withProtocols: protocols) }
    }

    /// macOS -> çekirdek. Köprü değişince (yeniden bağlanma) eski döngü kendiliğinden biter.
    private func readFromSystem(_ fd: Int32) {
        provider.packetFlow.readPackets { [weak self] packets, _ in
            guard let self else { return }
            let current = self.queue.sync { self.bridgeFd }
            guard current == fd else { return }
            for packet in packets {
                packet.withUnsafeBytes { _ = send(fd, $0.baseAddress, packet.count, 0) }
            }
            self.readFromSystem(fd)
        }
    }
}

/// Boş ya da nil değer için NULL geçer
private func withOptionalCString<R>(_ s: String?, _ body: (UnsafePointer<CChar>?) -> R) -> R {
    guard let s, !s.isEmpty else { return body(nil) }
    return s.withCString { body($0) }
}

private func ovpnTunnel(_ ctx: UnsafeMutableRawPointer?) -> OpenVPNTunnel? {
    ctx.map { Unmanaged<OpenVPNTunnel>.fromOpaque($0).takeUnretainedValue() }
}

private let ovpnLogCallback: ovg_log_fn = { ctx, line in
    guard let line else { return }
    ovpnTunnel(ctx)?.onLog(String(cString: line))
}

private let ovpnEstablishCallback: ovg_establish_fn = { ctx, json in
    guard let json, let tunnel = ovpnTunnel(ctx) else { return -1 }
    return tunnel.onEstablish(String(cString: json))
}

private let ovpnEventCallback: ovg_event_fn = { ctx, name, info, error, fatal in
    ovpnTunnel(ctx)?.onEvent(
        name: name.map { String(cString: $0) } ?? "",
        info: info.map { String(cString: $0) } ?? "",
        error: error != 0, fatal: fatal != 0)
}
