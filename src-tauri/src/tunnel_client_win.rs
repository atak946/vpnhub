//! Windows tünel servisi (`vpnhub-service`, LocalSystem) istemcisi.
//!
//! macOS'taki `tunnel_client.rs` ile aynı public API: lib.rs platformdan bağımsız kalır.
//! Servisle `\\.\pipe\vpnhub-tunnel` üzerinden satır başına bir JSON ile konuşulur; cookie
//! sadece pipe'tan gider. Servis, kurulum klasöründeki `vpnhub.exe` dışındaki istemcileri reddeder.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use vpnhub_proto::pipe::{ConnectParams, OpenVpnParams, Request, Response, PIPE_NAME, PROTO_VERSION};
use vpnhub_proto::{LogLine, State, Status};

const SERVICE_EXE: &str = "vpnhub-service.exe";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
const STOP_WAIT: Duration = Duration::from_secs(20);
const CONNECT_POLL: Duration = Duration::from_millis(500);
const WATCH_POLL: Duration = Duration::from_millis(1500);
/// Pipe meşgulse (tüm örnekler dolu) yeniden deneme
const BUSY_RETRIES: u32 = 10;
const BUSY_DELAY: Duration = Duration::from_millis(100);
/// ERROR_PIPE_BUSY
const PIPE_BUSY: i32 = 231;
/// ERROR_FILE_NOT_FOUND: servis çalışmıyor (pipe yok)
const NOT_FOUND: i32 = 2;

/// Tünel durumu (macOS sözleşmesiyle aynı alanlar)
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct TunnelStatus {
    /// idle | connecting | connected | disconnecting | reasserting | invalid
    pub state: String,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub connected_since: Option<u64>,
    pub last_error: Option<String>,
}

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

fn split_list(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect()
}

fn to_tunnel(s: Status) -> TunnelStatus {
    let state = match s.state {
        State::Idle | State::Failed => "idle",
        State::Connecting => "connecting",
        State::Connected => "connected",
        State::Disconnecting => "disconnecting",
    };
    TunnelStatus {
        state: state.into(),
        profile_id: s.profile_id,
        profile_name: s.profile_name,
        connected_since: s.connected_since,
        last_error: s.last_error,
    }
}

fn open_pipe() -> Result<File, std::io::Error> {
    let mut last = None;
    for _ in 0..BUSY_RETRIES {
        match OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
            Ok(f) => return Ok(f),
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => {
                last = Some(e);
                std::thread::sleep(BUSY_DELAY);
            }
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("pipe meşgul")))
}

fn service_missing() -> String {
    "VPN Hub tünel servisi çalışmıyor. VPN Hub'ı yeniden kurun.".into()
}

/// Tek istek/cevap. Servisin mantıksal hataları Err olarak döner.
fn request(req: &Request) -> Result<Response, String> {
    let pipe = open_pipe().map_err(|e| {
        if e.raw_os_error() == Some(NOT_FOUND) {
            service_missing()
        } else {
            format!("Tünel servisine bağlanılamadı: {e}")
        }
    })?;
    let mut writer = pipe.try_clone().map_err(|e| e.to_string())?;
    let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
    line.push('\n');
    writer.write_all(line.as_bytes()).map_err(|e| format!("Tünel servisine yazılamadı: {e}"))?;
    let mut resp = String::new();
    BufReader::new(pipe).read_line(&mut resp).map_err(|e| format!("Tünel servisi cevap vermedi: {e}"))?;
    match serde_json::from_str::<Response>(&resp).map_err(|e| format!("Tünel servisinin cevabı okunamadı: {e}"))? {
        Response::Error { message } => Err(message),
        other => Ok(other),
    }
}

fn service_status() -> Result<Status, String> {
    match request(&Request::Status)? {
        Response::Status(s) => Ok(s),
        _ => Err("Beklenmeyen cevap".into()),
    }
}

/// Kurulum klasöründeki servis exe'si (paketlenmiş kurulum)
pub fn bundled_path() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join(SERVICE_EXE);
    p.is_file().then_some(p)
}

/// macOS'taki kontrol aracının karşılığı: servis exe'si
pub fn ctl_path() -> Option<PathBuf> {
    bundled_path()
}

/// "enabled" (servis cevap veriyor), "not_installed" (pipe yok), "unknown" (reddetti / başka hata)
pub fn ext_status() -> Result<String, String> {
    Ok(match request(&Request::Ping) {
        Ok(Response::Pong { version }) if version == PROTO_VERSION => "enabled",
        Ok(_) => "unknown",
        Err(e) if e == service_missing() => "not_installed",
        Err(_) => "unknown",
    }
    .into())
}

/// Windows'ta servisi yükleyici günceller
pub fn refresh_outdated() -> Result<bool, String> {
    Ok(false)
}

/// Windows'ta servis yükleyiciyle kurulur; burada sadece durum bildirilir
pub fn activate() -> Result<(String, Option<String>), String> {
    let state = ext_status()?;
    let err = (state != "enabled").then(|| match request(&Request::Ping) {
        Err(e) if e != service_missing() => e,
        _ => service_missing(),
    });
    Ok((state, err))
}

pub fn status() -> Result<TunnelStatus, String> {
    service_status().map(to_tunnel)
}

/// Bağlanana ya da düşene dek bekler (servis Connect'i hemen kabul eder, tünel arkada kurulur)
pub fn connect(req: &ConnectRequest) -> Result<TunnelStatus, String> {
    let params = ConnectParams {
        profile_id: req.profile_id.into(),
        profile_name: req.profile_name.into(),
        protocol: req.protocol.into(),
        url: req.url.into(),
        cookie: req.cookie.into(),
        servercert: req.servercert.into(),
        routes: split_list(&req.routes),
        dns_domains: split_list(&req.dns_domains),
        openvpn: req.openvpn.as_ref().map(|o| OpenVpnParams {
            config: o.config.into(),
            username: o.username.map(Into::into),
            password: o.password.map(Into::into),
            response: o.response.map(Into::into),
            dynamic_cookie: o.dynamic_cookie.map(Into::into),
            key_password: o.key_password.map(Into::into),
        }),
    };
    match request(&Request::Connect(params))? {
        Response::Ok => {}
        _ => return Err("Beklenmeyen cevap".into()),
    }
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        let s = service_status()?;
        match s.state {
            State::Connected => return Ok(to_tunnel(s)),
            State::Failed | State::Idle => {
                return Err(s.last_error.unwrap_or_else(|| "Tünel kurulamadı".into()));
            }
            State::Connecting | State::Disconnecting if Instant::now() >= deadline => {
                return Err(format!("Tünel {} sn içinde kurulamadı", CONNECT_TIMEOUT.as_secs()));
            }
            _ => std::thread::sleep(CONNECT_POLL),
        }
    }
}

pub fn stop() -> Result<TunnelStatus, String> {
    match request(&Request::Disconnect)? {
        Response::Ok => {}
        _ => return Err("Beklenmeyen cevap".into()),
    }
    // Servis Disconnect'i kapanana dek bekleyerek cevaplar; yine de idle'ı doğrula
    let deadline = Instant::now() + STOP_WAIT;
    loop {
        let s = status()?;
        if s.state == "idle" || Instant::now() >= deadline {
            return Ok(s);
        }
        std::thread::sleep(CONNECT_POLL);
    }
}

pub fn logs(since: u64) -> Result<Vec<LogLine>, String> {
    match request(&Request::Logs { since })? {
        Response::Logs { lines } => Ok(lines),
        _ => Err("Beklenmeyen cevap".into()),
    }
}

/// Servis olay akışı sunmadığı için 1,5 sn'de bir durum sorar; değişince çağırır.
/// Çağıran thread'i bloklar.
pub fn watch_forever(on_status: impl Fn(Option<TunnelStatus>)) {
    let mut last: Option<Option<TunnelStatus>> = None;
    loop {
        let current = status().ok();
        if last.as_ref() != Some(&current) {
            on_status(current.clone());
            last = Some(current);
        }
        std::thread::sleep(WATCH_POLL);
    }
}
