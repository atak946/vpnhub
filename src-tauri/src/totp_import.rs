//! Google Authenticator "Hesapları aktar" QR'ı: `otpauth-migration://offline?data=<base64 protobuf>`.
//! Yerelde çözülür. Alanlar: 1 = hesap {1 secret, 2 name, 3 issuer, 4 algorithm, 5 digits, 6 type}.

use serde::Serialize;

const SCHEME: &str = "otpauth-migration://";
const ALGORITHM_SHA1: u64 = 1;
const DIGITS_SIX: u64 = 1;
const TYPE_TOTP: u64 = 2;
const BROKEN: &str = "Authenticator aktarma kodu okunamadı";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Account {
    pub label: String,
    /// Base32
    pub secret: String,
}

pub fn is_migration(text: &str) -> bool {
    text.trim().starts_with(SCHEME)
}

/// Kullanılabilir (zaman tabanlı, 6 haneli, SHA1) hesaplar
pub fn parse(text: &str) -> Result<Vec<Account>, String> {
    let data = text.trim().split(['?', '&']).find_map(|kv| kv.strip_prefix("data=")).ok_or(BROKEN)?;
    let payload = base64_decode(&percent_decode(data).ok_or(BROKEN)?).ok_or(BROKEN)?;
    let mut accounts = Vec::new();
    for (number, value) in fields(&payload).ok_or(BROKEN)? {
        if let (1, Value::Bytes(entry)) = (number, value) {
            accounts.extend(account(entry).ok_or(BROKEN)?);
        }
    }
    if accounts.is_empty() {
        return Err("Bu QR'da kullanılabilir hesap yok (6 haneli, zamana bağlı kod gerekli)".into());
    }
    Ok(accounts)
}

/// Dış Option: bozuk veri; iç Option: desteklenmeyen kod türü
fn account(entry: &[u8]) -> Option<Option<Account>> {
    let (mut secret, mut name, mut issuer): (&[u8], String, String) = (&[], String::new(), String::new());
    let mut supported = true;
    for (number, value) in fields(entry)? {
        match (number, value) {
            (1, Value::Bytes(b)) => secret = b,
            (2, Value::Bytes(b)) => name = String::from_utf8_lossy(b).into_owned(),
            (3, Value::Bytes(b)) => issuer = String::from_utf8_lossy(b).into_owned(),
            // 0: belirtilmemiş, varsayılan kabul edilir
            (4, Value::Varint(v)) => supported &= v == 0 || v == ALGORITHM_SHA1,
            (5, Value::Varint(v)) => supported &= v == 0 || v == DIGITS_SIX,
            (6, Value::Varint(v)) => supported &= v == 0 || v == TYPE_TOTP,
            _ => {}
        }
    }
    if !supported || secret.is_empty() {
        return Some(None);
    }
    let label = match (issuer.is_empty(), name.is_empty()) {
        (false, false) => format!("{issuer} ({name})"),
        (false, true) => issuer,
        _ => name,
    };
    Some(Some(Account { label, secret: base32_encode(secret) }))
}

enum Value<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

fn fields(mut data: &[u8]) -> Option<Vec<(u64, Value<'_>)>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let key = varint(&mut data)?;
        let value = match key & 7 {
            0 => Value::Varint(varint(&mut data)?),
            2 => {
                let len = usize::try_from(varint(&mut data)?).ok()?;
                let bytes = data.get(..len)?;
                data = &data[len..];
                Value::Bytes(bytes)
            }
            _ => return None,
        };
        out.push((key >> 3, value));
    }
    Some(out)
}

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn percent_decode(s: &str) -> Option<String> {
    let mut parts = s.split('%');
    let mut out = parts.next()?.to_string();
    for part in parts {
        let code = u8::from_str_radix(part.get(..2)?, 16).ok()?;
        out.push(char::from(code));
        out.push_str(part.get(2..)?);
    }
    Some(out)
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn base32_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for &b in data {
        buf = (buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[(buf >> bits) as usize & 31]));
            buf &= (1 << bits) - 1;
        }
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[(buf << (5 - bits)) as usize & 31]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Uydurma hesap: anahtar RFC 6238'in test anahtarı ("12345678901234567890")
    const ONE: &str = "otpauth-migration://offline?data=CicKFDEyMzQ1Njc4OTAxMjM0NTY3ODkwEgR1c2VyGgNWUE4gASgBMAIQARgBIAA%3D";

    #[test]
    fn reads_exported_account() {
        let expected = Account { label: "VPN (user)".into(), secret: "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into() };
        assert_eq!(parse(ONE).unwrap(), vec![expected]);
    }

    #[test]
    fn rejects_counter_based_and_broken_codes() {
        let hotp = account(b"\x0a\x0a1234567890\x30\x01").unwrap();
        assert_eq!(hotp, None);
        assert!(parse("otpauth-migration://offline?data=CicK").is_err());
        assert!(parse("otpauth-migration://offline?data=%zz").is_err());
        assert!(parse("otpauth-migration://offline").is_err());
    }
}
