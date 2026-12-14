//! OpenVPN bağlantıları: `vpnhub-ovpn.exe` (OpenVPN 3 çekirdeği + wintun) süreci.
//!
//! Süreçle stdin/stdout üzerinden satır satır konuşulur (sözleşme: ovpn/src/win_main.cpp).
//! Profil ve kimlik bilgileri sadece stdin'e (hex) yazılır. Sunucunun gönderdiği ayarlar
//! `configure <json>` ile gelir; servis bunları doğrulayıp openconnect'teki gibi
//! vpnc-script-win.js ile uygular (wrapper), sonra "ok" ya da "fail" cevabı verir.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use vpnhub_proto::ovpn::{vpnc_env, PushedSettings};
use vpnhub_proto::pipe::ConnectParams;
use vpnhub_proto::State;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::tunnel::{clean_env, looks_error, now, push_log, watch_exit, Shared};
use crate::{acl, paths, wrapper};

/// Uygulamanın tanıdığı dinamik challenge hatası (app: openvpn::CHALLENGE_MARKER)
const CHALLENGE_MARKER: &str = "OVPN_DYNAMIC_CHALLENGE ";

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

pub fn connect(shared: &Shared, p: ConnectParams) -> Result<(), String> {
    let o = p.openvpn.clone().ok_or("OpenVPN profili eksik")?;
    let exe = paths::ovpn_exe()?;
    if !exe.is_file() {
        return Err("vpnhub-ovpn.exe bulunamadı. VPN Hub'ı yeniden kurun.".into());
    }
    acl::verify_openconnect_dir(&paths::install_dir()?, &paths::openconnect_dir()?)?;

    let mut cmd = Command::new(&exe);
    clean_env(&mut cmd, &p);
    let mut child = cmd
        .current_dir(paths::openconnect_dir()?)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("vpnhub-ovpn başlatılamadı: {e}"))?;

    let mut stdin = child.stdin.take().ok_or("vpnhub-ovpn stdin'i açılamadı")?;
    let fields = [
        ("config", Some(&o.config)),
        ("username", o.username.as_ref()),
        ("password", o.password.as_ref()),
        ("response", o.response.as_ref()),
        ("dynamic_cookie", o.dynamic_cookie.as_ref()),
        ("key_password", o.key_password.as_ref()),
    ];
    let mut body = String::new();
    for (key, value) in fields {
        if let Some(v) = value.filter(|v| !v.is_empty()) {
            body.push_str(&format!("{key} {}\n", hex(v)));
        }
    }
    body.push_str("end\n");
    if let Err(e) = stdin.write_all(body.as_bytes()).and_then(|()| stdin.flush()) {
        let _ = child.kill();
        return Err(format!("vpnhub-ovpn'e bağlantı bilgisi yazılamadı: {e}"));
    }
    let control = Arc::new(Mutex::new(stdin));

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
        inner.engine = "OpenVPN";
        inner.control = Some(control.clone());
        inner.secrets = [&o.password, &o.response, &o.dynamic_cookie, &o.key_password]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        push_log(&mut inner, format!("== {} (OpenVPN) bağlanıyor", p.profile_name));
        if !p.routes.is_empty() {
            push_log(&mut inner, format!("== split tunnel: {}", p.routes.join(", ")));
        }
        if !p.dns_domains.is_empty() {
            push_log(&mut inner, format!("== VPN DNS sadece şunlar için: {}", p.dns_domains.join(", ")));
        }
    }

    if let Some(out) = stdout {
        let shared = shared.clone();
        let routes = p.routes.clone();
        let domains = p.dns_domains.clone();
        thread::spawn(move || read_stdout(&shared, pid, out, &control, &routes, &domains));
    }
    if let Some(err) = stderr {
        let shared = shared.clone();
        thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let mut inner = shared.lock().unwrap();
                if inner.child_pid != Some(pid) {
                    break;
                }
                push_log(&mut inner, line);
            }
        });
    }
    let shared2 = shared.clone();
    thread::spawn(move || watch_exit(&shared2, pid));
    Ok(())
}

fn read_stdout(
    shared: &Shared,
    pid: u32,
    out: impl std::io::Read,
    control: &Arc<Mutex<ChildStdin>>,
    routes: &[String],
    domains: &[String],
) {
    let mut configured = false;
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let (kind, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        if shared.lock().unwrap().child_pid != Some(pid) {
            break;
        }
        match kind {
            "log" => {
                let mut inner = shared.lock().unwrap();
                if looks_error(rest) {
                    inner.last_error = Some(crate::tunnel::mask(rest, &inner.secrets));
                }
                push_log(&mut inner, rest);
            }
            "event" => on_event(shared, rest),
            "configure" => {
                // Yeniden bağlanmada önce eski ayarlar geri alınır
                if configured {
                    wrapper::cleanup_after_exit();
                }
                let ok = apply_settings(shared, rest, routes, domains);
                configured |= ok;
                let answer = if ok { "ok" } else { "fail" };
                if let Ok(mut w) = control.lock() {
                    let _ = writeln!(w, "{answer}").and_then(|()| w.flush());
                }
            }
            "exit" => {
                let (code, msg) = rest.split_once(' ').unwrap_or((rest, ""));
                let mut inner = shared.lock().unwrap();
                if code != "0" && !msg.is_empty() && inner.last_error.is_none() {
                    inner.last_error = Some(crate::tunnel::mask(msg, &inner.secrets));
                }
                push_log(&mut inner, format!("== OpenVPN çıktı ({code}) {msg}"));
            }
            _ => push_log(&mut shared.lock().unwrap(), line.clone()),
        }
    }
}

fn on_event(shared: &Shared, rest: &str) {
    let (name, info) = rest.split_once(' ').unwrap_or((rest, ""));
    let mut inner = shared.lock().unwrap();
    match name {
        "CONNECTED" => {
            inner.state = State::Connected;
            if inner.connected_since.is_none() {
                inner.connected_since = Some(now());
            }
            inner.last_error = None;
            push_log(&mut inner, "== tünel kuruldu");
        }
        "RECONNECTING" => {
            if inner.state == State::Connected {
                inner.state = State::Connecting;
            }
            push_log(&mut inner, "== yeniden bağlanılıyor");
        }
        // Çerez maskelenmez: uygulama cevabı bununla gönderir (sadece last_error'da, loglarda yok)
        "DYNAMIC_CHALLENGE" => {
            inner.last_error = Some(format!("{CHALLENGE_MARKER}{info}"));
            push_log(&mut inner, "== sunucu ek doğrulama istiyor");
        }
        "AUTH_FAILED" => {
            let reason = if info.is_empty() { "sunucu kullanıcı adı ya da şifreyi kabul etmedi" } else { info };
            inner.last_error = Some(format!("Kimlik doğrulama başarısız: {reason}"));
            push_log(&mut inner, format!("{name}: {info}"));
        }
        _ => {
            let text = if info.is_empty() { name.to_string() } else { format!("{name}: {info}") };
            push_log(&mut inner, text);
        }
    }
}

/// Sunucu ayarlarını vpnc-script ortamına çevirip uygular. Dönüş: başarılı mı.
fn apply_settings(shared: &Shared, json: &str, routes: &[String], domains: &[String]) -> bool {
    let env: Result<BTreeMap<String, String>, String> = serde_json::from_str::<PushedSettings>(json)
        .map_err(|e| format!("sunucu ayarları okunamadı: {e}"))
        .and_then(|s| vpnc_env(&s));
    let mut env = match env {
        Ok(env) => env,
        Err(e) => {
            let mut inner = shared.lock().unwrap();
            inner.last_error = Some(e.clone());
            push_log(&mut inner, format!("hata: {e}"));
            return false;
        }
    };
    // Profilin split tunnel ayarları sunucununkilerin önüne geçer (wrapper uygular)
    if !routes.is_empty() {
        env.insert(wrapper::ENV_ROUTES.into(), routes.join(","));
    }
    if !domains.is_empty() {
        env.insert(wrapper::ENV_DNS_DOMAINS.into(), domains.join(","));
    }
    {
        let mut inner = shared.lock().unwrap();
        let ip = env.get("INTERNAL_IP4_ADDRESS").cloned().unwrap_or_default();
        let mode = if env.contains_key("CISCO_SPLIT_INC") || !routes.is_empty() { "rotalar" } else { "tüm trafik" };
        push_log(&mut inner, format!("tünel ayarları: ip={ip} {mode}"));
    }
    let code = wrapper::apply(&env);
    if code != 0 {
        let mut inner = shared.lock().unwrap();
        inner.last_error = Some(format!("Ağ ayarları uygulanamadı (vpnc-script {code})"));
        push_log(&mut inner, format!("hata: vpnc-script {code} ile bitti (state\\vpnc-connect.log)"));
        return false;
    }
    true
}
