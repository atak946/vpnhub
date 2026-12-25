mod auth;
mod health;
// Eski macOS root helper'ının temizliği; Windows'ta karşılığı yok
#[cfg_attr(not(target_os = "macos"), path = "legacy_stub.rs")]
mod legacy;
mod openvpn;
mod profiles;
mod reconnect;
mod settings;
mod ssh_commands;
mod ssh_manager;
mod ssh_store;
#[cfg(test)]
mod ssh_test_server;
mod ssh_tunnel;
mod stats;
mod totp;
mod totp_import;
mod tray_icon;
mod updater;
// macOS: ağ uzantısı kontrol aracı; Windows: VPN Hub hizmetinin named pipe istemcisi (aynı API)
#[cfg_attr(windows, path = "tunnel_client_win.rs")]
mod tunnel_client;
mod watch;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use profiles::{Profile, Store};
use settings::{AppSettings, SettingsStore};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tray_icon::TrayGlyph;
use tunnel_client::TunnelStatus;
use vpnhub_proto::{LogLine, State as VpnState, Status};

const TRAY_ID: &str = "main";
const MAIN_LABEL: &str = "main";
/// Menü çubuğu ikonuna sol tıkla açılan panel penceresi
const PANEL_LABEL: &str = "panel";
/// Panel 340px + iki yanda 8px gölge payı (CSS çiziyor)
const PANEL_WIDTH: f64 = 356.0;
const PANEL_GAP: f64 = 0.0;
/// Panel ikona tıklandığı için odak kaybedip kapandıysa aynı tık onu yeniden açmasın
const PANEL_REOPEN_GUARD: Duration = Duration::from_millis(300);
/// Tray konumu bilinmezken (kısayol) panelin ekranın sağ üstündeki yeri
const PANEL_FALLBACK_MARGIN: f64 = 12.0;
/// Panelin ekran kenarına en fazla yaklaşacağı mesafe (ikon kenardayken)
const PANEL_SCREEN_MARGIN: f64 = 4.0;
const MENU_BAR_HEIGHT: f64 = 30.0;
/// Tünel açıkken uzantı loglarının çekilme aralığı
const LOG_POLL: Duration = Duration::from_secs(2);

pub(crate) struct AppState {
    store: Store,
    settings_store: SettingsStore,
    ssh: ssh_commands::Ssh,
    /// Son sağlık kontrolü sonucu (bağlı değilken None)
    health: Mutex<Option<health::Health>>,
    /// Kısayolla açılınca panelin konumlanacağı son tray ikonu konumu
    last_tray_anchor: Mutex<Option<TrayAnchor>>,
    pending_prompt: Mutex<Option<mpsc::Sender<Option<String>>>>,
    busy: Mutex<Option<String>>,
    cancel: AtomicBool,
    last_status: Mutex<Option<Status>>,
    panel_hidden_at: Mutex<Option<Instant>>,
    /// Bu oturumda bir tünel başlatıldı ve kullanıcı kapatmadı: uzantı "idle + hata"
    /// bildirirse bu beklenmedik bir kopmadır (Failed). Kullanıcı kopardığında false olur.
    tunnel_expected: AtomicBool,
    /// Tünel bu bağlantıda en az bir kez kuruldu (ağ değişiminde Connecting'e dönse de korunur)
    tunnel_was_up: AtomicBool,
    /// Uzantıdan alınan son log sırası (Status.log_seq; değişince arayüz logları çeker)
    log_seq: AtomicU64,
    /// Otomatik yeniden bağlanma turu; kullanıcı araya girince artar ve eski tur durur
    reconnect_generation: AtomicU64,
}

#[derive(Clone, Serialize)]
struct AuthState {
    profile_id: String,
    phase: &'static str, // authenticating | connecting | done | failed
    message: Option<String>,
}

// ---------- Kimlik doğrulama UI köprüsü ----------

struct TauriUi {
    app: AppHandle,
}

impl auth::AuthUi for TauriUi {
    fn log(&self, line: &str) {
        let _ = self.app.emit("auth-log", line.to_string());
    }

    fn ask(&self, prompt: auth::Prompt) -> Option<String> {
        let (tx, rx) = mpsc::channel();
        *self.app.state::<AppState>().pending_prompt.lock().unwrap() = Some(tx);
        // Panel açıksa soru panelde cevaplanır; ana pencereyi öne getirme
        if !panel_visible(&self.app) {
            show_window(&self.app);
        }
        let _ = self.app.emit("auth-prompt", prompt);
        let answer = rx.recv_timeout(Duration::from_secs(300)).ok().flatten();
        *self.app.state::<AppState>().pending_prompt.lock().unwrap() = None;
        let _ = self.app.emit("auth-prompt-closed", ());
        answer
    }

    fn cancelled(&self) -> bool {
        self.app.state::<AppState>().cancel.load(Ordering::Relaxed)
    }
}

fn panel_visible(app: &AppHandle) -> bool {
    app.get_webview_window(PANEL_LABEL).and_then(|w| w.is_visible().ok()).unwrap_or(false)
}

fn hide_panel(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(PANEL_LABEL) {
        let _ = w.hide();
        *app.state::<AppState>().panel_hidden_at.lock().unwrap() = Some(Instant::now());
    }
}

fn build_panel(app: &AppHandle) -> tauri::Result<()> {
    WebviewWindowBuilder::new(app, PANEL_LABEL, WebviewUrl::App("index.html".into()))
        .title("VPN Hub")
        .inner_size(PANEL_WIDTH, 420.0)
        .decorations(false)
        .transparent(true)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .shadow(false)
        .visible(false)
        .build()?;
    Ok(())
}

/// İkonun altına ortalayıp paneli aç/kapat. rect yoksa (kısayol) son bilinen ikon konumu,
/// o da yoksa ekranın sağ üstü kullanılır.
fn toggle_panel(app: &AppHandle, rect: Option<tauri::Rect>) {
    let Some(w) = app.get_webview_window(PANEL_LABEL) else { return };
    if w.is_visible().unwrap_or(false) {
        hide_panel(app);
        return;
    }
    let recently_hidden = app
        .state::<AppState>()
        .panel_hidden_at
        .lock()
        .unwrap()
        .is_some_and(|t| t.elapsed() < PANEL_REOPEN_GUARD);
    if recently_hidden {
        return;
    }
    let state = app.state::<AppState>();
    if let Some(rect) = rect {
        *state.last_tray_anchor.lock().unwrap() = Some(TrayAnchor { rect, cursor: logical_cursor(app) });
    }
    let anchor = *state.last_tray_anchor.lock().unwrap();
    if let Some(pos) = panel_position(&w, anchor) {
        let _ = w.set_position(pos);
    }
    let _ = w.show();
    let _ = w.set_focus();
    let _ = app.emit_to(PANEL_LABEL, "panel-shown", ());
}

/// Tıklanan tray ikonunun yeri
#[derive(Clone, Copy)]
struct TrayAnchor {
    rect: tauri::Rect,
    /// Tıklama anındaki imleç, tüm ekranlarda ortak mantıksal birimde (sadece macOS)
    cursor: Option<(f64, f64)>,
}

/// macOS imleci ana ekranın ölçeğiyle çarpılmış verir; aynı ölçekle geri çevrilir
fn logical_cursor(app: &AppHandle) -> Option<(f64, f64)> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let scale = app.primary_monitor().ok().flatten()?.scale_factor();
    let p = app.cursor_position().ok()?;
    Some((p.x / scale, p.y / scale))
}

/// Bir ekranın sınırları, o ekranın kendi ölçeğiyle mantıksal birimde
struct Screen {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
}

impl Screen {
    fn of(m: &tauri::Monitor) -> Self {
        let scale = m.scale_factor();
        let (p, s) = (m.position(), m.size());
        Self {
            x: p.x as f64 / scale,
            y: p.y as f64 / scale,
            width: s.width as f64 / scale,
            height: s.height as f64 / scale,
            scale,
        }
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    /// Ekranın mantıksal koordinatını pencereye verilecek konuma çevirir. macOS pencereyi
    /// fiziksel konumla taşırken pencerenin o an bulunduğu ekranın ölçeğini kullanır; ölçeği
    /// farklı iki ekranda panel kayar. Bu yüzden macOS'a mantıksal konum verilir. Windows'ta
    /// fiziksel koordinatlar tüm ekranlarda ortaktır; hedef ekranın ölçeğiyle geri çevrilir.
    fn to_window(&self, x: f64, y: f64) -> tauri::Position {
        if cfg!(target_os = "macos") {
            tauri::Position::Logical(tauri::LogicalPosition::new(x, y))
        } else {
            tauri::Position::Physical(PhysicalPosition::new((x * self.scale).round() as i32, (y * self.scale).round() as i32))
        }
    }
}

/// Paneli ikonun altına (görev çubuğu alttaysa üstüne) ortalar ve ikonun bulunduğu ekranın
/// içinde tutar: ikon ekran kenarına yakınsa panel yan ekrana taşmaz.
fn panel_position(w: &tauri::WebviewWindow, anchor: Option<TrayAnchor>) -> Option<tauri::Position> {
    let screens: Vec<Screen> = w.available_monitors().ok()?.iter().map(Screen::of).collect();
    let Some(TrayAnchor { rect: r, cursor }) = anchor else {
        // Kısayol, ikon konumu bilinmiyor: ana ekranın sağ üstü
        let screen = w.primary_monitor().ok().flatten().map(|m| Screen::of(&m))?;
        let x = screen.x + screen.width - PANEL_WIDTH - PANEL_FALLBACK_MARGIN;
        return Some(screen.to_window(x, screen.y + MENU_BAR_HEIGHT));
    };
    if let Some((cx, cy)) = cursor {
        if let Some(screen) = screens.iter().find(|s| s.contains(cx, cy)) {
            let (center, height) = menu_bar_icon(&r, cx, &screens);
            return Some(screen.to_window(panel_x(screen, center), screen.y + height + PANEL_GAP));
        }
    }
    // İkon dikdörtgeni, ikonun bulunduğu ekranın ölçeğiyle fiziksel birimde gelir. Hangi ekran
    // olduğunu bulmak için her ekranı kendi ölçeğiyle dener.
    let pos = r.position.to_physical::<f64>(1.0);
    let size = r.size.to_physical::<f64>(1.0);
    let screen = screens
        .into_iter()
        .find(|s| s.contains(pos.x / s.scale, pos.y / s.scale))
        .or_else(|| w.primary_monitor().ok().flatten().map(|m| Screen::of(&m)))?;
    let (ix, iy) = (pos.x / screen.scale, pos.y / screen.scale);
    let (iw, ih) = (size.width / screen.scale, size.height / screen.scale);

    let x = panel_x(&screen, ix + iw / 2.0);
    // İkon ekranın alt yarısındaysa (Windows görev çubuğu) panel ikonun üstünde açılır
    let below = iy < screen.y + screen.height / 2.0;
    let y = if below {
        iy + ih + PANEL_GAP
    } else {
        let height = w.outer_size().map(|s| s.height as f64).unwrap_or(0.0) / w.scale_factor().unwrap_or(1.0);
        (iy - height - PANEL_GAP).max(screen.y)
    };
    Some(screen.to_window(x, y))
}

/// Paneli verilen noktaya ortalar, ekranın yan kenarlarından taşırmaz
fn panel_x(screen: &Screen, center: f64) -> f64 {
    let max_x = screen.x + screen.width - PANEL_WIDTH - PANEL_SCREEN_MARGIN;
    (center - PANEL_WIDTH / 2.0).min(max_x).max(screen.x + PANEL_SCREEN_MARGIN)
}

/// macOS menü çubuğu ikonunun yatay ortası ve yüksekliği. Dikdörtgenin hangi ekran ölçeğiyle
/// çarpıldığı bilinmez (Retina + normal monitörde aynı sayı iki ekrana da uyabilir); imleç
/// ikonun üstünde olduğundan doğru ölçek, imleci içine alan ölçektir. macOS ikonun öteki
/// ekrandaki kopyasının yerini bildirdiyse hiçbiri uymaz ve imlecin yeri kullanılır.
fn menu_bar_icon(rect: &tauri::Rect, cursor_x: f64, screens: &[Screen]) -> (f64, f64) {
    let pos = rect.position.to_physical::<f64>(1.0);
    let size = rect.size.to_physical::<f64>(1.0);
    screens
        .iter()
        .map(|s| (pos.x / s.scale, size.width / s.scale, size.height / s.scale))
        .find(|(x, width, _)| (*x..=x + width).contains(&cursor_x))
        .map_or((cursor_x, MENU_BAR_HEIGHT), |(x, width, height)| (x + width / 2.0, height))
}

/// macOS: ana pencere açıkken Dock'ta görün, kapalıyken sadece menü çubuğunda kal
#[cfg(target_os = "macos")]
fn set_dock_visible(app: &AppHandle, visible: bool) {
    let policy = if visible { tauri::ActivationPolicy::Regular } else { tauri::ActivationPolicy::Accessory };
    let _ = app.set_activation_policy(policy);
}

#[cfg(not(target_os = "macos"))]
fn set_dock_visible(_app: &AppHandle, _visible: bool) {}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN_LABEL) {
        set_dock_visible(app, true);
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

// ---------- Bağlan / kopar ----------

/// Tünel kapanana kadar en fazla bu kadar beklenir
const SWITCH_CLOSE_TIMEOUT: Duration = Duration::from_secs(10);
const SWITCH_POLL: Duration = Duration::from_millis(300);

fn tunnel_open(t: &TunnelStatus) -> bool {
    matches!(t.state.as_str(), "connected" | "connecting" | "reasserting" | "disconnecting")
}

fn close_active_tunnel(app: &AppHandle) -> Result<(), String> {
    if !tunnel_client::status().is_ok_and(|t| tunnel_open(&t)) {
        return Ok(());
    }
    do_disconnect(app)?;
    let deadline = Instant::now() + SWITCH_CLOSE_TIMEOUT;
    while Instant::now() < deadline {
        if !tunnel_client::status().is_ok_and(|t| tunnel_open(&t)) {
            return Ok(());
        }
        std::thread::sleep(SWITCH_POLL);
    }
    Err("Mevcut bağlantı kapatılamadı; yeni bağlantı başlatılmadı".into())
}

pub(crate) fn do_connect(app: &AppHandle, id: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    {
        let mut busy = state.busy.lock().unwrap();
        if let Some(other) = busy.as_ref() {
            return Err(format!("Şu an başka bir bağlantı işlemi sürüyor ({other})"));
        }
        *busy = Some(id.to_string());
    }
    state.cancel.store(false, Ordering::Relaxed);
    // Geçiş: açık tünel varken kimlik doğrulama yapılmaz. Tünelin DNS'i sunucu adını iç
    // IP'ye çözebilir ve yeni bağlantı oraya gidip asılı kalır. Önce kapat, sonra bağlan.
    let result = close_active_tunnel(app).and_then(|()| connect_inner(app, id));
    *state.busy.lock().unwrap() = None;

    let (phase, message) = match &result {
        Ok(()) => ("done", None),
        Err(e) => ("failed", Some(e.clone())),
    };
    let _ = app.emit("auth-state", AuthState { profile_id: id.to_string(), phase, message });
    refresh_status(app);
    result
}

/// Profilde kayıtlı görünen sırrı okur. Depoda yoksa kayıtlı işaretini kaldırır ki arayüz
/// "kayıtlı" göstermesin; her durumda sebebi bağlantı loguna yazar.
fn load_secret(
    ui: &TauriUi,
    what: &str,
    lookup: Result<Option<String>, String>,
    clear_flag: impl FnOnce() -> Result<(), String>,
) -> Option<String> {
    use auth::AuthUi;
    match lookup {
        Ok(Some(v)) => Some(v),
        Ok(None) => {
            ui.log(&format!("{what} {} bulunamadı; profilden yeniden kaydedin", platform_secret_store()));
            if let Err(e) = clear_flag() {
                ui.log(&format!("Profil güncellenemedi: {e}"));
            }
            let _ = ui.app.emit("profiles-changed", ());
            None
        }
        Err(e) => {
            ui.log(&format!("{what} {} okunamadı: {e}", platform_secret_store()));
            None
        }
    }
}

fn platform_secret_store() -> &'static str {
    if cfg!(windows) { "Windows Kimlik Bilgisi Yöneticisi'nde" } else { "Keychain'de" }
}

fn connect_inner(app: &AppHandle, id: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    let profile = state.store.get(id).ok_or("Profil bulunamadı")?;
    if tunnel_client::ext_status()? != "enabled" {
        return Err("Ağ uzantısı etkin değil. Ana pencereden etkinleştirin.".into());
    }

    let emit = |phase: &'static str| {
        let _ = app.emit("auth-state", AuthState { profile_id: id.to_string(), phase, message: None });
    };
    emit("authenticating");

    let ui = TauriUi { app: app.clone() };
    // do_connect açık tüneli kapattı: eski uzantıyı değiştirmek için güvenli an
    match tunnel_client::refresh_outdated() {
        Ok(true) => auth::AuthUi::log(&ui, "Ağ uzantısı yeni sürüme güncellendi"),
        Ok(false) => {}
        // Eski uzantı çalışmaya devam eder; bağlantıyı engelleme
        Err(e) => auth::AuthUi::log(&ui, &format!("Ağ uzantısı güncellenemedi: {e}")),
    }
    // Keychain sadece kayıtlı bilgi varsa okunur (her erişim izin penceresi açabilir)
    let password = if profile.has_password {
        load_secret(&ui, "Şifre", profiles::get_password(id), || state.store.set_has_password(id, false))
    } else {
        None
    };
    let totp_secret = if profile.has_totp {
        load_secret(&ui, "TOTP anahtarı", profiles::get_totp(id), || state.store.set_has_totp(id, false))
    } else {
        None
    };
    if profile.protocol == vpnhub_proto::ovpn::PROTOCOL {
        let config = state.store.load_ovpn(id)?;
        emit("connecting");
        state.tunnel_was_up.store(false, Ordering::Relaxed);
        // Yeni tünelin log sırası sıfırdan başlar
        state.log_seq.store(0, Ordering::Relaxed);
        state.tunnel_expected.store(true, Ordering::Relaxed);
        return openvpn::connect(&config, &profile, openvpn::Secrets { password, totp_secret }, &ui);
    }
    let creds = auth::Credentials { password, totp_secret };
    let res = auth::authenticate(&profile, creds, &ui)?;

    if res.fingerprint.is_some() && res.fingerprint != profile.servercert {
        state.store.set_servercert(id, res.fingerprint.clone())?;
    }

    if !res.choices.is_empty() {
        state.store.set_choices(id, &res.choices)?;
    }

    emit("connecting");
    let url = if res.connect_url.is_empty() { auth::server_url(&profile.server) } else { res.connect_url.clone() };
    // Uzantı sunucuyu sadece bu parmak iziyle kabul eder (CA deposuna güvenmez)
    let servercert = res.fingerprint.clone().or_else(|| profile.servercert.clone()).ok_or("Sunucu sertifika parmak izi yok")?;
    state.tunnel_was_up.store(false, Ordering::Relaxed);
    // Yeni tünelin log sırası sıfırdan başlar
    state.log_seq.store(0, Ordering::Relaxed);
    state.tunnel_expected.store(true, Ordering::Relaxed);
    tunnel_client::connect(&tunnel_client::ConnectRequest {
        url: &url,
        cookie: &res.cookie,
        protocol: &profile.protocol,
        servercert: &servercert,
        routes: profile.routes.join(","),
        dns_domains: profile.dns_domains.join(","),
        profile_id: &profile.id,
        profile_name: &profile.name,
        openvpn: None,
    })
    .map(|_| ())
}

fn do_disconnect(app: &AppHandle) -> Result<(), String> {
    // Kullanıcı kapattı: sonraki "idle + hata" bir kopma sayılmaz
    app.state::<AppState>().tunnel_expected.store(false, Ordering::Relaxed);
    let r = tunnel_client::stop().map(|_| ());
    refresh_status(app);
    r
}

// ---------- Durum ve tray ----------

/// Uzantının durumunu arayüzün kullandığı Status'a çevirir
fn to_status(app: &AppHandle, t: &TunnelStatus) -> Status {
    let st = app.state::<AppState>();
    let state = match t.state.as_str() {
        "connected" => VpnState::Connected,
        "connecting" | "reasserting" => VpnState::Connecting,
        "disconnecting" => VpnState::Disconnecting,
        // idle | invalid: bu oturumda kurulan tünel hatayla kapandıysa kopma
        _ if t.last_error.is_some() && st.tunnel_expected.load(Ordering::Relaxed) => VpnState::Failed,
        _ => VpnState::Idle,
    };
    Status {
        state,
        profile_id: t.profile_id.clone(),
        profile_name: t.profile_name.clone(),
        connected_since: t.connected_since,
        last_error: t.last_error.as_deref().map(openvpn::display_error),
        log_seq: st.log_seq.load(Ordering::Relaxed),
    }
}

fn refresh_status(app: &AppHandle) {
    let status = tunnel_client::status().ok().map(|t| to_status(app, &t));
    apply_status(app, status);
}

/// Yeni durumu kaydeder; değiştiyse tray'i, bildirimleri ve arayüzü günceller
fn apply_status(app: &AppHandle, status: Option<Status>) {
    let state = app.state::<AppState>();
    let (changed, tray_changed, prev) = {
        let mut last = state.last_status.lock().unwrap();
        let key = |s: &Option<Status>| s.as_ref().map(|s| (s.state, s.profile_id.clone(), s.log_seq, s.last_error.clone()));
        let tray_key = |s: &Option<Status>| s.as_ref().map(|s| (s.state, s.profile_id.clone()));
        let changed = key(&last) != key(&status);
        let tray_changed = tray_key(&last) != tray_key(&status);
        let prev = std::mem::replace(&mut *last, status.clone());
        (changed, tray_changed, prev)
    }; // kilit burada bırakılıyor; rebuild_tray aynı kilidi tekrar alır
    if tray_changed {
        rebuild_tray(app);
        watch::on_status_change(app, prev.as_ref(), status.as_ref());
    }
    if changed {
        let _ = app.emit("vpn-status", status);
    }
}

fn rebuild_tray(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let state = app.state::<AppState>();
    let status = state.last_status.lock().unwrap().clone();
    let profiles = state.store.load();
    if let Ok(menu) = build_menu(app, &profiles, status.as_ref()) {
        let _ = tray.set_menu(Some(menu));
    }
    let title = match &status {
        Some(s) if s.state == VpnState::Connected => s.profile_name.clone(),
        Some(s) if s.state == VpnState::Connecting => Some("…".into()),
        _ => None,
    };
    let _ = tray.set_title(title);
    let glyph = match status.as_ref().map(|s| s.state) {
        Some(VpnState::Connected) => TrayGlyph::On,
        Some(VpnState::Connecting | VpnState::Disconnecting) => TrayGlyph::Busy,
        _ => TrayGlyph::Off,
    };
    let _ = tray_icon::apply(&tray, glyph);
}

fn build_menu(app: &AppHandle, profiles: &[Profile], status: Option<&Status>) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::new(app)?;
    let header = match status {
        None => "Ağ uzantısı hazır değil".to_string(),
        Some(s) => match s.state {
            VpnState::Connected => format!("Bağlı: {}", s.profile_name.clone().unwrap_or_default()),
            VpnState::Connecting => format!("Bağlanıyor: {}", s.profile_name.clone().unwrap_or_default()),
            VpnState::Disconnecting => "Bağlantı kapatılıyor…".into(),
            VpnState::Failed => "Son bağlantı başarısız".into(),
            VpnState::Idle => "Bağlı değil".into(),
        },
    };
    menu.append(&MenuItem::with_id(app, "header", header, false, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;

    let active = status
        .filter(|s| matches!(s.state, VpnState::Connected | VpnState::Connecting))
        .and_then(|s| s.profile_id.clone());
    for p in profiles {
        let item = if active.as_deref() == Some(p.id.as_str()) {
            MenuItem::with_id(app, "disconnect", format!("● {} — Kopar", p.name), true, None::<&str>)?
        } else {
            MenuItem::with_id(app, format!("connect:{}", p.id), format!("{} — Bağlan", p.name), status.is_some(), None::<&str>)?
        };
        menu.append(&item)?;
    }
    if profiles.is_empty() {
        menu.append(&MenuItem::with_id(app, "noprofile", "Henüz profil yok", false, None::<&str>)?)?;
    }
    let tunnels = app.state::<AppState>().ssh.menu_items();
    if !tunnels.is_empty() {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        menu.append(&MenuItem::with_id(app, "ssh-header", "SSH Tünelleri", false, None::<&str>)?)?;
        for (id, text) in tunnels {
            menu.append(&MenuItem::with_id(app, id, text, true, None::<&str>)?)?;
        }
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "show", "VPN Hub'ı Aç", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "Çıkış (bağlantıyı kapatır)", true, None::<&str>)?)?;
    Ok(menu)
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "show" => show_window(app),
        "quit" => quit(app),
        "disconnect" => {
            reconnect::stop(app);
            let app = app.clone();
            std::thread::spawn(move || {
                if let Err(e) = do_disconnect(&app) {
                    let _ = app.emit("toast", e);
                }
            });
        }
        other if app.state::<AppState>().ssh.on_menu(other) => {}
        other => {
            if let Some(pid) = other.strip_prefix("connect:") {
                reconnect::stop(app);
                let app = app.clone();
                let pid = pid.to_string();
                std::thread::spawn(move || {
                    if let Err(e) = do_connect(&app, &pid) {
                        show_window(&app);
                        let _ = app.emit("toast", e);
                    }
                });
            }
        }
    }
}

// ---------- Tauri komutları ----------

#[tauri::command]
fn list_profiles(state: State<'_, AppState>) -> Vec<Profile> {
    state.store.load()
}

#[tauri::command]
fn save_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    mut profile: Profile,
    password: Option<String>,
    ovpn_config: Option<String>,
) -> Result<Profile, String> {
    // OpenVPN: yeni seçilen .ovpn temizlenip kaydedilir; özet ve sunucu adı dosyadan gelir
    let ovpn_text = match ovpn_config.filter(|_| profile.protocol == vpnhub_proto::ovpn::PROTOCOL) {
        Some(text) => {
            let clean = vpnhub_proto::ovpn::sanitize(&text)?;
            profile.server = clean.summary.remote.clone();
            profile.ovpn = Some(clean.summary);
            Some(clean.text)
        }
        None => None,
    };
    if profile.protocol != vpnhub_proto::ovpn::PROTOCOL {
        profile.ovpn = None;
    }
    let mut saved = state.store.upsert(profile)?;
    if let Some(text) = ovpn_text {
        state.store.save_ovpn(&saved.id, &text)?;
    }
    if let Some(pw) = password.filter(|p| !p.is_empty()) {
        profiles::set_password(&saved.id, &pw)?;
        state.store.set_has_password(&saved.id, true)?;
        saved.has_password = true;
    }
    rebuild_tray(&app);
    Ok(saved)
}

#[derive(Serialize)]
struct OvpnInspection {
    summary: vpnhub_proto::ovpn::Summary,
    /// Profilden çıkarılacak satırlar (yerel betikler, log dosyaları ...)
    removed: Vec<String>,
}

/// Seçilen .ovpn dosyasını kaydetmeden kontrol eder (profil düzenleyicide önizleme)
#[tauri::command]
fn inspect_ovpn(text: String) -> Result<OvpnInspection, String> {
    let clean = vpnhub_proto::ovpn::sanitize(&text)?;
    Ok(OvpnInspection { summary: clean.summary, removed: clean.removed })
}

#[tauri::command]
fn delete_profile(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.store.delete(&id)?;
    rebuild_tray(&app);
    Ok(())
}

#[tauri::command]
fn forget_password(state: State<'_, AppState>, id: String) -> Result<(), String> {
    profiles::delete_password(&id)?;
    state.store.set_has_password(&id, false)
}

#[tauri::command]
fn reset_servercert(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.store.set_servercert(&id, None)
}

#[tauri::command]
fn reset_choices(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.store.reset_choices(&id)
}

#[tauri::command]
async fn connect(app: AppHandle, id: String) -> Result<(), String> {
    reconnect::stop(&app);
    tauri::async_runtime::spawn_blocking(move || do_connect(&app, &id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn disconnect(app: AppHandle) -> Result<(), String> {
    reconnect::stop(&app);
    tauri::async_runtime::spawn_blocking(move || do_disconnect(&app))
        .await
        .map_err(|e| e.to_string())?
}

/// Kimlik doğrulama sürerken bağlanmayı iptal eder (tünel kurulduysa disconnect kullanılır).
#[tauri::command]
fn cancel_connect(app: AppHandle, state: State<'_, AppState>) {
    reconnect::stop(&app);
    state.cancel.store(true, Ordering::Relaxed);
    if let Some(tx) = state.pending_prompt.lock().unwrap().take() {
        let _ = tx.send(None);
    }
}

#[tauri::command]
fn auth_respond(state: State<'_, AppState>, value: Option<String>) -> Result<(), String> {
    match state.pending_prompt.lock().unwrap().take() {
        Some(tx) => tx.send(value).map_err(|_| "Prompt artık geçerli değil".to_string()),
        None => Err("Bekleyen bir soru yok".into()),
    }
}

#[tauri::command]
fn tunnel_stats() -> Option<stats::TunnelStats> {
    stats::tunnel_stats()
}

/// Panelden ana pencereyi aç; isteğe bağlı olarak bir profili düzenle ya da logu göster
#[tauri::command]
fn show_main(app: AppHandle, action: Option<String>) {
    hide_panel(&app);
    show_window(&app);
    if let Some(a) = action {
        let _ = app.emit_to(MAIN_LABEL, "main-action", a);
    }
}

/// Çıkışta tüneli kapatır (uzantı uygulamadan bağımsız yaşadığı için açık kalmasın)
fn quit(app: &AppHandle) {
    app.state::<AppState>().tunnel_expected.store(false, Ordering::Relaxed);
    app.state::<AppState>().ssh.close_all();
    let _ = tunnel_client::stop();
    app.exit(0);
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    quit(&app);
}

// ---------- Ayarlar, TOTP, sağlık ----------

#[derive(Serialize)]
struct SettingsView {
    #[serde(flatten)]
    settings: AppSettings,
    launch_at_login: bool,
}

#[tauri::command]
fn get_settings(app: AppHandle, state: State<'_, AppState>) -> SettingsView {
    SettingsView {
        settings: state.settings_store.load(),
        launch_at_login: app.autolaunch().is_enabled().unwrap_or(false),
    }
}

#[tauri::command]
fn set_settings(app: AppHandle, state: State<'_, AppState>, settings: AppSettings, launch_at_login: bool) -> Result<(), String> {
    let old = state.settings_store.load();
    let shortcut = settings.shortcut.trim().to_string();
    if shortcut != old.shortcut {
        let gs = app.global_shortcut();
        if !old.shortcut.is_empty() {
            let _ = gs.unregister(old.shortcut.as_str());
        }
        if !shortcut.is_empty() {
            if let Err(e) = gs.register(shortcut.as_str()) {
                // Eskisini geri yükle ki kullanıcı kısayolsuz kalmasın
                if !old.shortcut.is_empty() {
                    let _ = gs.register(old.shortcut.as_str());
                }
                return Err(format!("Kısayol kaydedilemedi ({shortcut}): {e}"));
            }
        }
    }
    state.settings_store.save(&AppSettings { shortcut, ..settings })?;

    let autolaunch = app.autolaunch();
    if autolaunch.is_enabled().unwrap_or(false) != launch_at_login {
        let r = if launch_at_login { autolaunch.enable() } else { autolaunch.disable() };
        r.map_err(|e| format!("Oturum açılışı ayarı değiştirilemedi: {e}"))?;
    }
    Ok(())
}

/// QR görselinden okunan metni çözer (profil düzenleyici)
#[tauri::command]
fn read_totp_qr(text: String) -> Result<Vec<totp_import::Account>, String> {
    totp::accounts_in(&text)
}

#[tauri::command]
fn set_totp(state: State<'_, AppState>, id: String, secret: String) -> Result<(), String> {
    let normalized = totp::normalize_secret(&secret)?;
    profiles::set_totp(&id, &normalized)?;
    state.store.set_has_totp(&id, true)
}

#[tauri::command]
fn forget_totp(state: State<'_, AppState>, id: String) -> Result<(), String> {
    profiles::delete_totp(&id)?;
    state.store.set_has_totp(&id, false)
}

#[tauri::command]
fn get_health(state: State<'_, AppState>) -> Option<health::Health> {
    state.health.lock().unwrap().clone()
}

#[tauri::command]
fn get_status(state: State<'_, AppState>) -> Option<Status> {
    state.last_status.lock().unwrap().clone()
}

#[tauri::command]
async fn get_logs(since: u64) -> Result<Vec<LogLine>, String> {
    tauri::async_runtime::spawn_blocking(move || tunnel_client::logs(since))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
struct Environment {
    /// enabled | waiting_approval | not_installed | unknown
    extension: String,
    /// Bulunan kontrol aracı yolu (yoksa uygulama /Applications'ta değil)
    tunnelctl: Option<String>,
    /// Önceki sürümlerin root helper'ı hâlâ kurulu mu
    legacy_helper_installed: bool,
    /// Kimlik doğrulama (kullanıcı yetkisinde) için Homebrew openconnect
    openconnect: Option<String>,
}

fn environment_now() -> Environment {
    let tunnelctl = tunnel_client::ctl_path().map(|p| p.display().to_string());
    let extension = if tunnelctl.is_some() {
        tunnel_client::ext_status().unwrap_or_else(|_| "unknown".into())
    } else {
        "unknown".into()
    };
    Environment {
        extension,
        tunnelctl,
        legacy_helper_installed: legacy::installed(),
        openconnect: auth::find_openconnect(),
    }
}

#[tauri::command]
async fn environment() -> Result<Environment, String> {
    tauri::async_runtime::spawn_blocking(environment_now).await.map_err(|e| e.to_string())
}

/// Uzantıyı etkinleştirir; ilk seferde kullanıcı Sistem Ayarları'ndan onaylar.
/// Dönüş: uzantı durumu (enabled | waiting_approval)
#[tauri::command]
async fn activate_extension(app: AppHandle) -> Result<String, String> {
    let (ext, err) = tauri::async_runtime::spawn_blocking(tunnel_client::activate).await.map_err(|e| e.to_string())??;
    refresh_status(&app);
    match err {
        Some(e) => Err(e),
        None => Ok(ext),
    }
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Result<Option<updater::UpdateInfo>, String> {
    updater::check(&app).await
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    // Açık tünel güncelleme sırasında uzantı değişince düşer; önce düzgünce kapat
    let closer = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || close_active_tunnel(&closer)).await;
    updater::install(&app).await
}

#[tauri::command]
async fn remove_legacy_helper() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(legacy::remove).await.map_err(|e| e.to_string())?
}

/// Tünel açıkken uzantı loglarını izler; yeni satır gelince log_seq artar ve arayüz
/// (vpn-status olayıyla) logları çeker.
fn spawn_log_poll(app: AppHandle) {
    let mut prev_state = VpnState::Idle;
    std::thread::spawn(move || loop {
        std::thread::sleep(LOG_POLL);
        let state = app.state::<AppState>();
        let current = state.last_status.lock().unwrap().as_ref().map_or(VpnState::Idle, |s| s.state);
        // Uzantı her yeni tünelde log sırasını sıfırdan başlatır
        if current == VpnState::Connecting && prev_state != VpnState::Connecting {
            state.log_seq.store(0, Ordering::Relaxed);
        }
        prev_state = current;
        if current == VpnState::Idle {
            continue;
        }
        let since = state.log_seq.load(Ordering::Relaxed);
        let newest = tunnel_client::logs(since).ok().and_then(|l| l.iter().map(|x| x.seq).max());
        if let Some(seq) = newest.filter(|&n| n > since) {
            state.log_seq.store(seq, Ordering::Relaxed);
            let updated = state.last_status.lock().unwrap().clone().map(|s| Status { log_seq: seq, ..s });
            apply_status(&app, updated);
        }
    });
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        toggle_panel(app, None);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let dir = app.path().app_config_dir().expect("config dizini yok");
            app.manage(AppState {
                store: Store::new(dir.clone()),
                settings_store: SettingsStore::new(dir.clone()),
                ssh: ssh_commands::Ssh::new(app.handle(), dir),
                health: Mutex::new(None),
                last_tray_anchor: Mutex::new(None),
                pending_prompt: Mutex::new(None),
                busy: Mutex::new(None),
                cancel: AtomicBool::new(false),
                last_status: Mutex::new(None),
                panel_hidden_at: Mutex::new(None),
                tunnel_expected: AtomicBool::new(false),
                tunnel_was_up: AtomicBool::new(false),
                log_seq: AtomicU64::new(0),
                reconnect_generation: AtomicU64::new(0),
            });

            let handle = app.handle().clone();
            let profiles = app.state::<AppState>().store.load();
            let menu = build_menu(&handle, &profiles, None)?;
            let mut tray = TrayIconBuilder::with_id(TRAY_ID)
                .menu(&menu)
                // Sol tık paneli açar, sağ tık menüyü
                .show_menu_on_left_click(false)
                .tooltip("VPN Hub")
                .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        rect,
                        ..
                    } = event
                    {
                        toggle_panel(tray.app_handle(), Some(rect));
                    }
                });
            tray = tray_icon::with_initial(tray, TrayGlyph::Off);
            tray.build(app)?;
            build_panel(&handle)?;

            let shortcut = app.state::<AppState>().settings_store.load().shortcut;
            if !shortcut.is_empty() {
                if let Err(e) = app.global_shortcut().register(shortcut.as_str()) {
                    eprintln!("kısayol kaydedilemedi ({shortcut}): {e}");
                }
            }
            watch::spawn_health_loop(handle.clone());
            updater::spawn_background_check(handle.clone());
            updater::refresh_bundled_extension();

            // Tünel durumu: uzantıdan canlı akış (watch); kopunca yeniden başlar
            let watcher = app.handle().clone();
            std::thread::spawn(move || {
                tunnel_client::watch_forever(|t| apply_status(&watcher, t.map(|t| to_status(&watcher, &t))));
            });
            spawn_log_poll(app.handle().clone());
            app.state::<AppState>().ssh.start_auto();
            Ok(())
        })
        .on_window_event(|window, event| {
            // Pencereyi kapatmak uygulamayı kapatmaz, menü çubuğunda yaşamaya devam eder
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    let _ = window.hide();
                    api.prevent_close();
                    if window.label() == MAIN_LABEL {
                        set_dock_visible(window.app_handle(), false);
                    }
                }
                // Panel, dışına tıklanınca kapanır
                WindowEvent::Focused(false) if window.label() == PANEL_LABEL => hide_panel(window.app_handle()),
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_profiles,
            save_profile,
            inspect_ovpn,
            delete_profile,
            forget_password,
            reset_servercert,
            reset_choices,
            cancel_connect,
            connect,
            disconnect,
            auth_respond,
            get_status,
            get_logs,
            environment,
            activate_extension,
            remove_legacy_helper,
            check_update,
            install_update,
            tunnel_stats,
            show_main,
            quit_app,
            get_settings,
            set_settings,
            set_totp,
            read_totp_qr,
            forget_totp,
            get_health,
            ssh_commands::list_ssh_tunnels,
            ssh_commands::ssh_tunnel_states,
            ssh_commands::save_ssh_tunnel,
            ssh_commands::delete_ssh_tunnel,
            ssh_commands::connect_ssh_tunnel,
            ssh_commands::disconnect_ssh_tunnel,
            ssh_commands::forget_ssh_password,
            ssh_commands::reset_ssh_host_key,
            ssh_commands::answer_ssh_prompt,
            ssh_commands::pending_ssh_prompts,
        ])
        .build(tauri::generate_context!())
        .expect("VPN Hub başlatılamadı")
        .run(|app, event| {
            // Finder/Dock/Spotlight'tan tekrar açılınca (uygulama zaten çalışırken) pencereyi göster
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                show_window(app);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, width: f64, height: f64) -> tauri::Rect {
        tauri::Rect {
            position: tauri::PhysicalPosition::new(x, 0.0).into(),
            size: tauri::PhysicalSize::new(width, height).into(),
        }
    }

    fn screens() -> Vec<Screen> {
        vec![
            Screen { x: 0.0, y: 0.0, width: 1728.0, height: 1117.0, scale: 2.0 },
            Screen { x: 1728.0, y: 0.0, width: 1920.0, height: 1080.0, scale: 1.0 },
        ]
    }

    #[test]
    fn icon_on_external_monitor_is_not_read_with_retina_scale() {
        // 3000 / 2 = 1500 would also fall inside the laptop screen
        assert_eq!(menu_bar_icon(&rect(3000.0, 30.0, 24.0), 3010.0, &screens()), (3015.0, 24.0));
    }

    #[test]
    fn icon_on_retina_screen_uses_its_scale() {
        assert_eq!(menu_bar_icon(&rect(3000.0, 60.0, 74.0), 1510.0, &screens()), (1515.0, 37.0));
    }

    #[test]
    fn icon_reported_on_another_screen_falls_back_to_cursor() {
        assert_eq!(menu_bar_icon(&rect(3000.0, 60.0, 74.0), 2500.0, &screens()), (2500.0, MENU_BAR_HEIGHT));
    }
}
