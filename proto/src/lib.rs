//! Uygulama ile ağ uzantısı arasında paylaşılan modeller ve profil doğrulaması.

use serde::{Deserialize, Serialize};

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
