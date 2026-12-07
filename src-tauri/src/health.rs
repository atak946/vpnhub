//! Sağlık kontrolü: bağlıyken profilde tanımlı iç adrese ping atar. Tünel "bağlı"
//! görünüp trafik geçmiyorsa kullanıcı bunu panelde görür.

use serde::Serialize;
use std::process::{Command, Stdio};

#[cfg(not(windows))]
const PING: &str = "/sbin/ping";
#[cfg(not(windows))]
const TIMEOUT_SECS: &str = "3";
#[cfg(windows)]
const TIMEOUT_MS: &str = "3000";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize)]
pub struct Health {
    pub profile_id: String,
    pub host: String,
    pub ok: bool,
    pub latency_ms: Option<f64>,
    /// Unix epoch saniye
    pub checked_at: u64,
}

/// Tek ping. Host profil kaydında doğrulanmış olmalı (exec'e doğrudan argüman gider, shell yok).
#[cfg(not(windows))]
pub fn probe(host: &str) -> (bool, Option<f64>) {
    let out = Command::new(PING)
        .args(["-c", "1", "-t", TIMEOUT_SECS, "--", host])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(out) = out else { return (false, None) };
    (out.status.success(), parse_latency(&String::from_utf8_lossy(&out.stdout)))
}

/// Windows: ping çıktısı yerelleştirilmiş ("time=", "süre=") ve "hedefe ulaşılamıyor"da da
/// çıkış kodu 0 olabilir; başarıyı dilden bağımsız "TTL=" ile, süreyi "=12ms"/"<1ms" ile okur.
#[cfg(windows)]
pub fn probe(host: &str) -> (bool, Option<f64>) {
    use std::os::windows::process::CommandExt;
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let ping = std::path::Path::new(&system_root).join("System32").join("PING.EXE");
    let out = Command::new(ping)
        .args(["-n", "1", "-w", TIMEOUT_MS, host])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(out) = out else { return (false, None) };
    let text = String::from_utf8_lossy(&out.stdout);
    (text.contains("TTL="), parse_latency_windows(&text))
}

/// "... süre=12ms TTL=63" / "time<1ms" -> 12 / 1
#[cfg(windows)]
fn parse_latency_windows(text: &str) -> Option<f64> {
    let ms = text.find("ms")?;
    let start = text[..ms].rfind(['=', '<'])? + 1;
    text[start..ms].trim().parse::<f64>().ok().map(|v| v.max(1.0))
}

/// "... time=12.345 ms" -> 12.345
#[cfg_attr(windows, allow(dead_code))]
fn parse_latency(text: &str) -> Option<f64> {
    text.split("time=").nth(1)?.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::parse_latency;

    #[test]
    fn parses_latency() {
        assert_eq!(parse_latency("64 bytes from 10.0.0.1: icmp_seq=0 ttl=63 time=12.345 ms"), Some(12.345));
        assert_eq!(parse_latency("Request timeout for icmp_seq 0"), None);
    }
}
