import Foundation

/// Uzantının son log satırları (bellekte). Uygulama `{"cmd":"logs","since":N}` mesajıyla
/// sadece yeni satırları çeker. Uzantı root olarak sandbox'ta çalıştığından kullanıcının
/// okuyabileceği bir dosyaya yazamıyoruz; loglar IPC ile taşınır.
final class LogRing {
    struct Line {
        let seq: UInt64
        let ts: Int
        let text: String
    }

    static let capacity = 2000

    private var lines: [Line] = []
    private var nextSeq: UInt64 = 1
    private let lock = NSLock()
    /// Loglarda asla görünmemesi gereken değerler (cookie, şifre, OTP)
    private var secrets: [String] = []

    func setSecret(_ value: String?) {
        setSecrets(value.map { [$0] } ?? [])
    }

    func setSecrets(_ values: [String]) {
        lock.lock()
        defer { lock.unlock() }
        // Çok kısa değerler maskelenmez: sıradan kelimeleri bozardı
        secrets = values.filter { $0.count >= 4 }
    }

    /// Satırı ekler; sistem loguna da yazılabilmesi için maskelenmiş halini döner
    @discardableResult
    func add(_ text: String) -> String {
        lock.lock()
        defer { lock.unlock() }
        let line = Line(seq: nextSeq, ts: Int(Date().timeIntervalSince1970), text: redact(text))
        nextSeq += 1
        lines.append(line)
        if lines.count > Self.capacity {
            lines.removeFirst(lines.count - Self.capacity)
        }
        return line.text
    }

    func since(_ seq: UInt64) -> [Line] {
        lock.lock()
        defer { lock.unlock() }
        return lines.filter { $0.seq > seq }
    }

    /// En son hata satırı (kopma sebebine eklemek için)
    func lastMatching(_ predicate: (String) -> Bool) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return lines.last { predicate($0.text) }?.text
    }

    /// Cookie değeri ve bilinen oturum çerezi kalıpları maskelenir
    private func redact(_ text: String) -> String {
        var out = text
        for s in secrets where !s.isEmpty {
            out = out.replacingOccurrences(of: s, with: "<gizli>")
        }
        let pattern = #"(?i)\b(DSID|DSFirstAccess|DSLastAccess|SVPNCOOKIE|webvpn|SESSID|portal-userauthcookie)=[^;\s'"]+"#
        if let re = try? NSRegularExpression(pattern: pattern) {
            let range = NSRange(out.startIndex..., in: out)
            out = re.stringByReplacingMatches(in: out, range: range, withTemplate: "$1=<gizli>")
        }
        return out
    }
}
