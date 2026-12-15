import Foundation
import NetworkExtension

// Sistem eklentisi giriş noktası: NE sağlayıcılarını başlatıp çalışmayı sürdürür
autoreleasepool {
    // Ağ gidince openconnect ölü sokete yazar; varsayılan SIGPIPE tüm uzantıyı öldürür ve tünel
    // yeniden bağlanamadan kapanır. Yok sayılınca yazma EPIPE döner, openconnect bunu işler.
    signal(SIGPIPE, SIG_IGN)
    NEProvider.startSystemExtensionMode()
}
dispatchMain()
