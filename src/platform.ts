// Platform algılama (eklentisiz): WebView2 (Windows) ve WKWebView (macOS) user agent'ı
export const isWindows = navigator.userAgent.includes("Windows");
export const isMac = !isWindows && navigator.userAgent.includes("Mac");

// Türkçe ekler isme göre değiştiği için hazır ifadeler
export const text = isWindows
  ? {
      trayHere: "sistem tepsisinde",
      trayPanel: "sistem tepsisi panelini",
      secretStore: "Windows Kimlik Bilgisi Yöneticisi'nde",
      secretStoreTo: "Windows Kimlik Bilgisi Yöneticisi'ne",
      tunnelNotReady: "VPN Hub hizmeti çalışmıyor",
      tunnelDisabled: "VPN Hub hizmeti çalışmıyor. Uygulamayı yeniden kur.",
      tunnelNoAnswer: "VPN Hub hizmeti yanıt vermiyor.",
    }
  : {
      trayHere: "menü çubuğunda",
      trayPanel: "menü çubuğu panelini",
      secretStore: "macOS Keychain'de",
      secretStoreTo: "macOS Keychain'e",
      tunnelNotReady: "Ağ uzantısı hazır değil",
      tunnelDisabled: "Ağ uzantısı etkin değil. Ana pencereden etkinleştir.",
      tunnelNoAnswer: "Ağ uzantısı yanıt vermiyor.",
    };
