//! Uygulama ayarları (app_config_dir/settings.json). Oturum açılışında başlatma
//! ayarı burada değil, işletim sisteminde (LaunchAgent) tutulur.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// macOS: ⌥⌘V. Windows'ta Super = Win tuşu ve Win kısayollarının çoğu sisteme ayrılı: Ctrl+Alt+V
#[cfg(target_os = "macos")]
pub const DEFAULT_SHORTCUT: &str = "Alt+Super+V";
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_SHORTCUT: &str = "Control+Alt+V";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Bağlantı beklenmedik şekilde düşünce yeniden bağlan
    pub auto_reconnect: bool,
    /// Bağlandı / düştü bildirimleri
    pub notifications: bool,
    /// Menü çubuğu panelini açan global kısayol (boşsa kapalı)
    pub shortcut: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self { auto_reconnect: true, notifications: true, shortcut: DEFAULT_SHORTCUT.into() }
    }
}

pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { path: dir.join("settings.json") }
    }

    pub fn load(&self) -> AppSettings {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, s: &AppSettings) -> Result<(), String> {
        let json = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| format!("Ayarlar yazılamadı: {e}"))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| format!("Ayarlar yazılamadı: {e}"))
    }
}
