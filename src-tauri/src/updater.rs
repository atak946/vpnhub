//! Otomatik güncelleme: GitHub Releases'teki latest.json (imzalı güncelleme paketi).
//! Güncelleme kendiliğinden kurulmaz: arayüze bildirilir, kullanıcı onaylayınca indirilip
//! uygulama yeniden başlatılır. Paketlenmiş uygulamada açılışta gömülü ağ uzantısı da
//! etkinleştirilir; güncellemeyle gelen yeni uzantı sürümü böylece devreye girer.

use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

use crate::tunnel_client;

const FIRST_CHECK_DELAY: Duration = Duration::from_secs(15);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
}

pub async fn check(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    let update = app
        .updater()
        .map_err(|e| format!("Güncelleme denetlenemedi: {e}"))?
        .check()
        .await
        .map_err(|e| format!("Güncelleme denetlenemedi: {e}"))?;
    Ok(update.map(|u| UpdateInfo { version: u.version.clone(), notes: u.body.clone() }))
}

/// İndirir, imzasını doğrular, kurar ve uygulamayı yeniden başlatır
pub async fn install(app: &AppHandle) -> Result<(), String> {
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| format!("Güncelleme denetlenemedi: {e}"))?
        .ok_or("Yeni sürüm yok")?;
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| format!("Güncelleme kurulamadı: {e}"))?;
    app.restart();
}

/// Release sürümünde arka planda düzenli denetim; yeni sürüm varsa "update-available" yayar
pub fn spawn_background_check(app: AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK_DELAY);
        loop {
            match tauri::async_runtime::block_on(check(&app)) {
                Ok(Some(info)) => {
                    let _ = app.emit("update-available", info);
                }
                Ok(None) => {}
                Err(e) => eprintln!("{e}"),
            }
            std::thread::sleep(CHECK_INTERVAL);
        }
    });
}

/// Paketlenmiş uygulamada (kontrol aracı uygulamanın içindeyse) gömülü uzantıyı etkinleştir.
/// Aynı sürüm zaten etkinse sistem bir şey yapmaz; güncellemeden sonra yenisiyle değiştirir.
pub fn refresh_bundled_extension() {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(tunnel_client::BUNDLED_NAME)))
        .is_some_and(|p| p.exists());
    if !bundled {
        return;
    }
    std::thread::spawn(|| {
        if let Err(e) = tunnel_client::activate() {
            eprintln!("Ağ uzantısı etkinleştirilemedi: {e}");
        }
    });
}
