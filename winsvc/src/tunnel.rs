//! Tünel sürecini yönetir (openconnect.exe ya da OpenVPN için vpnhub-ovpn.exe, bkz. ovpn.rs):
//! tek tünel, durum, 2000 satırlık log.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use vpnhub_proto::pipe::{validate_connect, ConnectParams};
use vpnhub_proto::{LogLine, State, Status};
use windows_sys::Win32::System::Console::{
    AttachConsole, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler, CTRL_C_EVENT,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::{acl, paths, wrapper};

const MAX_LOG_LINES: usize = 2000;
const STOP_GRACE: Duration = Duration::from_secs(6);
const STOP_POLL: Duration = Duration::from_millis(200);
const EXIT_POLL: Duration = Duration::from_millis(500);
/// openconnect'in kullanacağı wintun arayüz adı
const INTERFACE_NAME: &str = "VPNHub";
/// Loglarda değeri gizlenecek bilinen çerez adları
const COOKIE_NAMES: &[&str] = &["DSID", "DSFirstAccess", "DSLastAccess", "SVPNCOOKIE", "webvpn", "authcookie", "MRHSession"];

pub struct Inner {
    pub(crate) state: State,
    pub(crate) profile_id: Option<String>,
    pub(crate) profile_name: Option<String>,
    pub(crate) connected_since: Option<u64>,
    pub(crate) last_error: Option<String>,
    pub(crate) child: Option<Child>,
    pub(crate) child_pid: Option<u32>,
    logs: VecDeque<LogLine>,
    log_seq: u64,
    /// Aktif oturumun cookie'si / şifresi: sadece loglarda maskelemek için bellekte
    pub(crate) secrets: Vec<String>,
    /// Loglarda ve hatalarda süreç adı (openconnect | OpenVPN)
    pub(crate) engine: &'static str,
    /// vpnhub-ovpn.exe'nin stdin'i: "stop" ve ayar cevapları buradan gider (openconnect'te yok)
    pub(crate) control: Option<Arc<Mutex<ChildStdin>>>,
}

pub type Shared = Arc<Mutex<Inner>>;

pub fn new_shared() -> Shared {
    Arc::new(Mutex::new(Inner {
        state: State::Idle,
        profile_id: None,
        profile_name: None,
        connected_since: None,
        last_error: None,
        child: None,
        child_pid: None,
        logs: VecDeque::new(),
        log_seq: 0,
        secrets: Vec::new(),
        engine: "openconnect",
        control: None,
    }))
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Bilinen çerez değerlerini ve aktif oturumun sırlarını maskeler
pub(crate) fn mask(line: &str, secrets: &[String]) -> String {
    let mut out = line.to_string();
    for s in secrets.iter().filter(|s| s.len() >= 4) {
        out = out.replace(s.as_str(), "<gizli>");
    }
    for name in COOKIE_NAMES {
        let key = format!("{name}=");
        let mut from = 0;
        while let Some(pos) = out[from..].find(&key).map(|p| p + from) {
            let start = pos + key.len();
            let end = out[start..].find([';', ' ', '&', '\'', '"']).map_or(out.len(), |e| start + e);
            out.replace_range(start..end, "<gizli>");
            from = start + "<gizli>".len();
        }
    }
    out
}

pub fn push_log(inner: &mut Inner, text: impl Into<String>) {
    inner.log_seq += 1;
    let text = mask(&text.into(), &inner.secrets);
    inner.logs.push_back(LogLine { seq: inner.log_seq, ts: now(), text });
    while inner.logs.len() > MAX_LOG_LINES {
        inner.logs.pop_front();
    }
}

pub fn status_of(inner: &Inner) -> Status {
    Status {
        state: inner.state,
        profile_id: inner.profile_id.clone(),
        profile_name: inner.profile_name.clone(),
        connected_since: inner.connected_since,
        last_error: inner.last_error.clone(),
        log_seq: inner.log_seq,
    }
}

pub fn logs_since(inner: &Inner, since: u64) -> Vec<LogLine> {
    inner.logs.iter().filter(|l| l.seq > since).cloned().collect()
}

/// "Configured as 10.x.x.x, with SSL connected ..." / "Connected as ..., using SSL ..."
fn looks_connected(line: &str) -> bool {
    let l = line.to_lowercase();
    l.contains("configured as") || (l.contains("connected") && l.contains(" as ") && l.contains("using"))
}

/// Kurulu tünel koptu, openconnect yeniden bağlanmayı deniyor
fn looks_reconnecting(line: &str) -> bool {
    ["Read error on SSL session", "SSL negotiation with", "Failed to reconnect to"].iter().any(|p| line.starts_with(p))
}

/// Yeniden bağlanmada "Configured as" tekrar yazılmaz; TLS'in kurulması kanıt sayılır
fn looks_reconnected(line: &str) -> bool {
    line.starts_with("Connected to HTTPS on")
}

pub(crate) fn looks_error(line: &str) -> bool {
    let l = line.to_lowercase();
    l.contains("fail") || l.contains("error") || l.contains("denied") || l.contains("refused")
}

/// Temiz ortam: kullanıcıdan gelebilecek değişkenler SYSTEM süreçlerine geçmesin
pub(crate) fn clean_env(cmd: &mut Command, p: &ConnectParams) {
    let sys32 = paths::system32();
    let root = sys32.parent().map(|r| r.to_path_buf()).unwrap_or_default();
    cmd.env_clear()
        .env("SystemRoot", &root)
        .env("WINDIR", &root)
        // vpnc-script-win.js komutları "%comspec% /C ..." ile çalıştırır; env_clear bunu da siler
        .env("ComSpec", sys32.join("cmd.exe"))
        .env("PATH", format!("{};{}", sys32.display(), sys32.join("Wbem").display()))
        .env("TEMP", root.join("Temp"))
        .env("TMP", root.join("Temp"))
        .env(wrapper::ENV_ROUTES, p.routes.join(","))
        .env(wrapper::ENV_DNS_DOMAINS, p.dns_domains.join(","));
}

/// openconnect `--script` değeri. Windows'ta openconnect betiği her zaman
/// `cscript.exe /e:JScript "<yol>"` ile çalıştırır (libopenconnect'te doğrulandı): doğrudan bir
/// .exe verilirse cscript onu JScript sanıp 1 koduyla çıkar ve wrapper hiç çalışmaz. Bu yüzden
/// küçük bir .js dosyası yazılır; o da `vpnhub-service.exe vpnc-wrapper`'ı çağırır (ortam, yani
/// "reason" ve CISCO_* değişkenleri, çocuğa aynen geçer) ve çıkış kodunu döndürür.
/// Dosya her bağlanışta yeniden yazılır (state klasörü sadece yönetici/SYSTEM'e yazılabilir).
fn script_arg() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_s = exe.to_string_lossy().to_string();
    if exe_s.contains('"') || exe_s.chars().any(|c| c.is_control()) {
        return Err("servis yolu geçersiz karakter içeriyor".into());
    }
    let dir = paths::state_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("state klasörü oluşturulamadı: {e}"))?;
    let js = dir.join("vpnhub-wrapper.js");
    // JScript tek tırnaklı dize: ters eğik çizgi ve tek tırnak kaçırılır
    let escaped = exe_s.replace('\\', "\\\\").replace('\'', "\\'");
    let body = format!(
        "var sh = WScript.CreateObject(\"WScript.Shell\");\r\n\
WScript.Quit(sh.Run('\"{escaped}\" vpnc-wrapper', 0, true));
"
    );
    std::fs::write(&js, body).map_err(|e| format!("wrapper betiği yazılamadı: {e}"))?;
    Ok(js.to_string_lossy().to_string())
}

pub fn connect(shared: &Shared, p: ConnectParams) -> Result<(), String> {
    validate_connect(&p)?;
    if p.protocol == vpnhub_proto::ovpn::PROTOCOL {
        // Tek tünel: açık olanı kapat
        stop(shared, STOP_GRACE);
        return crate::ovpn::connect(shared, p);
    }
    let oc = paths::openconnect_exe()?;
    if !oc.is_file() {
        return Err("openconnect.exe bulunamadı. VPN Hub'ı yeniden kurun.".into());
    }
    acl::verify_openconnect_dir(&paths::install_dir()?, &paths::openconnect_dir()?)?;

    // Tek tünel: açık olanı kapat
    stop(shared, STOP_GRACE);

    let mut args = vec![
        format!("--protocol={}", p.protocol),
        "--cookie-on-stdin".into(),
        "--non-inter".into(),
        format!("--servercert={}", p.servercert),
        format!("--interface={INTERFACE_NAME}"),
        format!("--script={}", script_arg()?),
        p.url.clone(),
    ];
    // FortiGate DTLS heartbeat frames are rejected by openconnect 9.21 and data on the
    // DTLS channel is lost; keep Fortinet tunnels on TLS.
    // Juniper NC: the ESP/UDP data channel openconnect negotiates by default also stalls on
    // Windows ("connected" but no traffic); --no-dtls keeps the data on the TLS channel.
    if p.protocol == "fortinet" || p.protocol == "nc" {
        args.insert(args.len() - 1, "--no-dtls".into());
    }
    let mut cmd = Command::new(&oc);
    clean_env(&mut cmd, &p);
    // Konsol penceresi açılmasın; Ctrl-C ile kapatabilmek için yeni süreç grubu YOK
    // (CREATE_NEW_PROCESS_GROUP Ctrl-C'yi devre dışı bırakır).
    let mut child = cmd
        .args(&args)
        .current_dir(paths::openconnect_dir()?)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("openconnect başlatılamadı: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        // Cookie sadece stdin'e yazılır, hiçbir loga düşmez
        let _ = writeln!(stdin, "{}", p.cookie);
    }

    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    {
        let mut inner = shared.lock().unwrap();
        inner.state = State::Connecting;
        inner.profile_id = Some(p.profile_id.clone());
        inner.profile_name = Some(p.profile_name.clone());
        inner.connected_since = None;
        inner.last_error = None;
        inner.child = Some(child);
        inner.child_pid = Some(pid);
        inner.secrets = vec![p.cookie.clone()];
        inner.engine = "openconnect";
        inner.control = None;
        push_log(&mut inner, format!("== {} ({}) bağlanıyor: {}", p.profile_name, p.protocol, p.url));
        if !p.routes.is_empty() {
            push_log(&mut inner, format!("== split tunnel: {}", p.routes.join(", ")));
        }
        if !p.dns_domains.is_empty() {
            push_log(&mut inner, format!("== VPN DNS sadece şunlar için: {}", p.dns_domains.join(", ")));
        }
    }

    let streams: [Option<Box<dyn std::io::Read + Send>>; 2] =
        [stdout.map(|s| Box::new(s) as _), stderr.map(|s| Box::new(s) as _)];
    for stream in streams.into_iter().flatten() {
        let shared = shared.clone();
        thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let mut inner = shared.lock().unwrap();
                if inner.child_pid != Some(pid) {
                    break;
                }
                if inner.state == State::Connecting && looks_connected(&line) {
                    inner.state = State::Connected;
                    inner.connected_since = Some(now());
                } else if inner.connected_since.is_some() {
                    if inner.state == State::Connected && looks_reconnecting(&line) {
                        inner.state = State::Connecting;
                        push_log(&mut inner, "== bağlantı koptu, yeniden bağlanılıyor");
                    } else if inner.state == State::Connecting && looks_reconnected(&line) {
                        inner.state = State::Connected;
                        inner.last_error = None;
                    }
                }
                if looks_error(&line) {
                    let masked = mask(&line, &inner.secrets);
                    inner.last_error = Some(masked);
                }
                push_log(&mut inner, line);
            }
        });
    }

    let shared2 = shared.clone();
    thread::spawn(move || watch_exit(&shared2, pid));
    Ok(())
}

/// Süreç bitişini izler; beklenmedik bitişte Failed
pub(crate) fn watch_exit(shared: &Shared, pid: u32) {
    loop {
        thread::sleep(EXIT_POLL);
        let mut inner = shared.lock().unwrap();
        if inner.child_pid != Some(pid) {
            return;
        }
        let exited = match inner.child.as_mut().map(|c| c.try_wait()) {
            Some(Ok(Some(st))) => st,
            Some(Ok(None)) => continue,
            _ => return,
        };
        let was = inner.state;
        inner.child = None;
        inner.child_pid = None;
        inner.connected_since = None;
        inner.secrets.clear();
        inner.control = None;
        if was == State::Disconnecting {
            inner.state = State::Idle;
            push_log(&mut inner, "== bağlantı kapatıldı");
        } else {
            inner.state = State::Failed;
            if inner.last_error.is_none() {
                inner.last_error = Some(format!("{} beklenmedik şekilde sonlandı ({exited})", inner.engine));
            }
            let engine = inner.engine;
            push_log(&mut inner, format!("== {engine} sonlandı ({exited})"));
        }
        drop(inner);
        // openconnect script'in disconnect adımını çalıştıramadan ölmüş olabilir
        wrapper::cleanup_after_exit();
        return;
    }
}

/// openconnect'in konsoluna Ctrl-C gönderir (openconnect düzgün logout yapar).
/// Servisin konsolu yok: çocuğun konsoluna geçici olarak bağlanılır.
fn send_ctrl_c(pid: u32) -> bool {
    // SAFETY: konsol API'leri; kendi sürecimiz Ctrl-C'yi geçici olarak yok sayar.
    unsafe {
        FreeConsole();
        if AttachConsole(pid) == 0 {
            return false;
        }
        SetConsoleCtrlHandler(None, 1);
        let ok = GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) != 0;
        FreeConsole();
        // Olay asenkron teslim edilir; handler'ı hemen geri açarsak servis de kapanabilir
        thread::sleep(Duration::from_millis(500));
        SetConsoleCtrlHandler(None, 0);
        ok
    }
}

/// Önce Ctrl-C (nazik), süre dolarsa TerminateProcess ve servis tarafında temizlik.
pub fn stop(shared: &Shared, grace: Duration) {
    let (pid, control) = {
        let mut inner = shared.lock().unwrap();
        let Some(pid) = inner.child_pid else { return };
        inner.state = State::Disconnecting;
        push_log(&mut inner, "== bağlantı kapatılıyor");
        (pid, inner.control.clone())
    };
    // OpenVPN: stdin'den "stop" (çekirdek sunucuya haber verip çıkar); openconnect: Ctrl-C
    let polite = match control {
        Some(c) => c.lock().map(|mut w| writeln!(w, "stop").and_then(|()| w.flush()).is_ok()).unwrap_or(false),
        None => send_ctrl_c(pid),
    };
    let deadline = Instant::now() + if polite { grace } else { Duration::ZERO };
    loop {
        {
            let mut inner = shared.lock().unwrap();
            if inner.child_pid != Some(pid) {
                return; // izleyici thread temizledi
            }
            if Instant::now() >= deadline {
                if let Some(mut c) = inner.child.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                inner.child_pid = None;
                inner.state = State::Idle;
                inner.connected_since = None;
                inner.secrets.clear();
                inner.control = None;
                let engine = inner.engine;
                push_log(&mut inner, format!("== {engine} zorla sonlandırıldı"));
                drop(inner);
                wrapper::cleanup_after_exit();
                return;
            }
        }
        thread::sleep(STOP_POLL);
    }
}

pub fn disconnect(shared: &Shared) {
    stop(shared, STOP_GRACE);
    let mut inner = shared.lock().unwrap();
    if inner.state == State::Failed {
        inner.state = State::Idle;
    }
}
