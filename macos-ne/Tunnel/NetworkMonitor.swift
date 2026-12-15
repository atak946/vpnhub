import Foundation
import SystemConfiguration

/// Fiziksel ağ değişikliklerini configd'den anında öğrenir (yoklama yok).
///
/// NEProvider.defaultPath kullanılmaz: tünel açıkken Wi-Fi gidince yolu hâlâ kullanılabilir
/// gösterebiliyor ve ağ geri geldiğinde haber vermeyebiliyor.
final class NetworkMonitor {
    /// Fiziksel arayüzlerin adresleri ("en0 192.168.1.5"); boşsa ağ yok
    typealias Signature = Set<String>

    private static let interfacePattern = "State:/Network/Interface/[^/]+/IPv[46]"
    /// Wi-Fi, Ethernet, USB paylaşımı (en*) ve hücresel (pdp_ip*); tüneller ve köprüler sayılmaz
    private static let physicalPrefixes = ["en", "pdp_ip"]

    private let queue: DispatchQueue
    private let onChange: (Signature) -> Void
    private var store: SCDynamicStore?
    private var last: Signature = []

    init(queue: DispatchQueue, onChange: @escaping (Signature) -> Void) {
        self.queue = queue
        self.onChange = onChange
    }

    /// queue üzerinde çağrılır. Dönüş: dinleme başladı mı
    func start() -> Bool {
        // configd dinleyiciyi tuttuğu sürece monitor de yaşar
        var context = SCDynamicStoreContext(
            version: 0,
            info: Unmanaged.passUnretained(self).toOpaque(),
            retain: { UnsafeRawPointer(Unmanaged<NetworkMonitor>.fromOpaque($0).retain().toOpaque()) },
            release: { Unmanaged<NetworkMonitor>.fromOpaque($0).release() },
            copyDescription: nil)
        let callback: SCDynamicStoreCallBack = { _, _, info in
            guard let info else { return }
            Unmanaged<NetworkMonitor>.fromOpaque(info).takeUnretainedValue().evaluate()
        }
        guard let store = SCDynamicStoreCreate(nil, "VPN Hub" as CFString, callback, &context),
              SCDynamicStoreSetNotificationKeys(store, nil, [Self.interfacePattern] as CFArray),
              SCDynamicStoreSetDispatchQueue(store, queue) else { return false }
        self.store = store
        last = Self.signature(store)
        return true
    }

    /// queue üzerinde çağrılır
    func stop() {
        if let store { SCDynamicStoreSetDispatchQueue(store, nil) }
        store = nil
    }

    private func evaluate() {
        guard let store else { return }
        let current = Self.signature(store)
        guard current != last else { return }
        last = current
        onChange(current)
    }

    private static func signature(_ store: SCDynamicStore) -> Signature {
        let values = SCDynamicStoreCopyMultiple(store, nil, [interfacePattern] as CFArray) as? [String: Any] ?? [:]
        var ipv4: Signature = []
        var ipv6: Signature = []
        for (key, value) in values {
            // State:/Network/Interface/<arayüz>/IPv4
            let parts = key.split(separator: "/").map(String.init)
            guard parts.count == 5, physicalPrefixes.contains(where: { parts[3].hasPrefix($0) }) else { continue }
            let addresses = (value as? [String: Any])?["Addresses"] as? [String] ?? []
            if parts[4] == "IPv4" {
                // 169.254: DHCP cevap vermedi, ağ yok sayılır
                for a in addresses where !a.hasPrefix("169.254.") { ipv4.insert("\(parts[3]) \(a)") }
            } else if addresses.contains(where: { !$0.lowercased().hasPrefix("fe80") }) {
                // Geçici IPv6 adresleri düzenli değişir: adres değil arayüz izlenir
                ipv6.insert("\(parts[3]) ipv6")
            }
        }
        return ipv4.isEmpty ? ipv6 : ipv4
    }
}

/// Ağ yokken openconnect ana döngüsünü bekletir; böylece yeniden bağlanma süresi boşa harcanmaz
/// ve ağ gelir gelmez aynı oturumla bağlanılır.
final class NetworkGate {
    private let condition = NSCondition()
    private var isOpen = true

    func set(open: Bool) {
        condition.lock()
        isOpen = open
        condition.broadcast()
        condition.unlock()
    }

    func waitUntilOpen() {
        condition.lock()
        while !isOpen { condition.wait() }
        condition.unlock()
    }
}
