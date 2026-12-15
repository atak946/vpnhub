import Foundation
import NetworkExtension
import SystemExtensions

// vpnhub-tunnelctl: VPN Hub uygulamasının ağ uzantısını yönettiği komut satırı aracı.
// Dev'de /Applications/VPNHubNE.app/Contents/MacOS/VPNHubNE, release'de VPN Hub paketinde
// Contents/MacOS/vpnhub-tunnelctl. Her komut stdout'a tek satır JSON yazar (watch hariç:
// satır satır). Çıkış kodu 0; sadece kullanım hatası 1. Mantıksal hatalar JSON'da "error".
// Cookie asla stdout'a ya da argümanlara yazılmaz (stdin'den okunur).

let extensionID = "com.vpnhub.app.tunnel"
let connectTimeout: TimeInterval = 45
let stopTimeout: TimeInterval = 10
let activateTimeout: TimeInterval = 60
let logsTimeout: TimeInterval = 5
let pollInterval: TimeInterval = 0.5
/// connect sonrası durumun "disconnected"dan çıkması için tanınan süre
let startGrace: TimeInterval = 3

// MARK: - Çıktı

func emit(_ obj: [String: Any]) {
    guard var data = try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]) else { return }
    data.append(0x0A)
    FileHandle.standardOutput.write(data)
}

func finish(_ obj: [String: Any]) -> Never {
    emit(obj)
    exit(0)
}

func usage() -> Never {
    FileHandle.standardError.write(
        "kullanım: vpnhub-tunnelctl <ext-status|activate|status|connect|stop|logs <since>|watch>\n".data(using: .utf8)!)
    exit(1)
}

func orNull(_ v: Any?) -> Any { v ?? NSNull() }

// MARK: - Yapılandırma ve durum

func stateName(_ s: NEVPNStatus) -> String {
    switch s {
    case .invalid: return "invalid"
    case .disconnected: return "idle"
    case .connecting: return "connecting"
    case .connected: return "connected"
    case .reasserting: return "reasserting"
    case .disconnecting: return "disconnecting"
    @unknown default: return "invalid"
    }
}

/// Bu uzantıya ait yapılandırma (yoksa nil)
func loadManager(_ done: @escaping (NETunnelProviderManager?) -> Void) {
    NETunnelProviderManager.loadAllFromPreferences { list, _ in
        let m = list?.first {
            ($0.protocolConfiguration as? NETunnelProviderProtocol)?.providerBundleIdentifier == extensionID
        }
        DispatchQueue.main.async { done(m) }
    }
}

/// TunnelStatus JSON (sözleşme): state, profile_id, profile_name, connected_since, last_error
func tunnelStatus(_ m: NETunnelProviderManager?, _ done: @escaping ([String: Any]) -> Void) {
    guard let m else {
        return done(["state": "invalid", "profile_id": NSNull(), "profile_name": NSNull(),
                     "connected_since": NSNull(), "last_error": NSNull()])
    }
    let conn = m.connection
    let config = (m.protocolConfiguration as? NETunnelProviderProtocol)?.providerConfiguration
    var obj: [String: Any] = [
        "state": stateName(conn.status),
        "profile_id": orNull(config?["profile_id"] as? String),
        "profile_name": orNull(config?["profile_name"] as? String),
        "connected_since": orNull(conn.status == .connected ? conn.connectedDate.map { Int($0.timeIntervalSince1970) } : nil),
        "last_error": NSNull(),
    ]
    conn.fetchLastDisconnectError { error in
        DispatchQueue.main.async {
            if let error { obj["last_error"] = error.localizedDescription }
            done(obj)
        }
    }
}

func statusAndFinish(_ m: NETunnelProviderManager?) {
    tunnelStatus(m) { finish($0) }
}

/// Koşul sağlanana ya da süre dolana kadar durumu yokla
func waitFor(_ m: NETunnelProviderManager, timeout: TimeInterval,
             until done: @escaping (NEVPNStatus, TimeInterval) -> Bool, then: @escaping () -> Void) {
    let start = Date()
    func tick() {
        let elapsed = Date().timeIntervalSince(start)
        if done(m.connection.status, elapsed) || elapsed >= timeout { return then() }
        DispatchQueue.main.asyncAfter(deadline: .now() + pollInterval, execute: tick)
    }
    tick()
}

// MARK: - Sistem uzantısı

final class ExtensionDelegate: NSObject, OSSystemExtensionRequestDelegate {
    let onProperties: (([OSSystemExtensionProperties]) -> Void)?
    let onResult: (String, String?) -> Void

    init(onProperties: (([OSSystemExtensionProperties]) -> Void)? = nil, onResult: @escaping (String, String?) -> Void) {
        self.onProperties = onProperties
        self.onResult = onResult
    }

    func request(_ r: OSSystemExtensionRequest, actionForReplacingExtension existing: OSSystemExtensionProperties,
                 withExtension ext: OSSystemExtensionProperties) -> OSSystemExtensionRequest.ReplacementAction { .replace }

    func requestNeedsUserApproval(_ r: OSSystemExtensionRequest) {
        // Onay sistemde bekler; araç beklemeden döner
        onResult("waiting_approval", nil)
    }

    func request(_ r: OSSystemExtensionRequest, didFinishWithResult result: OSSystemExtensionRequest.Result) {
        onResult("enabled", result == .willCompleteAfterReboot ? "Bilgisayar yeniden başlatılınca etkinleşecek" : nil)
    }

    func request(_ r: OSSystemExtensionRequest, didFailWithError error: Error) {
        onResult("unknown", error.localizedDescription)
    }

    func request(_ r: OSSystemExtensionRequest, foundProperties properties: [OSSystemExtensionProperties]) {
        onProperties?(properties)
    }
}

var extensionDelegate: ExtensionDelegate?

/// Bu paketle gelen uzantının sürümü (CFBundleVersion)
func bundledExtensionVersion() -> String? {
    let url = Bundle.main.bundleURL
        .appendingPathComponent("Contents/Library/SystemExtensions/\(extensionID).systemextension/Contents/Info.plist")
    return NSDictionary(contentsOf: url)?["CFBundleVersion"] as? String
}

func extStatus() -> Never {
    let delegate = ExtensionDelegate(onProperties: { props in
        let live = props.filter { !$0.isUninstalling }
        let enabled = live.filter { $0.isEnabled }
        if !enabled.isEmpty {
            // Uygulama güncellemesi çalışan uzantıyı değiştirmez; yeniden etkinleştirmek gerekir
            let bundled = bundledExtensionVersion()
            let outdated = bundled != nil && !enabled.contains { $0.bundleVersion == bundled }
            finish(["extension": "enabled", "outdated": outdated])
        }
        if live.contains(where: { $0.isAwaitingUserApproval }) { finish(["extension": "waiting_approval"]) }
        finish(["extension": "not_installed"])
    }, onResult: { _, _ in finish(["extension": "unknown"]) })
    extensionDelegate = delegate
    let req = OSSystemExtensionRequest.propertiesRequest(forExtensionWithIdentifier: extensionID, queue: .main)
    req.delegate = delegate
    OSSystemExtensionManager.shared.submitRequest(req)
    DispatchQueue.main.asyncAfter(deadline: .now() + logsTimeout) { finish(["extension": "unknown"]) }
    dispatchMain()
}

func activate() -> Never {
    let delegate = ExtensionDelegate { state, error in
        finish(["extension": state, "error": orNull(error)])
    }
    extensionDelegate = delegate
    let req = OSSystemExtensionRequest.activationRequest(forExtensionWithIdentifier: extensionID, queue: .main)
    req.delegate = delegate
    OSSystemExtensionManager.shared.submitRequest(req)
    DispatchQueue.main.asyncAfter(deadline: .now() + activateTimeout) {
        finish(["extension": "unknown", "error": "Uzantı etkinleştirme zaman aşımına uğradı"])
    }
    dispatchMain()
}

// MARK: - Tünel

func connect() -> Never {
    let input = FileHandle.standardInput.readDataToEndOfFile()
    guard let raw = try? JSONSerialization.jsonObject(with: input) as? [String: Any] else {
        finish(["state": "invalid", "profile_id": NSNull(), "profile_name": NSNull(), "connected_since": NSNull(),
                "last_error": "stdin'de geçerli bağlantı bilgisi (JSON) yok"])
    }
    func field(_ k: String) -> String { (raw[k] as? String) ?? "" }
    let profileID = field("profile_id")
    let profileName = field("profile_name")
    // Uzantıya giden anahtarlar (sözleşme: dns_domains -> dnsDomains)
    var options: [String: NSObject] = [
        "url": field("url") as NSString,
        "cookie": field("cookie") as NSString,
        "protocol": field("protocol") as NSString,
        "servercert": field("servercert") as NSString,
        "routes": field("routes") as NSString,
        "dnsDomains": field("dns_domains") as NSString,
        "profile_id": profileID as NSString,
        "profile_name": profileName as NSString,
    ]
    // OpenVPN: profil metni ve kimlik bilgileri (cookie gibi sadece stdin'den gelir)
    for key in ["config", "username", "password", "response", "dynamic_cookie", "key_password"] {
        let v = field(key)
        if !v.isEmpty { options[key] = v as NSString }
    }

    loadManager { existing in
        let m = existing ?? NETunnelProviderManager()
        let proto = (m.protocolConfiguration as? NETunnelProviderProtocol) ?? NETunnelProviderProtocol()
        proto.providerBundleIdentifier = extensionID
        proto.serverAddress = URL(string: field("url"))?.host ?? (field("server").isEmpty ? "VPN Hub" : field("server"))
        proto.providerConfiguration = ["profile_id": profileID, "profile_name": profileName]
        m.protocolConfiguration = proto
        m.localizedDescription = "VPN Hub"
        m.isEnabled = true
        m.saveToPreferences { error in
            if let error {
                return tunnelStatus(m) { obj in
                    var o = obj
                    o["last_error"] = "VPN yapılandırması kaydedilemedi: \(error.localizedDescription)"
                    finish(o)
                }
            }
            // Kaydettikten sonra yeniden yüklemeden başlatmak macOS'ta hata verebiliyor
            m.loadFromPreferences { _ in
                DispatchQueue.main.async {
                    do {
                        try m.connection.startVPNTunnel(options: options)
                    } catch {
                        return tunnelStatus(m) { obj in
                            var o = obj
                            o["last_error"] = "Tünel başlatılamadı: \(error.localizedDescription)"
                            finish(o)
                        }
                    }
                    waitFor(m, timeout: connectTimeout, until: { st, elapsed in
                        st == .connected || st == .invalid || (st == .disconnected && elapsed >= startGrace)
                    }, then: { tunnelStatus(m) { finish($0) } })
                }
            }
        }
    }
    dispatchMain()
}

func stop() -> Never {
    loadManager { m in
        guard let m else { return statusAndFinish(nil) }
        m.connection.stopVPNTunnel()
        waitFor(m, timeout: stopTimeout, until: { st, _ in st == .disconnected || st == .invalid },
                then: { tunnelStatus(m) { finish($0) } })
    }
    dispatchMain()
}

func logs(since: UInt64) -> Never {
    loadManager { m in
        let active: Set<NEVPNStatus> = [.connected, .connecting, .reasserting, .disconnecting]
        guard let m, active.contains(m.connection.status),
              let session = m.connection as? NETunnelProviderSession,
              let msg = try? JSONSerialization.data(withJSONObject: ["cmd": "logs", "since": since]) else {
            finish(["lines": []])
        }
        do {
            try session.sendProviderMessage(msg) { reply in
                let obj = reply.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
                DispatchQueue.main.async { finish(["lines": obj?["lines"] ?? []]) }
            }
        } catch {
            finish(["lines": []])
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + logsTimeout) { finish(["lines": []]) }
    }
    dispatchMain()
}

var watchObserver: NSObjectProtocol?
/// Sadece en son olayın durumu yazılır: okuma asenkron, eskisi yenisinden sonra bitebilir
var watchGeneration = 0
/// Henüz VPN yapılandırması yoksa (ilk bağlantıdan önce) tekrar bakma aralığı
let watchRetryInterval: TimeInterval = 2

func emitLatest(_ m: NETunnelProviderManager) {
    watchGeneration += 1
    let generation = watchGeneration
    // Yapılandırma (profile_id/name) connect sırasında değişebilir: her olayda yeniden yükle
    loadManager { fresh in
        tunnelStatus(fresh ?? m) { obj in
            if generation == watchGeneration { emit(obj) }
        }
    }
}

func observeStatus(isFirst: Bool) {
    loadManager { m in
        guard let m else {
            if isFirst { tunnelStatus(nil) { emit($0) } }
            DispatchQueue.main.asyncAfter(deadline: .now() + watchRetryInterval) { observeStatus(isFirst: false) }
            return
        }
        // queue: nil şart. Sistem bildirimi ana kuyrukta yayınlar; queue: .main verilirse
        // dispatchMain() altında yayınlayan kuyruk kendini bekler ve ilk olayda kalıcı kilitlenir.
        watchObserver = NotificationCenter.default.addObserver(
            forName: .NEVPNStatusDidChange, object: m.connection, queue: nil) { _ in
            DispatchQueue.main.async { emitLatest(m) }
        }
        emitLatest(m)
    }
}

func watch() -> Never {
    // stdin kapanınca (uygulama çıkınca) bitir
    Thread.detachNewThread {
        _ = FileHandle.standardInput.readDataToEndOfFile()
        exit(0)
    }
    observeStatus(isFirst: true)
    dispatchMain()
}

// MARK: - Giriş

let args = Array(CommandLine.arguments.dropFirst())
switch args.first {
case "ext-status": extStatus()
case "activate": activate()
case "status": loadManager { statusAndFinish($0) }
case "connect": connect()
case "stop": stop()
case "logs":
    guard args.count == 2, let since = UInt64(args[1]) else { usage() }
    logs(since: since)
case "watch": watch()
default: usage()
}
// Komutlar finish() ile çıkar; o zamana kadar ana kuyruk çalışır
dispatchMain()
