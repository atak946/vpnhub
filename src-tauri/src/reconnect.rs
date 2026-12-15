//! Kopan tünel için otomatik yeniden bağlanma: ağ geri gelip sunucuya erişilene kadar bekler,
//! sonra baştan bağlanır. Kullanıcı bağlanır, koparır ya da iptal ederse durur.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::profiles::Profile;
use crate::watch::notify;
use crate::{auth, AppState, AuthState};

/// Sunucuya erişilebildiği halde bağlanılamazsa en fazla bu kadar denenir: yanlış şifreyle
/// tekrar tekrar denemek hesabı kilitleyebilir
const MAX_ATTEMPTS: u32 = 2;
const REACH_INTERVAL: Duration = Duration::from_secs(2);
const REACH_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_POLL: Duration = Duration::from_millis(250);
const HTTPS_PORT: u16 = 443;

/// Süren otomatik yeniden bağlanmayı durdurur
pub fn stop(app: &AppHandle) {
    app.state::<AppState>().reconnect_generation.fetch_add(1, Ordering::Relaxed);
}

pub fn start(app: &AppHandle, id: String, name: String) {
    let generation = app.state::<AppState>().reconnect_generation.fetch_add(1, Ordering::Relaxed) + 1;
    let app = app.clone();
    std::thread::spawn(move || run(&app, &id, &name, generation));
}

fn is_current(app: &AppHandle, generation: u64) -> bool {
    app.state::<AppState>().reconnect_generation.load(Ordering::Relaxed) == generation
}

fn run(app: &AppHandle, id: &str, name: &str, generation: u64) {
    let mut attempts = 0;
    loop {
        let Some(profile) = app.state::<AppState>().store.get(id) else { return };
        // Beklerken arayüz "bağlanıyor" gösterir ve iptal edilebilir
        emit(app, id, "authenticating", None);
        if !wait_until_reachable(app, &profile, generation) {
            // Yeni bir bağlantı başladıysa onun durumunu ezme
            if app.state::<AppState>().busy.lock().unwrap().is_none() {
                emit(app, id, "failed", Some(auth::CANCELLED.to_string()));
            }
            return;
        }
        let error = match crate::do_connect(app, id) {
            Ok(()) => return,
            Err(e) => e,
        };
        if error == auth::CANCELLED || !is_current(app, generation) {
            return;
        }
        // Ağ bağlanırken yine gittiyse deneme sayılmaz
        if reachable(&profile) {
            attempts += 1;
        }
        if attempts >= MAX_ATTEMPTS {
            return notify(app, &format!("{name} yeniden bağlanamadı"), &error);
        }
    }
}

fn emit(app: &AppHandle, id: &str, phase: &'static str, message: Option<String>) {
    let _ = app.emit("auth-state", AuthState { profile_id: id.to_string(), phase, message });
}

/// Dönüş: false ise kullanıcı araya girdi
fn wait_until_reachable(app: &AppHandle, profile: &Profile, generation: u64) -> bool {
    while is_current(app, generation) {
        if reachable(profile) {
            return is_current(app, generation);
        }
        let next = Instant::now() + REACH_INTERVAL;
        while Instant::now() < next && is_current(app, generation) {
            std::thread::sleep(STOP_POLL);
        }
    }
    false
}

fn reachable(profile: &Profile) -> bool {
    let Ok(addrs) = host_port(&profile.server).to_socket_addrs() else { return false };
    let addrs: Vec<SocketAddr> = addrs.collect();
    if profile.protocol == vpnhub_proto::ovpn::PROTOCOL {
        // OpenVPN genelde UDP: cevap beklenemez, sunucuya rota olması yeterli
        return addrs.iter().any(has_route);
    }
    addrs.iter().any(|a| TcpStream::connect_timeout(a, REACH_TIMEOUT).is_ok())
}

fn has_route(addr: &SocketAddr) -> bool {
    let local = if addr.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    UdpSocket::bind(local).and_then(|s| s.connect(addr)).is_ok()
}

/// "https://vpn.firma.com:10443/yol" -> "vpn.firma.com:10443"; port yoksa 443
fn host_port(server: &str) -> String {
    let s = server.trim();
    let s = s.split_once("://").map_or(s, |(_, rest)| rest);
    let authority = s.split(['/', '?', ' ']).next().unwrap_or(s);
    let has_port = authority.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok());
    if has_port { authority.to_string() } else { format!("{authority}:{HTTPS_PORT}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_port_accepts_every_server_form() {
        assert_eq!(host_port("vpn.example.com"), "vpn.example.com:443");
        assert_eq!(host_port("https://vpn.example.com/path"), "vpn.example.com:443");
        assert_eq!(host_port("https://vpn.example.com:10443/a:b"), "vpn.example.com:10443");
        assert_eq!(host_port(" 192.0.2.4:10443 "), "192.0.2.4:10443");
        assert_eq!(host_port("[2001:db8::1]"), "[2001:db8::1]:443");
    }
}
