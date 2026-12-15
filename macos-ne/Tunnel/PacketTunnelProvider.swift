import Foundation
import NetworkExtension
import SystemConfiguration
import os.log

/// openconnect'i sandbox'lı ağ uzantısında çalıştırır (süreç macOS tarafından root olarak,
/// ama App Sandbox içinde başlatılır: dosya sistemine ve başka programlara erişemez).
/// Kimlik doğrulama uygulamada (kullanıcı yetkisinde) yapılır; buraya sadece cookie gelir.
///
/// Paket yolu: macOS <-> packetFlow <-> socketpair <-> openconnect (ocglue.c).
/// openconnect macOS'ta tün fd'sindeki her paketin başına 4 bayt htonl(AF_*) bekler.
final class PacketTunnelProvider: NEPacketTunnelProvider {
    private let osLog = OSLog(subsystem: "com.vpnhub.app.tunnel", category: "tunnel")
    let logs = LogRing()
    private var session: OpaquePointer?
    private var bridgeFd: Int32 = -1
    private var readSource: DispatchSourceRead?
    private var cancelled = false
    private let ioQueue = DispatchQueue(label: "com.vpnhub.tunnel.io")
    private var networkMonitor: NetworkMonitor?
    private let networkGate = NetworkGate()
    private var networkAvailable = true
    private var networkGeneration = 0
    private var retryingSince: Date?
    private var awaitingReconnect = false
    /// OpenVPN profili: openconnect yerine OpenVPN 3 çekirdeği (OpenVPNTunnel.swift)
    private var openvpn: OpenVPNTunnel?

    private static let afHeaderLen = 4
    private static let socketBufferBytes: Int32 = 4 * 1024 * 1024
    private static let maxPacket = 65536
    static let errorDomain = "com.vpnhub.tunnel"
    /// Ağ kısa sürede birkaç kez değişebilir (Wi-Fi geçişi): son değişiklikten sonra beklenir
    private static let networkSettleDelay: DispatchTimeInterval = .milliseconds(300)

    /// openconnect denemeler arasını giderek uzatır; internet dönünce beklememek için uyurken dürtülür
    private static let retryDelay: DispatchTimeInterval = .seconds(2)
    /// Bu süre dolunca dürtme biter, openconnect tüneli kapatır ve uygulama baştan bağlanır
    private static let retryLimit: TimeInterval = 10 * 60

    enum TunnelError: Int {
        case missingOption = 1
        case connectFailed
        case noGateway
        case bridge
        case settings
        case mainLoopEnded

        func error(_ message: String) -> NSError {
            NSError(domain: PacketTunnelProvider.errorDomain, code: rawValue,
                    userInfo: [NSLocalizedDescriptionKey: message])
        }
    }

    // MARK: - Yaşam döngüsü

    override func startTunnel(options: [String: NSObject]?, completionHandler: @escaping (Error?) -> Void) {
        func opt(_ k: String) -> String? { (options?[k] as? String).flatMap { $0.isEmpty ? nil : $0 } }
        func missing(_ k: String) -> NSError {
            TunnelError.missingOption.error("Bağlantı bilgisi eksik: \(k). Uygulamadan yeniden bağlanın.")
        }
        if opt("protocol") == OpenVPNTunnel.protocolName {
            cancelled = false
            let tunnel = OpenVPNTunnel(provider: self)
            openvpn = tunnel
            return tunnel.start(options: options ?? [:], completionHandler: completionHandler)
        }
        guard let url = opt("url") else { return fail(missing("url"), completionHandler) }
        guard let cookie = opt("cookie") else { return fail(missing("cookie"), completionHandler) }
        guard let proto = opt("protocol") else { return fail(missing("protocol"), completionHandler) }
        guard let cert = opt("servercert") else { return fail(missing("servercert"), completionHandler) }
        let userRoutes = Self.csv(opt("routes"))
        let userDomains = Self.csv(opt("dnsDomains"))
        let profile = opt("profile_name") ?? opt("profile_id") ?? "VPN"

        logs.setSecret(cookie)
        cancelled = false
        record("== \(profile) bağlanıyor: \(url) (\(proto))")

        ioQueue.async { [self] in
            var err = [CChar](repeating: 0, count: 512)
            let ctx = Unmanaged.passUnretained(self).toOpaque()
            guard let s = ocg_connect(proto, url, cookie, cert, logCallback, ctx, &err, Int32(err.count)) else {
                let detail = String(cString: err)
                let reason = logs.lastMatching(Self.looksLikeError).map { " (\($0))" } ?? ""
                return fail(TunnelError.connectFailed.error("Sunucuya tünel kurulamadı: \(detail)\(reason)"), completionHandler)
            }
            session = s
            ocg_set_reconnected_handler(s, reconnectedCallback)
            ocg_set_paused_handler(s, pausedCallback)
            guard let gateway = ocg_gateway_addr(s).map({ String(cString: $0) }) else {
                teardown()
                return fail(TunnelError.noGateway.error("Sunucunun IP adresi alınamadı"), completionHandler)
            }
            let settings = networkSettings(s, gateway: gateway, userRoutes: userRoutes, userDomains: userDomains)
            setTunnelNetworkSettings(settings) { [self] error in
                if let error {
                    teardown()
                    let msg = "macOS tünel ayarlarını kabul etmedi: \(error.localizedDescription)"
                    return fail(TunnelError.settings.error(msg), completionHandler)
                }
                do {
                    try startBridge(s)
                } catch {
                    teardown()
                    return fail(error as NSError, completionHandler)
                }
                record("== tünel kuruldu")
                completionHandler(nil)
                observeNetwork()
                Thread.detachNewThread { [self] in runMainLoop(s) }
            }
        }
    }

    override func stopTunnel(with reason: NEProviderStopReason, completionHandler: @escaping () -> Void) {
        record("== tünel kapatılıyor (sebep \(reason.rawValue))")
        cancelled = true
        stopObservingNetwork()
        if let tunnel = openvpn {
            openvpn = nil
            return tunnel.stop(completionHandler: completionHandler)
        }
        if let s = session { ocg_cancel(s) }
        // Ana döngü thread'i çıkınca kaynakları bırakır
        ioQueue.asyncAfter(deadline: .now() + 1) { completionHandler() }
    }

    override func handleAppMessage(_ messageData: Data, completionHandler: ((Data?) -> Void)?) {
        guard let req = try? JSONSerialization.jsonObject(with: messageData) as? [String: Any],
              req["cmd"] as? String == "logs" else {
            completionHandler?(nil)
            return
        }
        let since = (req["since"] as? NSNumber)?.uint64Value ?? 0
        let lines = logs.since(since).map { ["seq": $0.seq, "ts": $0.ts, "text": $0.text] as [String: Any] }
        completionHandler?(try? JSONSerialization.data(withJSONObject: ["lines": lines]))
    }

    private func fail(_ error: NSError, _ completion: (Error?) -> Void) {
        record("hata: \(error.localizedDescription)")
        logs.setSecret(nil)
        completion(error)
    }

    private func runMainLoop(_ s: OpaquePointer) {
        let rc = ocg_run(s)
        record("== openconnect ana döngüsü bitti (\(rc))")
        ioQueue.async { [self] in
            stopObservingNetwork()
            teardown()
            logs.setSecret(nil)
            guard !cancelled else { return }
            let reason = logs.lastMatching(Self.looksLikeError).map { " Son hata: \($0)" } ?? ""
            cancelTunnelWithError(TunnelError.mainLoopEnded.error("\(Self.describe(rc))\(reason)"))
        }
    }

    /// openconnect_mainloop dönüş kodları (negatif errno)
    private static func describe(_ rc: Int32) -> String {
        switch -rc {
        case EPERM: return "Sunucu oturumu reddetti (oturum süresi dolmuş ya da sonlandırılmış)."
        case EPIPE: return "Sunucu bağlantıyı sonlandırdı."
        case ETIMEDOUT, ECONNRESET, ECONNREFUSED: return "Sunucuya yeniden bağlanılamadı (zaman aşımı)."
        case EINTR: return "Bağlantı kesildi."
        default: return "VPN bağlantısı beklenmedik şekilde kapandı (kod \(rc))."
        }
    }

    static func looksLikeError(_ line: String) -> Bool {
        let l = line.lowercased()
        return !l.hasPrefix("==") && (l.contains("fail") || l.contains("error") || l.contains("denied") || l.contains("refused"))
    }

    private func teardown() {
        readSource?.cancel()
        readSource = nil
        if bridgeFd >= 0 { close(bridgeFd); bridgeFd = -1 }
        if let s = session { ocg_free(s); session = nil }
    }

    // MARK: - Ağ değişikliği

    /// Ağ değişince (Wi-Fi değişimi, uykudan uyanma, kablo) openconnect'in soketi eski
    /// arayüzde ölü kalır. Ağ gidince durum hemen "reasserting" olur ve çekirdek bekletilir;
    /// ağ gelince ya da değişince bağlantı hemen yeni ağdan kurulur.
    func observeNetwork() {
        ioQueue.async { [self] in
            guard !cancelled else { return }
            awaitingReconnect = false
            retryingSince = nil
            networkAvailable = true
            let monitor = NetworkMonitor(queue: ioQueue) { [weak self] in self?.networkChanged($0) }
            if !monitor.start() { record("hata: ağ değişiklikleri izlenemiyor (\(SCError()))") }
            networkMonitor = monitor
        }
    }

    func stopObservingNetwork() {
        networkGate.set(open: true)
        ioQueue.async { [self] in
            networkMonitor?.stop()
            networkMonitor = nil
        }
    }

    private func networkChanged(_ signature: NetworkMonitor.Signature) {
        guard session != nil || openvpn != nil, !cancelled else { return }
        networkGeneration += 1
        reasserting = true
        guard !signature.isEmpty else {
            record("== ağ bağlantısı yok, bekleniyor")
            networkAvailable = false
            networkGate.set(open: false)
            // Ölü soketler kapanır; openconnect ağ gelene kadar networkGate'te bekler
            if let s = session { ocg_reconnect(s) }
            openvpn?.pause()
            return
        }
        let generation = networkGeneration
        ioQueue.asyncAfter(deadline: .now() + Self.networkSettleDelay) { [self] in
            guard generation == networkGeneration, !cancelled else { return }
            let wasOffline = !networkAvailable
            networkAvailable = true
            record(wasOffline ? "== ağ geldi, yeniden bağlanılıyor" : "== ağ değişti, yeniden bağlanılıyor")
            if wasOffline {
                networkGate.set(open: true)
                openvpn?.resume()
            } else if let s = session {
                ocg_reconnect(s)
            } else {
                openvpn?.reconnect()
            }
        }
    }

    func didReconnect() {
        ioQueue.async { [self] in finishReconnect() }
    }

    /// openconnect ana döngü thread'inde: ağ yoksa gelene kadar bekletir
    fileprivate func waitForNetwork() {
        networkGate.waitUntilOpen()
    }

    /// Eski bağlantı kapandı. Ondan kalan paketler burada boşaltılır: "yeniden bağlandı" kanıtı
    /// sayılırlarsa tünel kopukken bağlı görünür.
    fileprivate func didPause() {
        ioQueue.async { [self] in
            guard !cancelled, bridgeFd >= 0 else { return }
            drainFromOpenconnect()
            awaitingReconnect = true
        }
    }

    /// openconnect kopmayı kendisi fark edip yeniden bağlanmaya başladığında haber vermez,
    /// sadece log yazar. Başarınca reconnected callback'i gelir.
    private static func looksLikeReconnecting(_ line: String) -> Bool {
        ["Read error on SSL session", "SSL negotiation with", "Failed to reconnect to"].contains { line.hasPrefix($0) }
    }

    private func connectionLost() {
        ioQueue.async { [self] in
            // networkMonitor: tünel kurulu ve kapatılmıyor
            guard networkMonitor != nil, !cancelled, !reasserting else { return }
            record("== bağlantı koptu, yeniden bağlanılıyor")
            reasserting = true
        }
    }

    /// Deneme başarısız oldu ve openconnect uykuya geçti: kısa süre sonra yeniden dene
    private func retrySoon() {
        ioQueue.async { [self] in
            let since = retryingSince ?? Date()
            retryingSince = since
            let generation = networkGeneration
            ioQueue.asyncAfter(deadline: .now() + Self.retryDelay) { [self] in
                guard let s = session, networkMonitor != nil, !cancelled, reasserting, networkAvailable,
                      generation == networkGeneration, Date().timeIntervalSince(since) < Self.retryLimit else { return }
                ocg_reconnect(s)
            }
        }
    }

    private func finishReconnect() {
        guard !cancelled, networkAvailable else { return }
        awaitingReconnect = false
        retryingSince = nil
        record("== yeniden bağlandı")
        reasserting = false
    }

    // MARK: - Ağ ayarları

    /// DNS kararı:
    /// - Kullanıcı alan adı verdiyse: sadece onlar VPN DNS'ine.
    /// - Sunucu split DNS gönderdiyse: sadece onlar.
    /// - Tam tünel (rota yok): tüm sorgular VPN DNS'ine ([""]); trafik zaten tünelden.
    /// - Split tünel, sunucu varsayılan alan adı gönderdiyse: sadece o alanlar. Böylece dış
    ///   adlar (ve VPN sunucusunun kendi adı, iç IP'ye çözülmesin diye) sistem DNS'inde kalır.
    /// - Split tünel, alan adı bilgisi yok: tüm sorgular VPN DNS'ine ([""]). Eski vpnc-script
    ///   de VPN DNS'ini öne alıyordu; NE'de geri düşüş olmadığından DNS sunucularına /32 rota
    ///   eklenir ki sorgular tünelden gidip cevap alsın.
    /// Her durumda VPN DNS sunucuları includedRoutes'ta bulunur.
    private func networkSettings(_ s: OpaquePointer, gateway: String, userRoutes: [String], userDomains: [String]) -> NEPacketTunnelNetworkSettings {
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: gateway)
        let addr = ocg_ip4_addr(s).map { String(cString: $0) } ?? "0.0.0.0"
        let mask = ocg_ip4_netmask(s).map { String(cString: $0) } ?? "255.255.255.255"
        let ipv4 = NEIPv4Settings(addresses: [addr], subnetMasks: [mask])

        // Öncelik: kullanıcının split tunnel listesi > sunucunun gönderdiği > tüm trafik
        let serverRoutes = list { ocg_split_include(s, $0) }
        let routeSpecs = userRoutes.isEmpty ? serverRoutes : userRoutes
        let fullTunnel = routeSpecs.isEmpty
        let servers = (0..<3).compactMap { ocg_dns(s, Int32($0)).map { String(cString: $0) } }
            .filter { !$0.contains(":") }

        if fullTunnel {
            ipv4.includedRoutes = [NEIPv4Route.default()]
        } else {
            var routes = routeSpecs.compactMap(Self.route)
            let covered = Set(routes.map { "\($0.destinationAddress)/\($0.destinationSubnetMask)" })
            for dns in servers where !covered.contains("\(dns)/255.255.255.255") {
                routes.append(NEIPv4Route(destinationAddress: dns, subnetMask: "255.255.255.255"))
            }
            ipv4.includedRoutes = routes
        }
        settings.ipv4Settings = ipv4

        let serverDomains = Self.words(ocg_domain(s).map { String(cString: $0) })
        if !servers.isEmpty {
            let dns = NEDNSSettings(servers: servers)
            let splitDNS = list { ocg_split_dns(s, $0) }
            let match: [String]
            if !userDomains.isEmpty {
                match = userDomains
            } else if !splitDNS.isEmpty {
                match = splitDNS
            } else if fullTunnel {
                match = [""]
            } else if !serverDomains.isEmpty {
                match = serverDomains
            } else {
                match = [""]
            }
            dns.matchDomains = match
            if !serverDomains.isEmpty { dns.searchDomains = serverDomains }
            settings.dnsSettings = dns
            record("DNS: \(servers.joined(separator: ", ")) → \(match == [""] ? "tüm sorgular" : match.joined(separator: ", "))")
        }
        let mtu = ocg_mtu(s)
        if mtu > 0 { settings.mtu = NSNumber(value: mtu) }
        record("tünel ayarları: ip=\(addr) \(fullTunnel ? "tüm trafik" : "rotalar=" + routeSpecs.joined(separator: ","))")
        return settings
    }

    private func list(_ get: (Int32) -> UnsafePointer<CChar>?) -> [String] {
        var out: [String] = []
        var i: Int32 = 0
        while let p = get(i) { out.append(String(cString: p)); i += 1 }
        return out
    }

    static func csv(_ s: String?) -> [String] {
        (s ?? "").split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }

    static func words(_ s: String?) -> [String] {
        (s ?? "").split(whereSeparator: { $0 == " " || $0 == "," }).map(String.init).filter { !$0.isEmpty }
    }

    /// "10.0.0.0/8" ya da "10.0.0.0/255.0.0.0" -> NEIPv4Route (IPv6 rotaları şimdilik atlanır)
    static func route(_ spec: String) -> NEIPv4Route? {
        let parts = spec.split(separator: "/", maxSplits: 1).map(String.init)
        guard parts.count == 2, !parts[0].contains(":") else { return nil }
        if parts[1].contains(".") { return NEIPv4Route(destinationAddress: parts[0], subnetMask: parts[1]) }
        guard let len = Int(parts[1]), (0...32).contains(len) else { return nil }
        let m: UInt32 = len == 0 ? 0 : UInt32.max << (32 - UInt32(len))
        let mask = [24, 16, 8, 0].map { String((m >> UInt32($0)) & 0xff) }.joined(separator: ".")
        return NEIPv4Route(destinationAddress: parts[0], subnetMask: mask)
    }

    // MARK: - Paket köprüsü

    private func startBridge(_ s: OpaquePointer) throws {
        var fds: [Int32] = [-1, -1]
        guard socketpair(AF_UNIX, SOCK_DGRAM, 0, &fds) == 0 else {
            throw TunnelError.bridge.error("Paket köprüsü kurulamadı (socketpair: \(errno))")
        }
        for fd in fds {
            var size = Self.socketBufferBytes
            setsockopt(fd, SOL_SOCKET, SO_SNDBUF, &size, socklen_t(MemoryLayout<Int32>.size))
            setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &size, socklen_t(MemoryLayout<Int32>.size))
        }
        guard ocg_attach_tun(s, fds[0]) == 0 else {
            close(fds[0]); close(fds[1])
            throw TunnelError.bridge.error("Paket köprüsü kurulamadı: openconnect tünel bağlantısını kabul etmedi")
        }
        bridgeFd = fds[1]
        _ = fcntl(bridgeFd, F_SETFL, fcntl(bridgeFd, F_GETFL) | O_NONBLOCK)

        // openconnect -> macOS
        let source = DispatchSource.makeReadSource(fileDescriptor: bridgeFd, queue: ioQueue)
        source.setEventHandler { [weak self] in self?.drainFromOpenconnect() }
        source.resume()
        readSource = source

        // macOS -> openconnect
        readFromSystem()
    }

    private func drainFromOpenconnect() {
        var packets: [Data] = []
        var protocols: [NSNumber] = []
        var buf = [UInt8](repeating: 0, count: Self.maxPacket + Self.afHeaderLen)
        while true {
            let n = recv(bridgeFd, &buf, buf.count, 0)
            if n <= Self.afHeaderLen { break }
            let af = Int32(bigEndian: buf.withUnsafeBytes { $0.load(as: Int32.self) })
            packets.append(Data(buf[Self.afHeaderLen..<n]))
            protocols.append(NSNumber(value: af))
        }
        guard !packets.isEmpty else { return }
        // Bağlantı DTLS/ESP üzerinden dönerse openconnect haber vermez: gelen paket yeterli kanıt
        if awaitingReconnect { finishReconnect() }
        packetFlow.writePackets(packets, withProtocols: protocols)
    }

    private func readFromSystem() {
        packetFlow.readPackets { [weak self] packets, protocols in
            guard let self, self.bridgeFd >= 0 else { return }
            for (packet, proto) in zip(packets, protocols) {
                var header = proto.int32Value.bigEndian
                var frame = Data(bytes: &header, count: Self.afHeaderLen)
                frame.append(packet)
                frame.withUnsafeBytes { _ = send(self.bridgeFd, $0.baseAddress, frame.count, 0) }
            }
            self.readFromSystem()
        }
    }

    // MARK: - Log

    /// Uzantının kendi olayları
    func record(_ text: String) {
        let safe = logs.add(text)
        os_log("%{public}@", log: osLog, type: .default, safe)
    }

    /// openconnect progress satırları (ocglue log callback'i)
    fileprivate func logLine(_ level: Int32, _ line: String) {
        let safe = logs.add(line)
        os_log("%{public}@", log: osLog, type: level == 0 ? .error : .default, safe)
        if Self.looksLikeReconnecting(line) { connectionLost() }
        // ssl_reconnect: "sleep 5s, remaining timeout 120s"
        if line.hasPrefix("sleep ") { retrySoon() }
    }
}

/// ocglue yeniden bağlanma callback'i (C ABI, openconnect ana döngü thread'inden)
private let reconnectedCallback: ocg_reconnected_fn = { ctx in
    guard let ctx else { return }
    Unmanaged<PacketTunnelProvider>.fromOpaque(ctx).takeUnretainedValue().didReconnect()
}

/// ocglue duraklama callback'i (C ABI, openconnect ana döngü thread'inden)
private let pausedCallback: ocg_paused_fn = { ctx in
    guard let ctx else { return }
    let provider = Unmanaged<PacketTunnelProvider>.fromOpaque(ctx).takeUnretainedValue()
    provider.didPause()
    provider.waitForNetwork()
}

/// ocglue log callback'i (C ABI)
private let logCallback: ocg_log_fn = { ctx, level, line in
    guard let ctx, let line else { return }
    Unmanaged<PacketTunnelProvider>.fromOpaque(ctx).takeUnretainedValue().logLine(level, String(cString: line))
}
