//! Bağlantı izleme: durum geçişlerinde bildirim, beklenmedik kopmada yeniden
//! bağlanma ve bağlıyken düzenli sağlık kontrolü.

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

/// refresh_status'tan her durum değişikliğinde çağrılır
pub fn on_status_change(app: &AppHandle, prev: Option<&Status>, cur: Option<&Status>) {
    let (Some(prev), Some(cur)) = (prev, cur) else { return };
    let same_profile = prev.profile_id.is_some() && prev.profile_id == cur.profile_id;
    let name = cur.profile_name.clone().unwrap_or_else(|| "VPN".into());

    if cur.state == VpnState::Connected && prev.state != VpnState::Connected {
        notify(app, &format!("{name} bağlandı"), "Tünel kuruldu.");
        return;
    }
    // Kullanıcı kopardığında durum Idle olur; Connected -> Failed (uzantı hatayla kapandı) beklenmedik kopmadır
    if !(same_profile && prev.state == VpnState::Connected && cur.state == VpnState::Failed) {
        return;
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
