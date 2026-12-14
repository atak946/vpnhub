//! Profil kaydı (JSON) ve şifreler (macOS Keychain).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const KEYRING_SERVICE: &str = "com.vpnhub.app";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// openconnect protokol adı: pulse (Ivanti), fortinet, gp, anyconnect, f5, nc, array
    pub protocol: String,
    /// vpn.firma.com, https://vpn.firma.com/yol ya da 1.2.3.4:10443
    pub server: String,
    #[serde(default)]
    pub username: String,
    /// İlk bağlantıda onaylanan sunucu sertifikası (pin-sha256:...)
    #[serde(default)]
    pub servercert: Option<String>,
    /// Kayıtlı seçimler (ör. "Realm" -> "CORP_otp"); bir dahaki sefere otomatik girilir
    #[serde(default)]
    pub choices: BTreeMap<String, String>,
    /// Keychain'de şifre var mı. Dosyada tutulur: listeleme Keychain'e dokunmasın
    /// (her erişim macOS'un izin penceresini tetikleyebilir).
    #[serde(default)]
    pub has_password: bool,
    /// Keychain'de TOTP anahtarı var mı (kod otomatik üretilir). has_password gibi dosyada tutulur.
    #[serde(default)]
    pub has_totp: bool,
    /// Split tunnel: boşsa sunucunun gönderdiği rotalar (genelde tüm trafik)
    #[serde(default)]
    pub routes: Vec<String>,
    /// Sadece bu alan adları VPN DNS'ine sorulur; boşsa sunucu DNS'i sistem geneline uygulanır
    #[serde(default)]
    pub dns_domains: Vec<String>,
    /// Bağlıyken düzenli ping atılan iç adres (tünel gerçekten çalışıyor mu)
    #[serde(default)]
    pub health_host: Option<String>,
    /// OpenVPN profili özeti (sadece gösterim; bağlanırken profil dosyasından yeniden okunur).
    /// Profil metni ayrı dosyada durur: listeleme anahtarları arayüze taşımasın.
    #[serde(default)]
    pub ovpn: Option<vpnhub_proto::ovpn::Summary>,
}

pub struct Store {
    path: PathBuf,
    ovpn_dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Self { path: dir.join("profiles.json"), ovpn_dir: dir.join("ovpn") }
    }

    pub fn load(&self) -> Vec<Profile> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn write(&self, list: &[Profile]) -> Result<(), String> {
        let json = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| format!("Profil dosyası yazılamadı: {e}"))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| format!("Profil dosyası yazılamadı: {e}"))
    }

    pub fn get(&self, id: &str) -> Option<Profile> {
        self.load().into_iter().find(|p| p.id == id)
    }

    pub fn upsert(&self, mut p: Profile) -> Result<Profile, String> {
        validate(&p)?;
        let mut list = self.load();
        if p.id.is_empty() {
            p.id = new_id(&p.name);
        }
        match list.iter_mut().find(|x| x.id == p.id) {
            Some(x) => {
                // Şifre/TOTP durumu sadece kendi set fonksiyonlarıyla değişir; UI'dan geleni yok say
                p.has_password = x.has_password;
                p.has_totp = x.has_totp;
                // Sunucu adresi ya da protokol değiştiyse eski sertifika onayı geçersiz
                if x.server != p.server || x.protocol != p.protocol {
                    p.servercert = None;
                    p.choices.clear();
                }
                *x = p.clone();
            }
            None => {
                p.has_password = false;
                p.has_totp = false;
                list.push(p.clone());
            }
        }
        self.write(&list)?;
        Ok(p)
    }

    pub fn set_servercert(&self, id: &str, cert: Option<String>) -> Result<(), String> {
        let mut list = self.load();
        if let Some(x) = list.iter_mut().find(|x| x.id == id) {
            x.servercert = cert;
        }
        self.write(&list)
    }

    pub fn set_choices(&self, id: &str, choices: &[(String, String)]) -> Result<(), String> {
        let mut list = self.load();
        if let Some(x) = list.iter_mut().find(|x| x.id == id) {
            x.choices.extend(choices.iter().cloned());
        }
        self.write(&list)
    }

    pub fn set_has_password(&self, id: &str, value: bool) -> Result<(), String> {
        self.update(id, |x| x.has_password = value)
    }

    pub fn set_has_totp(&self, id: &str, value: bool) -> Result<(), String> {
        self.update(id, |x| x.has_totp = value)
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut Profile)) -> Result<(), String> {
        let mut list = self.load();
        if let Some(x) = list.iter_mut().find(|x| x.id == id) {
            f(x);
        }
        self.write(&list)
    }

    pub fn reset_choices(&self, id: &str) -> Result<(), String> {
        let mut list = self.load();
        if let Some(x) = list.iter_mut().find(|x| x.id == id) {
            x.choices.clear();
        }
        self.write(&list)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut list = self.load();
        list.retain(|p| p.id != id);
        let _ = delete_password(id);
        let _ = delete_totp(id);
        let _ = std::fs::remove_file(self.ovpn_path(id)?);
        self.write(&list)
    }

    /// Profil kimliği dosya adına gider: sadece new_id'nin ürettiği karakterler
    fn ovpn_path(&self, id: &str) -> Result<PathBuf, String> {
        let ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !ok {
            return Err("Geçersiz profil kimliği".into());
        }
        Ok(self.ovpn_dir.join(format!("{id}.ovpn")))
    }

    /// OpenVPN profil metni (temizlenmiş). Anahtar içerebilir: sadece kullanıcı okuyabilir.
    pub fn save_ovpn(&self, id: &str, text: &str) -> Result<(), String> {
        let path = self.ovpn_path(id)?;
        std::fs::create_dir_all(&self.ovpn_dir).map_err(|e| format!("Profil klasörü oluşturulamadı: {e}"))?;
        let tmp = path.with_extension("ovpn.tmp");
        write_private(&tmp, text).map_err(|e| format!("OpenVPN profili yazılamadı: {e}"))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("OpenVPN profili yazılamadı: {e}"))
    }

    pub fn load_ovpn(&self, id: &str) -> Result<String, String> {
        std::fs::read_to_string(self.ovpn_path(id)?)
            .map_err(|e| format!("OpenVPN profili okunamadı ({e}); profili düzenleyip .ovpn dosyasını yeniden seçin"))
    }
}

#[cfg(unix)]
fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.write_all(text.as_bytes())
}

/// Windows: %APPDATA% kullanıcıya özel; varsayılan ACL yeterli
#[cfg(not(unix))]
fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)
}

fn validate(p: &Profile) -> Result<(), String> {
    if p.name.trim().is_empty() {
        return Err("Profil adı boş olamaz".into());
    }
    let is_ovpn = p.protocol == vpnhub_proto::ovpn::PROTOCOL;
    if !is_ovpn && !vpnhub_proto::ALLOWED_PROTOCOLS.contains(&p.protocol.as_str()) {
        return Err(format!("Desteklenmeyen protokol: {}", p.protocol));
    }
    if is_ovpn && p.ovpn.is_none() {
        return Err("OpenVPN profil dosyası (.ovpn) seçin".into());
    }
    let s = p.server.trim();
    if s.is_empty() || s.starts_with('-') || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Geçersiz sunucu adresi".into());
    }
    if p.username.starts_with('-') || p.username.chars().any(|c| c.is_control()) {
        return Err("Geçersiz kullanıcı adı".into());
    }
    if p.routes.len() > vpnhub_proto::MAX_ROUTES || p.dns_domains.len() > vpnhub_proto::MAX_DNS_DOMAINS {
        return Err("Ağ ya da alan adı listesi çok uzun".into());
    }
    for r in &p.routes {
        vpnhub_proto::parse_cidr(r)?;
    }
    for d in &p.dns_domains {
        vpnhub_proto::validate_domain(d)?;
    }
    if let Some(h) = &p.health_host {
        let ok = !h.is_empty()
            && h.len() <= 253
            && !h.starts_with('-')
            && h.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c));
        if !ok {
            return Err(format!("Geçersiz kontrol adresi: {h}"));
        }
    }
    Ok(())
}

fn new_id(name: &str) -> String {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    format!("{}-{}", if slug.is_empty() { "vpn".into() } else { slug }, ts % 100_000)
}

/// Kayıtlı sırrı okur. Ok(None): depoda yok (ör. Windows'ta 0.1.5 öncesi sürüm şifreyi
/// sadece bellekte tutuyordu). Err: depo okunamadı ya da kullanıcı erişimi reddetti.
fn read_secret(account: &str) -> Result<Option<String>, String> {
    match keyring::Entry::new(KEYRING_SERVICE, account).and_then(|e| e.get_password()) {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub fn get_password(id: &str) -> Result<Option<String>, String> {
    read_secret(id)
}

pub fn set_password(id: &str, pw: &str) -> Result<(), String> {
    keyring::Entry::new(KEYRING_SERVICE, id)
        .and_then(|e| e.set_password(pw))
        .map_err(|e| format!("Şifre Keychain'e kaydedilemedi: {e}"))
}

/// TOTP anahtarı şifreyle aynı Keychain servisinde, ayrı hesap adıyla durur
fn totp_account(id: &str) -> String {
    format!("{id}#totp")
}

pub fn get_totp(id: &str) -> Result<Option<String>, String> {
    read_secret(&totp_account(id))
}

pub fn set_totp(id: &str, secret: &str) -> Result<(), String> {
    keyring::Entry::new(KEYRING_SERVICE, &totp_account(id))
        .and_then(|e| e.set_password(secret))
        .map_err(|e| format!("TOTP anahtarı Keychain'e kaydedilemedi: {e}"))
}

pub fn delete_totp(id: &str) -> Result<(), String> {
    match keyring::Entry::new(KEYRING_SERVICE, &totp_account(id)).and_then(|e| e.delete_credential()) {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("TOTP anahtarı silinemedi: {e}")),
    }
}

pub fn delete_password(id: &str) -> Result<(), String> {
    match keyring::Entry::new(KEYRING_SERVICE, id).and_then(|e| e.delete_credential()) {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("Şifre silinemedi: {e}")),
    }
}
