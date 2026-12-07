//! Eski root helper'ın (launchd daemon) kaldırılması. Tünel artık ağ uzantısında;
//! önceki sürümlerden kalan daemon, openconnect kopyası ve socket temizlenir.

use std::path::Path;

const HELPER_LABEL: &str = "com.vpnhub.helper";
const HELPER_INSTALL_PATH: &str = "/Library/PrivilegedHelperTools/com.vpnhub.helper";
const HELPER_PLIST_PATH: &str = "/Library/LaunchDaemons/com.vpnhub.helper.plist";
const OPENCONNECT_VENDOR_DIR: &str = "/Library/PrivilegedHelperTools/com.vpnhub.openconnect";
const SOCKET_PATH: &str = "/var/run/vpnhub.sock";
/// Eski helper'ın /etc/resolver dosyalarının ilk satırı
const RESOLVER_MARKER: &str = "# vpnhub";

/// Eski helper'dan bir iz kalmış mı
pub fn installed() -> bool {
    [HELPER_PLIST_PATH, HELPER_INSTALL_PATH, OPENCONNECT_VENDOR_DIR].iter().any(|p| Path::new(p).exists())
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn applescript_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn run_as_admin(script: &str, prompt: &str) -> Result<(), String> {
    let apple = format!(
        "do shell script {} with administrator privileges with prompt {}",
        applescript_string(script),
        applescript_string(prompt)
    );
    let out = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(apple)
        .output()
        .map_err(|e| format!("osascript çalıştırılamadı: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    if err.contains("-128") {
        Err("Kaldırma iptal edildi".into())
    } else {
        Err(format!("Yönetici işlemi başarısız: {}", err.trim()))
    }
}

/// Daemon'u durdurur (açık tüneli de kapatır) ve tüm dosyalarını siler. Yönetici izni ister.
pub fn remove() -> Result<(), String> {
    let script = [
        "cd /".to_string(),
        format!("launchctl bootout system/{HELPER_LABEL} 2>/dev/null || true"),
        format!(
            "rm -f {} {} {}",
            sh_quote(HELPER_PLIST_PATH),
            sh_quote(HELPER_INSTALL_PATH),
            sh_quote(SOCKET_PATH)
        ),
        format!("rm -rf {}", sh_quote(OPENCONNECT_VENDOR_DIR)),
        // Helper'ın yazdığı, ilk satırı işaretli resolver dosyaları (kullanıcınınkilere dokunmaz)
        format!(
            "for f in /etc/resolver/*; do [ -f \"$f\" ] && [ \"$(head -n 1 \"$f\")\" = {} ] && rm -f \"$f\"; done; true",
            sh_quote(RESOLVER_MARKER)
        ),
    ]
    .join("; ");
    run_as_admin(&script, "VPN Hub, artık kullanılmayan eski yardımcı servisi kaldırmak istiyor.")
}
