//! Bağlantı izleme: durum geçişlerinde bildirim, beklenmedik kopmada yeniden
//! bağlanma ve bağlıyken düzenli sağlık kontrolü.

use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use vpnhub_proto::{State as VpnState, Status};

use crate::health::{self, Health};
use crate::AppState;

const HEALTH_INTERVAL: Duration = Duration::from_secs(20);

pub fn notify(app: &AppHandle, title: &str, body: &str) {
    if !app.state::<AppState>().settings_store.load().notifications {
        return;
    }
    let _ = app.notification().builder().title(title).body(body).show();
}

#[derive(Debug, PartialEq, Eq)]
enum Transition {
    Connected,
    /// Ağ değişiminden sonra aynı tünel geri geldi
    Recovered,
    /// Kurulmuş tünel hatayla kapandı
    Dropped,
    Other,
}

/// Kurulu tünel kapanırken ara durumlardan geçebilir (Connected -> Connecting -> Failed),
/// bu yüzden sadece önceki duruma değil tünelin daha önce kurulup kurulmadığına bakılır.
fn classify(prev: VpnState, cur: VpnState, was_up: bool) -> Transition {
    match cur {
        _ if prev == cur => Transition::Other,
        VpnState::Connected if was_up => Transition::Recovered,
        VpnState::Connected => Transition::Connected,
        // Kullanıcı kopardığında durum Failed değil Idle olur
        VpnState::Failed if was_up => Transition::Dropped,
        _ => Transition::Other,
    }
}

/// refresh_status'tan her durum değişikliğinde çağrılır
pub fn on_status_change(app: &AppHandle, prev: Option<&Status>, cur: Option<&Status>) {
    let Some(cur) = cur else { return };
    let was_up_flag = &app.state::<AppState>().tunnel_was_up;
    let was_up = match cur.state {
        VpnState::Connected => was_up_flag.swap(true, Ordering::Relaxed),
        VpnState::Idle | VpnState::Failed => was_up_flag.swap(false, Ordering::Relaxed),
        VpnState::Connecting | VpnState::Disconnecting => was_up_flag.load(Ordering::Relaxed),
    };
    let Some(prev) = prev else { return };
    let same_profile = prev.profile_id.is_some() && prev.profile_id == cur.profile_id;
    let name = cur.profile_name.clone().unwrap_or_else(|| "VPN".into());

    match classify(prev.state, cur.state, was_up) {
        Transition::Connected => return notify(app, &format!("{name} bağlandı"), "Tünel kuruldu."),
        Transition::Recovered => {
            return notify(app, &format!("{name} yeniden bağlandı"), "Ağ değişikliğinden sonra tünel geri geldi.")
        }
        Transition::Dropped if same_profile => {}
        Transition::Dropped | Transition::Other => return,
    }
    let settings = app.state::<AppState>().settings_store.load();
    let reason = cur.last_error.clone().unwrap_or_else(|| "Bağlantı beklenmedik şekilde kapandı.".into());
    if !settings.auto_reconnect {
        notify(app, &format!("{name} bağlantısı düştü"), &reason);
        return;
    }
    notify(app, &format!("{name} bağlantısı düştü"), "Yeniden bağlanılıyor…");
    let Some(id) = cur.profile_id.clone() else { return };
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = crate::do_connect(&app, &id) {
            if e != crate::auth::CANCELLED {
                notify(&app, &format!("{name} yeniden bağlanamadı"), &e);
            }
        }
    });
}

/// Bağlıyken profildeki health_host'a düzenli ping atar, sonucu "health" olayıyla yayar
pub fn spawn_health_loop(app: AppHandle) {
    std::thread::spawn(move || loop {
        let result = check_once(&app);
        let state = app.state::<AppState>();
        let changed = {
            let mut last = state.health.lock().unwrap();
            let changed = last.as_ref().map(|h| (h.ok, h.latency_ms)) != result.as_ref().map(|h| (h.ok, h.latency_ms))
                || last.is_some() != result.is_some();
            *last = result.clone();
            changed
        };
        if changed {
            let _ = app.emit("health", result);
        }
        std::thread::sleep(HEALTH_INTERVAL);
    });
}

fn check_once(app: &AppHandle) -> Option<Health> {
    let state = app.state::<AppState>();
    let status = state.last_status.lock().unwrap().clone()?;
    if status.state != VpnState::Connected {
        return None;
    }
    let id = status.profile_id?;
    let host = state.store.get(&id)?.health_host?;
    let (ok, latency_ms) = health::probe(&host);
    let checked_at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Some(Health { profile_id: id, host, ok, latency_ms, checked_at })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_is_detected_through_intermediate_states() {
        for prev in [VpnState::Connected, VpnState::Connecting, VpnState::Disconnecting] {
            assert_eq!(classify(prev, VpnState::Failed, true), Transition::Dropped);
        }
    }

    #[test]
    fn failed_first_attempt_is_not_a_drop() {
        assert_eq!(classify(VpnState::Connecting, VpnState::Failed, false), Transition::Other);
    }

    #[test]
    fn recovery_differs_from_first_connect() {
        assert_eq!(classify(VpnState::Connecting, VpnState::Connected, false), Transition::Connected);
        assert_eq!(classify(VpnState::Connecting, VpnState::Connected, true), Transition::Recovered);
    }

    #[test]
    fn user_disconnect_and_repeats_are_ignored() {
        assert_eq!(classify(VpnState::Disconnecting, VpnState::Idle, true), Transition::Other);
        assert_eq!(classify(VpnState::Connected, VpnState::Connected, true), Transition::Other);
    }
}
