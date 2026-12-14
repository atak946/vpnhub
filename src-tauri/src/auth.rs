//! `openconnect --authenticate` kullanıcı yetkisinde çalışır: şifre/OTP/sertifika
//! onayı burada yapılır, sonunda ağ uzantısına verilecek session cookie elde edilir.
//!
//! openconnect TTY olmadan da prompt'ları stderr'e yazıp cevabı stdin'den okur.
//! Satır sonu gelmeden bekleyen bir stderr parçası = prompt kabul edilir.

use std::io::{Read, Write};
#[cfg(not(windows))]
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::profiles::Profile;

#[cfg(not(windows))]
const OPENCONNECT_CANDIDATES: &[&str] = &[
    "/opt/homebrew/bin/openconnect",
    "/usr/local/bin/openconnect",
    "/usr/bin/openconnect",
];

/// Windows: openconnect uygulamayla birlikte kurulur (<kurulum>\openconnect\openconnect.exe)
#[cfg(windows)]
const BUNDLED_OPENCONNECT: &str = "openconnect\\openconnect.exe";
/// Windows: konsol penceresi açmadan çalıştır
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
const MISSING_OPENCONNECT: &str = "openconnect bulunamadı. VPN Hub'ı yeniden kurun.";
#[cfg(not(windows))]
const MISSING_OPENCONNECT: &str = "openconnect bulunamadı. Terminalde `brew install openconnect` çalıştırın.";

/// Prompt tamamlandı saymak için stderr'de beklenen sessizlik süresi
const PROMPT_IDLE: Duration = Duration::from_millis(350);
/// İptal hatası: UI bunu hata olarak göstermez
pub const CANCELLED: &str = "İptal edildi";
const AUTH_TIMEOUT: Duration = Duration::from_secs(300);

pub fn find_openconnect() -> Option<String> {
    if let Ok(p) = std::env::var("VPNHUB_OPENCONNECT") {
        return Some(p);
    }
    find_platform_openconnect()
}

#[cfg(not(windows))]
fn find_platform_openconnect() -> Option<String> {
    OPENCONNECT_CANDIDATES.iter().copied().find(|p| Path::new(p).exists()).map(String::from)
}

#[cfg(windows)]
fn find_platform_openconnect() -> Option<String> {
    let p = std::env::current_exe().ok()?.parent()?.join(BUNDLED_OPENCONNECT);
    p.is_file().then(|| p.display().to_string())
}

#[derive(Debug, Clone, Default)]
pub struct AuthResult {
    pub cookie: String,
    pub connect_url: String,
    pub fingerprint: Option<String>,
    pub resolve: Option<String>,
    /// Bu oturumda kullanıcının yaptığı seçimler (etiket, seçenek): profile kaydedilir
    pub choices: Vec<(String, String)>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Prompt {
    pub profile_id: String,
    pub profile_name: String,
    pub text: String,
    pub secret: bool,
    /// `Realm: [a|b]:` gibi seçim prompt'larında seçenekler (boşsa serbest metin)
    pub options: Vec<String>,
    /// Prompt'tan önceki son log satırları (sertifika uyarısı gibi bağlam için)
    pub context: Vec<String>,
}

/// UI ile iletişim: log satırı yaz, prompt sor (None = iptal)
pub trait AuthUi {
    fn log(&self, line: &str);
    fn ask(&self, prompt: Prompt) -> Option<String>;
    /// Kullanıcı bağlanmayı iptal etti mi (prompt dışında da kontrol edilir)
    fn cancelled(&self) -> bool {
        false
    }
}

/// Homebrew: <prefix>/Cellar/openconnect/<ver>/bin/openconnect -> ../libexec/openconnect/tncc-emulate.py
/// Windows'ta Host Checker emülatörü yok (Python betiği; pakete dahil değil).
#[cfg(not(windows))]
fn find_tncc(oc: &std::path::Path) -> Option<std::path::PathBuf> {
    let real = std::fs::canonicalize(oc).ok()?;
    let p = real.parent()?.parent()?.join("libexec/openconnect/tncc-emulate.py");
    p.is_file().then_some(p)
}

pub fn server_url(server: &str) -> String {
    let s = server.trim();
    if s.starts_with("https://") || s.starts_with("http://") {
        s.to_string()
    } else {
        format!("https://{s}")
    }
}

/// Keychain'den gelen, prompt'lara otomatik girilen bilgiler
#[derive(Default)]
pub struct Credentials {
    pub password: Option<String>,
    /// Base32 TOTP anahtarı: ikinci faktör sorulunca kod üretilir
    pub totp_secret: Option<String>,
}

/// İkinci faktör (OTP) soruları: Juniper/nc "password#2", diğerlerinde token/OTP
fn is_second_factor(lower: &str) -> bool {
    ["password#2", "token", "passcode", "secondary", "otp", "verification code"].iter().any(|k| lower.contains(k))
}

pub fn authenticate(profile: &Profile, creds: Credentials, ui: &dyn AuthUi) -> Result<AuthResult, String> {
    let oc = find_openconnect().ok_or(MISSING_OPENCONNECT)?;

    #[cfg(not(windows))]
    let tncc = if profile.protocol == "nc" { find_tncc(std::path::Path::new(&oc)) } else { None };
    #[cfg(windows)]
    let tncc: Option<std::path::PathBuf> = None;
    let mut cmd = Command::new(oc);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.arg("--authenticate").arg(format!("--protocol={}", profile.protocol));
    // Juniper/Pulse Host Checker: openconnect'in kendi TNCC emülatörü (kullanıcı yetkisinde çalışır)
    if let Some(t) = &tncc {
        cmd.arg(format!("--csd-wrapper={}", t.display()));
    }
    if !profile.username.is_empty() {
        cmd.arg(format!("--user={}", profile.username));
    }
    if let Some(sc) = &profile.servercert {
        cmd.arg(format!("--servercert={sc}"));
    }
    cmd.arg(server_url(&profile.server));
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Türkçe/İngilizce dışı locale'de prompt metinleri değişmesin
    cmd.env("LANG", "C").env("LC_ALL", "C");

    let mut child = cmd.spawn().map_err(|e| format!("openconnect başlatılamadı: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("stdin yok")?;

    let (out_tx, out_rx) = mpsc::channel::<String>();
    let mut stdout = child.stdout.take().ok_or("stdout yok")?;
    thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        let _ = out_tx.send(s);
    });

    let (err_tx, err_rx) = mpsc::channel::<Vec<u8>>();
    let mut stderr = child.stderr.take().ok_or("stderr yok")?;
    thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match stderr.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if err_tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut choices = Vec::new();
    let result = drive(&mut child, &mut stdin, &err_rx, profile, &creds, ui, &mut choices);
    if result.is_err() {
        let _ = child.kill();
    }
    drop(stdin);
    let status = child.wait().map_err(|e| e.to_string())?;
    let mut tail = result?;

    let stdout_text = out_rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
    let mut parsed = parse_auth_output(&stdout_text);
    parsed.choices = choices;
    if !status.success() || parsed.cookie.is_empty() {
        tail.retain(|l| !l.trim().is_empty());
        let last: Vec<String> = tail.iter().rev().take(4).rev().cloned().collect();
        return Err(if last.is_empty() {
            format!("Kimlik doğrulama başarısız ({status})")
        } else {
            format!("Kimlik doğrulama başarısız: {}", last.join(" | "))
        });
    }
    Ok(parsed)
}

/// stderr'i okuyup prompt'lara cevap verir. Dönen değer: son log satırları.
fn drive(
    child: &mut Child,
    stdin: &mut std::process::ChildStdin,
    err_rx: &Receiver<Vec<u8>>,
    profile: &Profile,
    creds: &Credentials,
    ui: &dyn AuthUi,
    choices: &mut Vec<(String, String)>,
) -> Result<Vec<String>, String> {
    let started = Instant::now();
    let mut partial: Vec<u8> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut password_used = false;
    let mut username_used = false;
    let mut totp_used = false;
    let password = &creds.password;

    loop {
        if ui.cancelled() {
            return Err(CANCELLED.into());
        }
        if started.elapsed() > AUTH_TIMEOUT {
            return Err("Kimlik doğrulama zaman aşımına uğradı".into());
        }
        match err_rx.recv_timeout(PROMPT_IDLE) {
            Ok(chunk) => {
                partial.extend_from_slice(&chunk);
                while let Some(pos) = partial.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = partial.drain(..=pos).collect();
                    let text = String::from_utf8_lossy(&line).trim_end().to_string();
                    ui.log(&text);
                    lines.push(text);
                    if lines.len() > 50 {
                        lines.remove(0);
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if !partial.is_empty() {
                    let text = String::from_utf8_lossy(&partial).trim_end().to_string();
                    ui.log(&text);
                    lines.push(text);
                }
                return Ok(lines);
            }
            Err(RecvTimeoutError::Timeout) => {
                if partial.is_empty() {
                    if let Ok(Some(_)) = child.try_wait() {
                        // stderr thread'inin kalan veriyi bitirmesini bekle
                        continue;
                    }
                    continue;
                }
                let text = String::from_utf8_lossy(&partial).trim().to_string();
                if !is_prompt(&text) {
                    continue;
                }
                partial.clear();
                ui.log(&text);
                let lower = text.to_lowercase();

                let answer = if lower.contains("password") && !lower.contains("new") && !is_second_factor(&lower) && password.is_some() && !password_used {
                    password_used = true;
                    password.clone()
                } else if (lower.contains("username") || lower.starts_with("user")) && !profile.username.is_empty() && !username_used {
                    username_used = true;
                    Some(profile.username.clone())
                } else if let Some(code) = creds
                    .totp_secret
                    .as_deref()
                    .filter(|_| !totp_used && is_second_factor(&lower) && split_options(&text).1.is_empty())
                {
                    totp_used = true;
                    ui.log("→ doğrulama kodu otomatik üretildi (TOTP)");
                    Some(crate::totp::current_code(code)?)
                } else if let Some(saved) = saved_choice(profile, &text) {
                    ui.log(&format!("→ {saved} (kayıtlı seçim)"));
                    Some(saved)
                } else {
                    let (label, options) = split_options(&text);
                    let is_choice = !options.is_empty();
                    let key = label.clone();
                    let label_lower = label.to_lowercase();
                    let secret = options.is_empty()
                        && ["password", "passcode", "pin", "otp", "token", "code", "response", "challenge"]
                            .iter()
                            .any(|k| label_lower.contains(k));
                    let context = lines.iter().rev().take(8).rev().cloned().collect();
                    let picked = ui.ask(Prompt {
                        profile_id: profile.id.clone(),
                        profile_name: profile.name.clone(),
                        text: label,
                        secret,
                        options,
                        context,
                    })
                    .ok_or(CANCELLED)?;
                    if is_choice {
                        choices.push((key, picked.clone()));
                    }
                    Some(picked)
                };
                let value = answer.unwrap_or_default();
                if value.contains('\n') {
                    return Err("Geçersiz giriş".into());
                }
                stdin
                    .write_all(format!("{value}\n").as_bytes())
                    .and_then(|_| stdin.flush())
                    .map_err(|e| format!("openconnect'e yazılamadı: {e}"))?;
            }
        }
    }
}

fn is_prompt(text: &str) -> bool {
    let t = text.trim_end();
    t.ends_with(':') || t.ends_with('?') || t.ends_with(">") || t.ends_with(']')
}

/// `Realm: [a|b|c]:` -> ("Realm", ["a","b","c"]). Seçim yoksa metin aynen, liste boş.
fn split_options(text: &str) -> (String, Vec<String>) {
    let t = text.trim_end().trim_end_matches(':').trim_end();
    if let (Some(start), true) = (t.rfind('['), t.ends_with(']')) {
        let inner = &t[start + 1..t.len() - 1];
        if inner.contains('|') {
            let options: Vec<String> =
                inner.split('|').map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
            let label = t[..start].trim_end().trim_end_matches(':').trim_end().to_string();
            return (label, options);
        }
    }
    (text.to_string(), Vec::new())
}

/// Seçim prompt'u için profilde kayıtlı ve hâlâ geçerli bir seçenek varsa onu döner.
fn saved_choice(profile: &Profile, text: &str) -> Option<String> {
    let (label, options) = split_options(text);
    profile.choices.get(&label).filter(|v| options.contains(v)).cloned()
}

/// COOKIE='...' biçimindeki satırları çözer (openconnect shell-quote kullanır: '\'' kaçışı).
pub fn parse_auth_output(s: &str) -> AuthResult {
    let mut r = AuthResult::default();
    for line in s.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = unquote(v.trim());
        match k.trim() {
            "COOKIE" => r.cookie = v,
            "CONNECT_URL" => r.connect_url = v,
            "FINGERPRINT" if !v.is_empty() => r.fingerprint = Some(v),
            "RESOLVE" if !v.is_empty() => r.resolve = Some(v),
            _ => {}
        }
    }
    r
}

fn unquote(v: &str) -> String {
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        v[1..v.len() - 1].replace("'\\''", "'")
    } else {
        v.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_authenticate_output() {
        let out = "COOKIE='DSID=abc'\\''def'\nHOST='1.2.3.4'\nCONNECT_URL='https://vpn.x.com:10443/'\nFINGERPRINT='pin-sha256:AAA='\nRESOLVE='vpn.x.com:1.2.3.4'\n";
        let r = parse_auth_output(out);
        assert_eq!(r.cookie, "DSID=abc'def");
        assert_eq!(r.connect_url, "https://vpn.x.com:10443/");
        assert_eq!(r.fingerprint.as_deref(), Some("pin-sha256:AAA="));
        assert_eq!(r.resolve.as_deref(), Some("vpn.x.com:1.2.3.4"));
    }

    /// Sahte openconnect: kullanıcı/şifre, OTP ve sertifika onayı sorar, sonra çerez basar.
    #[test]
    fn drives_interactive_authentication() {
        use std::sync::Mutex;
        let dir = std::env::temp_dir().join(format!("vpnhub-auth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake-oc");
        std::fs::write(
            &script,
            r#"#!/bin/bash
echo "POST https://vpn.x.com/" >&2
echo "Server certificate verify failed: signer not found" >&2
printf "Enter 'yes' to accept, 'no' to abort; anything else to view: " >&2
read cert; [ "$cert" = "yes" ] || { echo "Rejected" >&2; exit 1; }
printf "Password:" >&2
read pw; [ "$pw" = "s3cret" ] || { echo "Login failed" >&2; exit 1; }
printf "Response:" >&2
read otp; [ "$otp" = "123456" ] || { echo "Bad OTP" >&2; exit 1; }
echo "COOKIE='SVPNCOOKIE=abc'"
echo "CONNECT_URL='https://203.0.113.10:10443/'"
echo "FINGERPRINT='pin-sha256:Zm9v'"
"#,
        )
        .unwrap();
        std::process::Command::new("chmod").arg("+x").arg(&script).status().unwrap();
        std::env::set_var("VPNHUB_OPENCONNECT", &script);

        struct Ui(Mutex<Vec<String>>);
        impl AuthUi for Ui {
            fn log(&self, _l: &str) {}
            fn ask(&self, p: Prompt) -> Option<String> {
                self.0.lock().unwrap().push(format!("{}|{}", p.text, p.secret));
                if p.text.contains("accept") { Some("yes".into()) } else { Some("123456".into()) }
            }
        }
        let ui = Ui(Mutex::new(vec![]));
        let profile = Profile {
            id: "fg".into(),
            name: "FortiGate".into(),
            protocol: "fortinet".into(),
            server: "203.0.113.10:10443".into(),
            username: "user".into(),
            servercert: None,
            choices: Default::default(),
            has_password: true,
            has_totp: false,
            routes: vec![],
            dns_domains: vec![],
            health_host: None,
            ovpn: None,
        };
        let r = authenticate(&profile, Credentials { password: Some("s3cret".into()), totp_secret: None }, &ui).expect("auth ok");
        assert_eq!(r.cookie, "SVPNCOOKIE=abc");
        assert_eq!(r.fingerprint.as_deref(), Some("pin-sha256:Zm9v"));
        let asked = ui.0.lock().unwrap().clone();
        assert_eq!(asked.len(), 2, "{asked:?}"); // sertifika + OTP; şifre otomatik
        assert!(asked[1].ends_with("|true"));

        // Yanlış şifre -> anlamlı hata
        let err = authenticate(&profile, Credentials { password: Some("wrong".into()), totp_secret: None }, &ui).unwrap_err();
        assert!(err.contains("Login failed"), "{err}");
    }

    #[test]
    fn prompt_detection() {
        assert!(is_prompt("Password:"));
        assert!(is_prompt("Enter 'yes' to accept, 'no' to abort; anything else to view:"));
        assert!(!is_prompt("Connected to 1.2.3.4:443"));
    }

    #[test]
    fn choice_prompt() {
        let (label, opts) = split_options("Realm: [CORP_otp|PARTNER_otp]:");
        assert_eq!(label, "Realm");
        assert_eq!(opts, vec!["CORP_otp", "PARTNER_otp"]);
        let (label, opts) = split_options("Password:");
        assert_eq!(label, "Password:");
        assert!(opts.is_empty());
    }
}
