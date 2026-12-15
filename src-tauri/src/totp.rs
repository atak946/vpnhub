//! RFC 6238 TOTP (HMAC-SHA1, 30 sn, 6 hane) — Google Authenticator ile aynı.
//! Gizli anahtar Keychain'de durur; burada sadece kod üretilir.

use crate::totp_import::{self, Account};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use std::time::{SystemTime, UNIX_EPOCH};

const STEP_SECS: u64 = 30;
const DIGITS: u32 = 6;

/// QR'dan okunan metindeki hesaplar (tekli `otpauth://` ya da Authenticator aktarma kodu)
pub fn accounts_in(text: &str) -> Result<Vec<Account>, String> {
    if totp_import::is_migration(text) {
        return totp_import::parse(text);
    }
    if !text.trim().starts_with("otpauth://") {
        return Err("Bu QR bir doğrulama kodu anahtarı içermiyor".into());
    }
    Ok(vec![Account { label: "Hesap".into(), secret: normalize_secret(text)? }])
}

/// Kullanıcının yapıştırdığı değeri normalize eder: düz base32 ya da `otpauth://...?secret=...` URI'si.
pub fn normalize_secret(input: &str) -> Result<String, String> {
    let raw = input.trim();
    if totp_import::is_migration(raw) {
        let mut accounts = totp_import::parse(raw)?;
        return match accounts.len() {
            1 => Ok(accounts.remove(0).secret),
            n => Err(format!("Aktarma kodunda {n} hesap var; Authenticator'da sadece VPN hesabını seçip yeniden aktarın")),
        };
    }
    let secret = if raw.starts_with("otpauth://") {
        raw.split(['?', '&'])
            .find_map(|kv| kv.strip_prefix("secret="))
            .ok_or("otpauth adresinde secret parametresi yok")?
            .to_string()
    } else {
        raw.to_string()
    };
    let cleaned: String = secret
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect::<String>()
        .trim_end_matches('=')
        .to_string();
    let bytes = base32_decode(&cleaned).ok_or("Geçersiz TOTP anahtarı (base32 bekleniyor)")?;
    if bytes.len() < 10 {
        return Err("TOTP anahtarı çok kısa".into());
    }
    Ok(cleaned)
}

/// Şu anki kod
pub fn current_code(secret_b32: &str) -> Result<String, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs();
    code_at(secret_b32, now)
}

fn code_at(secret_b32: &str, unix_secs: u64) -> Result<String, String> {
    let key = base32_decode(secret_b32).ok_or("Geçersiz TOTP anahtarı")?;
    let counter = unix_secs / STEP_SECS;
    let mut mac = Hmac::<Sha1>::new_from_slice(&key).map_err(|e| e.to_string())?;
    mac.update(&counter.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = (digest[digest.len() - 1] & 0x0f) as usize;
    let bin = u32::from_be_bytes([digest[offset] & 0x7f, digest[offset + 1], digest[offset + 2], digest[offset + 3]]);
    Ok(format!("{:0width$}", bin % 10u32.pow(DIGITS), width = DIGITS as usize))
}

/// RFC 4648 base32 (büyük harf, dolgusuz)
fn base32_decode(s: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = Vec::with_capacity(s.len() * 5 / 8);
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = ALPHABET.iter().position(|&a| a == c)? as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 6238 Ek B test vektörü: anahtar "12345678901234567890" (ASCII), SHA1
    const RFC_SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

    #[test]
    fn rfc6238_vectors() {
        assert_eq!(code_at(RFC_SECRET, 59).unwrap(), "287082");
        assert_eq!(code_at(RFC_SECRET, 1_111_111_109).unwrap(), "081804");
        assert_eq!(code_at(RFC_SECRET, 2_000_000_000).unwrap(), "279037");
    }

    #[test]
    fn normalizes_uri_and_spacing() {
        let uri = format!("otpauth://totp/Example:user?secret={}&issuer=Example", RFC_SECRET.to_lowercase());
        assert_eq!(normalize_secret(&uri).unwrap(), RFC_SECRET);
        assert_eq!(normalize_secret("gezd gnbv gy3t qojq gezd gnbv gy3t qojq").unwrap(), RFC_SECRET);
        assert!(normalize_secret("not-base32!").is_err());
    }
}
