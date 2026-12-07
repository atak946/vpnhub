//! Sağlık kontrolü: bağlıyken profilde tanımlı iç adrese ping atar. Tünel "bağlı"
//! görünüp trafik geçmiyorsa kullanıcı bunu panelde görür.

use serde::Serialize;
use std::process::{Command, Stdio};

const PING: &str = "/sbin/ping";
const TIMEOUT_SECS: &str = "3";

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
pub fn probe(host: &str) -> (bool, Option<f64>) {
    let out = Command::new(PING)
        .args(["-c", "1", "-t", TIMEOUT_SECS, "--", host])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(out) = out else { return (false, None) };
    (out.status.success(), parse_latency(&String::from_utf8_lossy(&out.stdout)))
}

/// "... time=12.345 ms" -> 12.345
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
