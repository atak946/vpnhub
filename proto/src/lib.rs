//! Uygulama ile ağ uzantısı arasında paylaşılan modeller ve profil doğrulaması.

use serde::{Deserialize, Serialize};

pub mod ovpn;

/// Split tunnel ve DNS listeleri için üst sınırlar
pub const MAX_ROUTES: usize = 64;
pub const MAX_DNS_DOMAINS: usize = 32;

/// Desteklenen openconnect protokolleri. Başka bir değer reddedilir.
pub const ALLOWED_PROTOCOLS: &[&str] = &["anyconnect", "nc", "pulse", "gp", "f5", "fortinet", "array"];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Idle,
    Connecting,
    Connected,
    Disconnecting,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    pub state: State,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    /// Unix epoch saniye — bağlantının kurulduğu an
    pub connected_since: Option<u64>,
    pub last_error: Option<String>,
    pub log_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogLine {
    pub seq: u64,
    pub ts: u64,
    pub text: String,
}

/// "10.0.0.0/8" -> (ağ adresi, maske uzunluğu). Sadece IPv4, host bitleri sıfır olmalı.
pub fn parse_cidr(s: &str) -> Result<(std::net::Ipv4Addr, u8), String> {
    let err = || format!("Geçersiz ağ (CIDR bekleniyor, örn. 10.0.0.0/8): {s}");
    let (addr, len) = s.split_once('/').ok_or_else(err)?;
    let addr: std::net::Ipv4Addr = addr.parse().map_err(|_| err())?;
    let len: u8 = len.parse().map_err(|_| err())?;
    if len > 32 {
        return Err(err());
    }
    let mask = if len == 0 { 0 } else { u32::MAX << (32 - len) };
    if u32::from(addr) & !mask != 0 {
        return Err(format!("Ağ adresinin host bitleri sıfır olmalı: {s}"));
    }
    Ok((addr, len))
}

/// DNS alan adı (uzantıda matchDomains): küçük harf etiketler, yol karakterlerine izin yok.
pub fn validate_domain(s: &str) -> Result<(), String> {
    let ok = !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        });
    if ok {
        Ok(())
    } else {
        Err(format!("Geçersiz alan adı (küçük harf, örn. firma.local): {s}"))
    }
}

/// Windows: uygulama <-> tünel servisi (`vpnhub-service`, LocalSystem) protokolü.
/// Named pipe üzerinden satır başına bir JSON. Platformdan bağımsız derlenir.
pub mod pipe {
    use serde::{Deserialize, Serialize};

    use crate::{parse_cidr, validate_domain, LogLine, Status, ALLOWED_PROTOCOLS, MAX_DNS_DOMAINS, MAX_ROUTES};

    pub const PIPE_NAME: &str = r"\\.\pipe\vpnhub-tunnel";
    pub const PROTO_VERSION: u32 = 1;

    const MAX_URL: usize = 512;
    const MAX_COOKIE: usize = 16 * 1024;
    const MAX_FIELD: usize = 256;

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(tag = "cmd", rename_all = "snake_case")]
    pub enum Request {
        Ping,
        Status,
        Connect(ConnectParams),
        Disconnect,
        Logs { since: u64 },
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum Response {
        Pong { version: u32 },
        Status(Status),
        Logs { lines: Vec<LogLine> },
        Ok,
        Error { message: String },
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct ConnectParams {
        pub profile_id: String,
        pub profile_name: String,
        pub protocol: String,
        /// `openconnect --authenticate` çıktısındaki CONNECT_URL
        pub url: String,
        /// Sadece servisin openconnect stdin'ine yazılır; loglanmaz
        pub cookie: String,
        /// pin-sha256:... (FINGERPRINT). Zorunlu: sunucu sadece bununla doğrulanır.
        pub servercert: String,
        #[serde(default)]
        pub routes: Vec<String>,
        #[serde(default)]
        pub dns_domains: Vec<String>,
        /// OpenVPN bağlantısı (protocol "openvpn"); url/cookie/servercert o zaman boş
        #[serde(default)]
        pub openvpn: Option<OpenVpnParams>,
    }

    /// Sadece servisin vpnhub-ovpn.exe stdin'ine yazılır; loglanmaz
    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    pub struct OpenVpnParams {
        pub config: String,
        #[serde(default)]
        pub username: Option<String>,
        #[serde(default)]
        pub password: Option<String>,
        #[serde(default)]
        pub response: Option<String>,
        #[serde(default)]
        pub dynamic_cookie: Option<String>,
        #[serde(default)]
        pub key_password: Option<String>,
    }

    /// Servis tarafında girdi doğrulaması: değerler openconnect argümanına ve vpnc-script
    /// ortamına gider, sadece beklenen biçimler kabul edilir.
    pub fn validate_connect(p: &ConnectParams) -> Result<(), String> {
        validate_common(p)?;
        if p.protocol == crate::ovpn::PROTOCOL {
            let o = p.openvpn.as_ref().ok_or("OpenVPN profili eksik")?;
            crate::ovpn::validate(&o.config)?;
            let fields = [&o.username, &o.password, &o.response, &o.dynamic_cookie, &o.key_password];
            if fields.iter().filter_map(|f| f.as_deref()).any(|v| v.len() > MAX_COOKIE || v.contains('\0')) {
                return Err("Geçersiz kimlik bilgisi".into());
            }
            return Ok(());
        }
        if p.openvpn.is_some() {
            return Err("OpenVPN bilgisi sadece OpenVPN profillerinde olabilir".into());
        }
        if !ALLOWED_PROTOCOLS.contains(&p.protocol.as_str()) {
            return Err(format!("Desteklenmeyen protokol: {}", p.protocol));
        }
        let url_ok = p.url.starts_with("https://")
            && p.url.len() < MAX_URL
            && !p.url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"');
        if !url_ok {
            return Err("Geçersiz bağlantı adresi".into());
        }
        if p.cookie.is_empty() || p.cookie.len() > MAX_COOKIE || p.cookie.chars().any(|c| c == '\n' || c == '\r' || c == '\0') {
            return Err("Geçersiz oturum çerezi".into());
        }
        let cert_ok = !p.servercert.is_empty()
            && p.servercert.len() < MAX_FIELD
            && !p.servercert.starts_with('-')
            && p.servercert.chars().all(|c| c.is_ascii_alphanumeric() || ":+/=_-.".contains(c));
        if !cert_ok {
            return Err("Geçersiz sunucu sertifika parmak izi".into());
        }
        Ok(())
    }

    /// Her iki bağlantı türünde: profil bilgisi, split tunnel ve DNS listeleri
    fn validate_common(p: &ConnectParams) -> Result<(), String> {
        if p.profile_id.len() > MAX_FIELD || p.profile_name.len() > MAX_FIELD {
            return Err("Profil bilgisi çok uzun".into());
        }
        if p.routes.len() > MAX_ROUTES {
            return Err(format!("En fazla {MAX_ROUTES} ağ tanımlanabilir"));
        }
        for r in &p.routes {
            parse_cidr(r)?;
        }
        if p.dns_domains.len() > MAX_DNS_DOMAINS {
            return Err(format!("En fazla {MAX_DNS_DOMAINS} alan adı tanımlanabilir"));
        }
        for d in &p.dns_domains {
            validate_domain(d)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cidr_parsing() {
        assert_eq!(parse_cidr("10.0.0.0/8").unwrap().1, 8);
        assert!(parse_cidr("10.0.0.1/8").is_err());
        assert!(parse_cidr("10.0.0.0/33").is_err());
        assert!(parse_cidr("10.0.0.0").is_err());
        assert!(parse_cidr("-1/8").is_err());
    }

    #[test]
    fn domain_validation() {
        assert!(validate_domain("corp.local").is_ok());
        assert!(validate_domain("corp").is_ok());
        assert!(validate_domain("../etc").is_err());
        assert!(validate_domain("a/b").is_err());
        assert!(validate_domain("Corp.local").is_err());
        assert!(validate_domain("").is_err());
        assert!(validate_domain("a..b").is_err());
    }
}
