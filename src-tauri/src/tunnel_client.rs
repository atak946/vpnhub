//! Ağ uzantısı kontrol aracı (`vpnhub-tunnelctl`) istemcisi.
//!
//! Tünel root helper yerine macOS Network Extension'da çalışır. Uzantıyı yöneten Apple
//! API'leri (NETunnelProviderManager, OSSystemExtensionRequest) imzalı bir uygulama paketi
//! gerektirdiği için onları küçük bir Swift aracı çağırır; bu modül o aracı alt süreç olarak
//! çalıştırır. Her komut stdout'a tek satır JSON yazar; cookie sadece stdin'den gider.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use vpnhub_proto::LogLine;

const ENV_OVERRIDE: &str = "VPNHUB_TUNNELCTL";
/// Paketlenmiş uygulamada kontrol aracı iç içe bir uygulama olarak durur
/// (Contents/Helpers/VPNHubNE.app). Ağ uzantısı yetkileri profil ister; macOS profili
/// sadece kendi paketi olan binary'lere uygular, ayrı bir binary'yi öldürür.
const BUNDLED_REL: &str = "../Helpers/VPNHubNE.app/Contents/MacOS/VPNHubNE";
/// Kurulu uygulamanın kontrol aracı. `tauri dev` bunu kullanır: ayrı imzalı geliştirme aracı aynı
/// uzantı kimliğini taşır, ikisi sırayla kullanılınca birbirinin uzantısını ve izinlerini ezer.
const INSTALLED_PATH: &str = "/Applications/VPN Hub.app/Contents/Helpers/VPNHubNE.app/Contents/MacOS/VPNHubNE";
/// Uygulama kurulu değilse: macos-ne/scripts/dev-install.sh ile kurulan geliştirme aracı
const DEV_PATH: &str = "/Applications/VPNHubNE.app/Contents/MacOS/VPNHubNE";

const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
const STOP_TIMEOUT: Duration = Duration::from_secs(20);
const ACTIVATE_TIMEOUT: Duration = Duration::from_secs(75);
const WAIT_POLL: Duration = Duration::from_millis(50);
const WATCH_RESTART_DELAY: Duration = Duration::from_secs(3);
const FALLBACK_POLL: Duration = Duration::from_secs(5);

/// Uzantının bildirdiği tünel durumu (sözleşme: tunnelctl `status`)
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct TunnelStatus {
    /// idle | connecting | connected | disconnecting | reasserting | invalid
    pub state: String,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub connected_since: Option<u64>,
    pub last_error: Option<String>,
}

/// `connect` komutunun stdin'i
#[derive(Serialize)]
pub struct ConnectRequest<'a> {
    pub url: &'a str,
    pub cookie: &'a str,
    pub protocol: &'a str,
    pub servercert: &'a str,
    pub routes: String,
    pub dns_domains: String,
    pub profile_id: &'a str,
    pub profile_name: &'a str,
    /// OpenVPN: profil metni ve kimlik bilgileri (openconnect bağlantılarında boş)
    #[serde(flatten)]
    pub openvpn: Option<OpenVpnRequest<'a>>,
}

/// OpenVPN bağlantısının ek alanları. Cookie gibi sadece stdin'den/pipe'tan gider.
#[derive(Serialize, Default)]
pub struct OpenVpnRequest<'a> {
    /// Sunucu adı (macOS VPN yapılandırmasında gösterilir)
    pub server: &'a str,
    pub config: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dynamic_cookie: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_password: Option<&'a str>,
}

#[derive(Deserialize)]
struct ExtensionReply {
    extension: String,
    /// Çalışan uzantı paketle gelenden farklı sürümde
    #[serde(default)]
    outdated: bool,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct LogsReply {
    lines: Vec<LogLine>,
}

/// Mantıksal hata alanı (tüm cevaplarda olabilir)
#[derive(Deserialize)]
struct ErrorField {
    #[serde(default)]
    error: Option<String>,
}

/// Uygulama paketinin içindeki kontrol aracı (varsa)
pub fn bundled_path() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join(BUNDLED_REL);
    p.is_file().then_some(p)
}

/// Kontrol aracının yolu: env > paket içi > kurulu uygulama > geliştirme kurulumu
pub fn ctl_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(ENV_OVERRIDE).map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    if let Some(bundled) = bundled_path() {
        return Some(bundled);
    }
    [INSTALLED_PATH, DEV_PATH].into_iter().map(PathBuf::from).find(|p| p.is_file())
}

fn missing() -> String {
    "Ağ uzantısı kontrol aracı bulunamadı. VPN Hub /Applications klasörüne kurulu olmalı.".into()
}

/// Komutu çalıştırır, süre dolarsa öldürür, stdout'un ilk satırını döner.
fn run(args: &[&str], stdin: Option<&[u8]>, timeout: Duration) -> Result<String, String> {
    let path = ctl_path().ok_or_else(missing)?;
    let mut child = Command::new(&path)
        .args(args)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Kontrol aracı çalıştırılamadı: {e}"))?;
    // Pipe tamponu dolup araç bloklanmasın: çıktılar paralel okunur
    let out_reader = child.stdout.take().map(|mut o| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = o.read_to_string(&mut s);
            s
        })
    });
    let err_reader = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = e.read_to_string(&mut s);
            s
        })
    });
    if let (Some(data), Some(mut w)) = (stdin, child.stdin.take()) {
        w.write_all(data).map_err(|e| format!("Kontrol aracına yazılamadı: {e}"))?;
        // drop: stdin kapanır, araç EOF görür
    }
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Kontrol aracı {} sn içinde cevap vermedi ({})", timeout.as_secs(), args.join(" ")));
            }
            Ok(None) => std::thread::sleep(WAIT_POLL),
            Err(e) => return Err(e.to_string()),
        }
    };
    let out = out_reader.and_then(|h| h.join().ok()).unwrap_or_default();
    if !status.success() {
        let err = err_reader.and_then(|h| h.join().ok()).unwrap_or_default();
        let detail = if err.trim().is_empty() { out.trim() } else { err.trim() };
        return Err(format!("Kontrol aracı hata verdi ({status}): {detail}"));
    }
    out.lines()
        .find(|l| !l.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| "Kontrol aracı boş cevap döndü".into())
}

fn parse<T: for<'de> Deserialize<'de>>(line: &str) -> Result<T, String> {
    serde_json::from_str(line).map_err(|e| format!("Kontrol aracının cevabı okunamadı: {e}"))
}

fn logical_error(line: &str) -> Option<String> {
    serde_json::from_str::<ErrorField>(line).ok().and_then(|e| e.error)
}

pub fn ext_status() -> Result<String, String> {
    let line = run(&["ext-status"], None, STATUS_TIMEOUT)?;
    Ok(parse::<ExtensionReply>(&line)?.extension)
}

/// Uygulama güncellendiyse çalışan eski uzantıyı paketle gelenle değiştirir. Açık tüneli
/// düşürür; tünel kapalıyken çağrılmalı. Dönüş: değiştirildi mi.
pub fn refresh_outdated() -> Result<bool, String> {
    // Geliştirme çalıştırması sistemdeki uzantıyı değiştirmez
    if bundled_path().is_none() {
        return Ok(false);
    }
    let line = run(&["ext-status"], None, STATUS_TIMEOUT)?;
    if !parse::<ExtensionReply>(&line)?.outdated {
        return Ok(false);
    }
    match activate()? {
        (state, None) if state == "enabled" => Ok(true),
        (state, err) => Err(err.unwrap_or(state)),
    }
}

/// Dönüş: (uzantı durumu, hata)
pub fn activate() -> Result<(String, Option<String>), String> {
    let line = run(&["activate"], None, ACTIVATE_TIMEOUT)?;
    let r: ExtensionReply = parse(&line)?;
    Ok((r.extension, r.error))
}

pub fn status() -> Result<TunnelStatus, String> {
    let line = run(&["status"], None, STATUS_TIMEOUT)?;
    if let Some(e) = logical_error(&line) {
        return Err(e);
    }
    parse(&line)
}

/// Bağlanana ya da düşene dek bekler. Cookie argümana değil stdin'e yazılır.
pub fn connect(req: &ConnectRequest) -> Result<TunnelStatus, String> {
    let body = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    let line = run(&["connect"], Some(&body), CONNECT_TIMEOUT)?;
    if let Some(e) = logical_error(&line) {
        return Err(e);
    }
    let st: TunnelStatus = parse(&line)?;
    if st.state == "connected" {
        Ok(st)
    } else {
        Err(st.last_error.unwrap_or_else(|| "Tünel kurulamadı".into()))
    }
}

pub fn stop() -> Result<TunnelStatus, String> {
    let line = run(&["stop"], None, STOP_TIMEOUT)?;
    if let Some(e) = logical_error(&line) {
        return Err(e);
    }
    parse(&line)
}

pub fn logs(since: u64) -> Result<Vec<LogLine>, String> {
    let since = since.to_string();
    let line = run(&["logs", &since], None, STATUS_TIMEOUT)?;
    if let Some(e) = logical_error(&line) {
        return Err(e);
    }
    Ok(parse::<LogsReply>(&line)?.lines)
}

/// `watch` alt sürecini canlı tutar; her durum satırında `on_status` çağrılır.
/// Araç yoksa ya da watch çalışmıyorsa yavaş poll'a düşer. Çağıran thread'i bloklar.
pub fn watch_forever(on_status: impl Fn(Option<TunnelStatus>)) {
    loop {
        match spawn_watch() {
            Some(mut child) => {
                let reached_eof = read_watch(&mut child, &on_status);
                let _ = child.kill();
                let _ = child.wait();
                if !reached_eof {
                    on_status(status().ok());
                }
                std::thread::sleep(WATCH_RESTART_DELAY);
            }
            None => {
                on_status(status().ok());
                std::thread::sleep(FALLBACK_POLL);
            }
        }
    }
}

fn spawn_watch() -> Option<Child> {
    let path = ctl_path()?;
    // stdin açık tutulur: kapanınca araç çıkar (sözleşme)
    Command::new(path)
        .arg("watch")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

/// Satırları okur; okunabilir en az bir satır geldiyse true.
fn read_watch(child: &mut Child, on_status: &impl Fn(Option<TunnelStatus>)) -> bool {
    let Some(out) = child.stdout.take() else { return false };
    let mut any = false;
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        if let Ok(st) = serde_json::from_str::<TunnelStatus>(&line) {
            any = true;
            on_status(Some(st));
        }
    }
    any
}
