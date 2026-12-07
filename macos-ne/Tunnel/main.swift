import Foundation
import NetworkExtension

// Sistem eklentisi giriş noktası: NE sağlayıcılarını başlatıp çalışmayı sürdürür
autoreleasepool {
    NEProvider.startSystemExtensionMode()
}
dispatchMain()
