//! `vpnc-wrapper` modu: openconnect `--script` olarak servis exe'sinin kendisini çağırır
//! (macOS'taki eski wrapper'ın Windows karşılığı). Ortam openconnect'ten gelir ve SYSTEM
//! olarak çalışır; bu yüzden her değer burada yeniden doğrulanır.
//!
//! - VPNHUB_ROUTES doluysa sunucunun ağ listesi yerine bunlar (CISCO_SPLIT_INC_*).
//! - VPNHUB_DNS_DOMAINS doluysa VPN DNS'i arayüze yazılmaz; her alan için NRPT kuralı
//!   (Comment "vpnhub") eklenir, kopunca silinir.
//! - Bağlantı ortamı state klasörüne yazılır: openconnect zorla kapatılırsa servis
//!   disconnect adımını bu ortamla kendisi çalıştırır.

use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::process::Command;

use vpnhub_proto::{parse_cidr, validate_domain};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::paths;

pub const ENV_ROUTES: &str = "VPNHUB_ROUTES";
pub const ENV_DNS_DOMAINS: &str = "VPNHUB_DNS_DOMAINS";
const NRPT_COMMENT: &str = "vpnhub";
const STATE_FILE: &str = "vpnc-env.json";
/// vpnc-script'in disconnect için ihtiyaç duyduğu değişkenler (gizli bilgi içermez)
const SAVED_PREFIXES: &[&str] = &[
    "INTERNAL_IP4_", "INTERNAL_IP6_", "CISCO_", "TUNDEV", "TUNIDX", "VPNGATEWAY", "VPNPID", "LOG_LEVEL", "IDLE_TIMEOUT",
    "VPNHUB_",
];

fn list_from(env: &BTreeMap<String, String>, name: &str) -> Vec<String> {
    env.get(name)
        .map(String::as_str)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn mask_of(len: u8) -> std::net::Ipv4Addr {
    std::net::Ipv4Addr::from(if len == 0 { 0 } else { u32::MAX << (32 - len) })
}

/// openconnect'in çağırdığı giriş noktası. Dönüş: vpnc-script'in çıkış kodu.
pub fn run() -> i32 {
    apply(&std::env::vars().collect())
}

/// vpnc-script'i verilen ortamla çalıştırır (openconnect'in ortamı ya da OpenVPN'in gönderdiği
/// ayarlardan servisin kurduğu ortam). "reason" ortamda olmalı.
pub fn apply(env: &BTreeMap<String, String>) -> i32 {
    let env = env.clone();
    let reason = env.get("reason").cloned().unwrap_or_default();
    if reason == "connect" {
        save_state(&env);
    }
    let code = run_script(&env, &reason);
    after_script(&env, &reason);
    code
}

/// vpnc-script-win.js'i (cscript, mutlak yol) değiştirilmiş ortamla çalıştırır
fn run_script(env: &BTreeMap<String, String>, reason: &str) -> i32 {
    let script = match paths::vpnc_script() {
        Ok(s) if s.is_file() => s,
        _ => {
            eprintln!("vpnc-wrapper: vpnc-script-win.js bulunamadı");
            return 1;
        }
    };
    let routes: Vec<(std::net::Ipv4Addr, u8)> =
        list_from(env, ENV_ROUTES).iter().filter_map(|r| parse_cidr(r).ok()).collect();
    let domains = valid_domains(env);

    let mut cmd = Command::new(paths::cscript());
    // Wrapper modunda env zaten süreç ortamı; temizlikte kayıttan gelen ortam
    cmd.arg("//nologo").arg(&script).creation_flags(CREATE_NO_WINDOW).envs(env).env("reason", reason);
    if !routes.is_empty() {
        for k in env.keys().filter(|k| k.starts_with("CISCO_SPLIT_INC")) {
            cmd.env_remove(k);
        }
        cmd.env("CISCO_SPLIT_INC", routes.len().to_string());
        for (i, (addr, len)) in routes.iter().enumerate() {
            cmd.env(format!("CISCO_SPLIT_INC_{i}_ADDR"), addr.to_string())
                .env(format!("CISCO_SPLIT_INC_{i}_MASK"), mask_of(*len).to_string())
                .env(format!("CISCO_SPLIT_INC_{i}_MASKLEN"), len.to_string())
                .env(format!("CISCO_SPLIT_INC_{i}_PROTOCOL"), "0")
                .env(format!("CISCO_SPLIT_INC_{i}_SPORT"), "0")
                .env(format!("CISCO_SPLIT_INC_{i}_DPORT"), "0");
        }
    }
    if !domains.is_empty() {
        // DNS arayüze yazılmasın; sadece NRPT kurallarıyla belirli alanlar VPN DNS'ine gider
        cmd.env_remove("INTERNAL_IP4_DNS").env_remove("CISCO_DEF_DOMAIN");
    }
    // Windows'ta openconnect betiği konsolsuz çalıştırır, çıktısı kaybolur: yakalanır ve yalnızca
    // hata olursa state klasörüne yazılır (başarılı bağlantıda iç ağ bilgisi diskte kalmasın)
    match cmd.output() {
        Ok(o) => {
            let code = o.status.code().unwrap_or(1);
            let log = paths::state_dir().ok().map(|d| d.join(format!("vpnc-{reason}.log")));
            if let Some(log) = log {
                if code != 0 || !o.stderr.is_empty() {
                    let _ = std::fs::create_dir_all(log.parent().unwrap_or(&log));
                    let text = format!(
                        "reason={reason} exit={code}\n--- stdout ---\n{}\n--- stderr ---\n{}\n",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    let _ = std::fs::write(&log, text);
                } else {
                    let _ = std::fs::remove_file(&log);
                }
            }
            code
        }
        Err(e) => {
            eprintln!("vpnc-wrapper: vpnc-script çalıştırılamadı: {e}");
            1
        }
    }
}

fn valid_domains(env: &BTreeMap<String, String>) -> Vec<String> {
    list_from(env, ENV_DNS_DOMAINS).into_iter().filter(|d| validate_domain(d).is_ok()).collect()
}

fn after_script(env: &BTreeMap<String, String>, reason: &str) {
    match reason {
        "connect" => {
            let domains = valid_domains(env);
            if !domains.is_empty() {
                add_nrpt(&domains, env.get("INTERNAL_IP4_DNS").map(String::as_str).unwrap_or(""));
            }
        }
        "disconnect" => {
            remove_nrpt();
            clear_state();
        }
        _ => {}
    }
}

fn powershell(command: &str) {
    let r = Command::new(paths::powershell())
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", command])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    if let Err(e) = r {
        eprintln!("vpnc-wrapper: powershell çalıştırılamadı: {e}");
    }
}

/// Alan adları ve DNS adresleri doğrulanmış; komuta sadece bu güvenli değerler girer
fn add_nrpt(domains: &[String], vpn_dns: &str) {
    let servers: Vec<String> = vpn_dns
        .split_whitespace()
        .filter(|s| s.parse::<std::net::Ipv4Addr>().is_ok())
        .map(|s| format!("'{s}'"))
        .collect();
    if servers.is_empty() {
        eprintln!("vpnc-wrapper: sunucu DNS adresi göndermedi, NRPT kuralı eklenmedi");
        return;
    }
    remove_nrpt();
    let rules: Vec<String> = domains
        .iter()
        .map(|d| {
            format!(
                "Add-DnsClientNrptRule -Namespace '.{d}' -NameServers {} -Comment '{NRPT_COMMENT}'",
                servers.join(",")
            )
        })
        .collect();
    powershell(&rules.join("; "));
}

pub fn remove_nrpt() {
    powershell(&format!(
        "Get-DnsClientNrptRule | Where-Object {{ $_.Comment -eq '{NRPT_COMMENT}' }} | Remove-DnsClientNrptRule -Force"
    ));
}

fn save_state(env: &BTreeMap<String, String>) {
    let saved: BTreeMap<&String, &String> =
        env.iter().filter(|(k, _)| SAVED_PREFIXES.iter().any(|p| k.starts_with(p))).collect();
    let Ok(dir) = paths::state_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string(&saved) {
        let _ = std::fs::write(dir.join(STATE_FILE), json);
    }
}

fn clear_state() {
    if let Ok(dir) = paths::state_dir() {
        let _ = std::fs::remove_file(dir.join(STATE_FILE));
    }
}

/// openconnect zorla kapatıldı ya da beklenmedik bitti: disconnect adımını kaydedilmiş
/// bağlantı ortamıyla servis çalıştırır (rotalar/DNS geri alınır), NRPT kuralları silinir.
pub fn cleanup_after_exit() {
    let saved: Option<BTreeMap<String, String>> = paths::state_dir()
        .ok()
        .and_then(|d| std::fs::read_to_string(d.join(STATE_FILE)).ok())
        .and_then(|s| serde_json::from_str(&s).ok());
    if let Some(env) = saved {
        let mut env: BTreeMap<String, String> =
            env.into_iter().filter(|(k, _)| SAVED_PREFIXES.iter().any(|p| k.starts_with(p))).collect();
        env.insert("reason".into(), "disconnect".into());
        let _ = run_script(&env, "disconnect");
    }
    remove_nrpt();
    clear_state();
}
