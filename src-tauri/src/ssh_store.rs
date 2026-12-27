//! SSH tünel kayıtları (tunnels.json). Parola burada değil, Keychain'de durur.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::Ipv6Addr;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Altındaki portları dinlemek yönetici yetkisi ister
const MIN_LOCAL_PORT: u16 = 1024;
const MAX_FORWARDS: usize = 64;

/// 127.0.0.1:local_port -> (sunucunun gördüğü) remote_host:remote_port
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forward {
    #[serde(default)]
    pub label: String,
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tunnel {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    pub forwards: Vec<Forward>,
    /// İlk bağlantıda onaylanan sunucu anahtarı (SHA256:...)
    #[serde(default)]
    pub host_key: Option<String>,
    /// Keychain'de parola var mı. Dosyada tutulur: listeleme Keychain'e dokunmasın.
    #[serde(default)]
    pub has_password: bool,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
}

fn default_port() -> u16 {
    22
}

fn default_true() -> bool {
    true
}

/// Parolanın Keychain'deki hesap adı; VPN profillerinin kimlikleriyle çakışmaz
pub fn keychain_account(id: &str) -> String {
    format!("ssh:{id}")
}

pub struct TunnelStore {
    path: PathBuf,
    /// Oku-değiştir-yaz adımlarını sıralar: tüneller aynı anda kayıt güncelleyebilir
    write_lock: Mutex<()>,
}

impl TunnelStore {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Self { path: dir.join("tunnels.json"), write_lock: Mutex::new(()) }
    }

    /// Bozuk dosya hata döner: boş liste sayılsaydı ilk kayıt tüm tünelleri silerdi
    pub fn load(&self) -> Result<Vec<Tunnel>, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(s) => serde_json::from_str(&s).map_err(|e| format!("Tünel dosyası bozuk ({}): {e}", self.path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(format!("Tünel dosyası okunamadı: {e}")),
        }
    }

    pub fn get(&self, id: &str) -> Result<Tunnel, String> {
        self.load()?.into_iter().find(|t| t.id == id).ok_or_else(|| "Tünel bulunamadı".into())
    }

    /// host_key ve has_password arayüzden alınmaz: onları sadece bağlantı akışı değiştirir
    pub fn save(&self, t: Tunnel) -> Result<Tunnel, String> {
        let mut t = checked(t)?;
        self.modify(|list| {
            if t.id.is_empty() {
                t.id = new_id(list);
                t.host_key = None;
                t.has_password = false;
                list.push(t.clone());
                return Ok(t);
            }
            let old = list.iter_mut().find(|x| x.id == t.id).ok_or("Tünel bulunamadı")?;
            let same_server = old.host == t.host && old.port == t.port;
            t.host_key = old.host_key.clone().filter(|_| same_server);
            // Parola girildiği sunucuya aittir: adres değişince başkasına gönderilmesin
            t.has_password = old.has_password && same_server && old.username == t.username;
            *old = t.clone();
            Ok(t)
        })
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        self.modify(|list| {
            list.retain(|t| t.id != id);
            Ok(())
        })
    }

    pub fn set_has_password(&self, id: &str, value: bool) -> Result<(), String> {
        self.update(id, |t| t.has_password = value)
    }

    pub fn set_host_key(&self, id: &str, value: Option<String>) -> Result<(), String> {
        self.update(id, |t| t.host_key = value)
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut Tunnel)) -> Result<(), String> {
        self.modify(|list| {
            f(list.iter_mut().find(|t| t.id == id).ok_or("Tünel bulunamadı")?);
            Ok(())
        })
    }

    fn modify<T>(&self, f: impl FnOnce(&mut Vec<Tunnel>) -> Result<T, String>) -> Result<T, String> {
        let _guard = self.write_lock.lock().unwrap();
        let mut list = self.load()?;
        let out = f(&mut list)?;
        let json = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, json)
            .and_then(|_| std::fs::rename(&tmp, &self.path))
            .map_err(|e| format!("Tünel dosyası yazılamadı: {e}"))?;
        Ok(out)
    }
}

fn new_id(list: &[Tunnel]) -> String {
    let mut n = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    while list.iter().any(|t| t.id == format!("ssh-{n}")) {
        n += 1;
    }
    format!("ssh-{n}")
}

/// Boşlukları kırpar ve doğrular
pub fn checked(t: Tunnel) -> Result<Tunnel, String> {
    let t = normalized(t);
    validate(&t)?;
    Ok(t)
}

fn normalized(mut t: Tunnel) -> Tunnel {
    for s in [&mut t.name, &mut t.host, &mut t.username] {
        *s = s.trim().to_string();
    }
    for f in &mut t.forwards {
        f.label = f.label.trim().to_string();
        f.remote_host = f.remote_host.trim().to_string();
    }
    t
}

fn valid_host(h: &str) -> bool {
    let name = !h.is_empty()
        && h.len() <= 253
        && !h.starts_with('-')
        && h.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c));
    name || h.parse::<Ipv6Addr>().is_ok()
}

fn validate(t: &Tunnel) -> Result<(), String> {
    if t.name.is_empty() {
        return Err("Tünel adı boş olamaz".into());
    }
    if !valid_host(&t.host) {
        return Err("Geçersiz sunucu adresi. Sadece alan adı ya da IP yaz; portun ayrı alanı var.".into());
    }
    if t.port == 0 {
        return Err("Geçersiz SSH portu".into());
    }
    if t.username.is_empty() || t.username.chars().any(char::is_control) {
        return Err("Geçersiz kullanıcı adı".into());
    }
    if t.forwards.is_empty() {
        return Err("En az bir port yönlendirmesi ekle".into());
    }
    if t.forwards.len() > MAX_FORWARDS {
        return Err(format!("En fazla {MAX_FORWARDS} yönlendirme eklenebilir"));
    }
    let mut seen = HashSet::new();
    for f in &t.forwards {
        if f.local_port < MIN_LOCAL_PORT {
            return Err(format!("Yerel port {MIN_LOCAL_PORT}-65535 arasında olmalı: {}", f.local_port));
        }
        if !seen.insert(f.local_port) {
            return Err(format!("Yerel port birden fazla kez kullanılmış: {}", f.local_port));
        }
        if !valid_host(&f.remote_host) {
            return Err(format!("Geçersiz hedef adresi: {}", f.remote_host));
        }
        if f.remote_port == 0 {
            return Err("Geçersiz hedef portu".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn store() -> (TempDir, TunnelStore) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("vpnhub-ssh-store-{}-{n}", std::process::id()));
        (TempDir(dir.clone()), TunnelStore::new(dir))
    }

    fn forward(local_port: u16) -> Forward {
        Forward { label: "Veritabanı".into(), local_port, remote_host: "10.0.0.5".into(), remote_port: 5432 }
    }

    fn tunnel() -> Tunnel {
        Tunnel {
            id: String::new(),
            name: "Sunucum".into(),
            host: "ssh.example.com".into(),
            port: 22,
            username: "ali".into(),
            forwards: vec![forward(15432)],
            host_key: None,
            has_password: false,
            auto_start: false,
            auto_reconnect: true,
        }
    }

    #[test]
    fn save_then_load_round_trips() {
        let (_d, s) = store();
        let saved = s.save(tunnel()).unwrap();
        assert!(!saved.id.is_empty());
        assert_eq!(s.load().unwrap(), vec![saved.clone()]);
        assert_eq!(s.get(&saved.id).unwrap(), saved);
        s.delete(&saved.id).unwrap();
        assert!(s.load().unwrap().is_empty());
        assert!(s.get(&saved.id).is_err());
    }

    #[test]
    fn missing_fields_use_defaults() {
        let t: Tunnel = serde_json::from_str(
            r#"{"name":"a","host":"ssh.example.com","username":"ali",
                "forwards":[{"local_port":15432,"remote_host":"10.0.0.5","remote_port":5432}]}"#,
        )
        .unwrap();
        assert_eq!(t.port, 22);
        assert!(!t.auto_start);
        assert!(t.auto_reconnect);
    }

    #[test]
    fn corrupt_file_is_an_error_and_kept() {
        let (d, s) = store();
        let path = d.0.join("tunnels.json");
        std::fs::write(&path, "{bozuk").unwrap();
        assert!(s.load().is_err());
        assert!(s.save(tunnel()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{bozuk");
    }

    #[test]
    fn save_ignores_client_host_key_and_has_password() {
        let (_d, s) = store();
        let forged = Tunnel { host_key: Some("SHA256:x".into()), has_password: true, ..tunnel() };
        let saved = s.save(forged).unwrap();
        assert_eq!((saved.host_key.clone(), saved.has_password), (None, false));

        s.set_host_key(&saved.id, Some("SHA256:real".into())).unwrap();
        s.set_has_password(&saved.id, true).unwrap();
        let again = s.save(Tunnel { name: "Yeni ad".into(), ..saved }).unwrap();
        assert_eq!(again.name, "Yeni ad");
        assert_eq!(again.host_key.as_deref(), Some("SHA256:real"));
        assert!(again.has_password);
    }

    #[test]
    fn changing_host_or_port_clears_host_key() {
        let (_d, s) = store();
        for change in [|t: &mut Tunnel| t.host = "203.0.113.10".into(), |t: &mut Tunnel| t.port = 2222] {
            let mut t = s.save(tunnel()).unwrap();
            s.set_host_key(&t.id, Some("SHA256:real".into())).unwrap();
            change(&mut t);
            assert_eq!(s.save(t).unwrap().host_key, None);
        }
    }

    #[test]
    fn rejects_invalid_input() {
        let (_d, s) = store();
        let bad: Vec<(&str, Tunnel)> = vec![
            ("boş ad", Tunnel { name: " ".into(), ..tunnel() }),
            ("boş kullanıcı", Tunnel { username: "".into(), ..tunnel() }),
            ("boş sunucu", Tunnel { host: "".into(), ..tunnel() }),
            ("portlu sunucu", Tunnel { host: "ssh.example.com:2222".into(), ..tunnel() }),
            ("url", Tunnel { host: "ssh://ssh.example.com".into(), ..tunnel() }),
            ("boşluk", Tunnel { host: "a b".into(), ..tunnel() }),
            ("port 0", Tunnel { port: 0, ..tunnel() }),
            ("yerel port 1023", Tunnel { forwards: vec![forward(1023)], ..tunnel() }),
            ("hedef port 0", Tunnel { forwards: vec![Forward { remote_port: 0, ..forward(15432) }], ..tunnel() }),
            ("hedef boş", Tunnel { forwards: vec![Forward { remote_host: "".into(), ..forward(15432) }], ..tunnel() }),
            ("yönlendirme yok", Tunnel { forwards: vec![], ..tunnel() }),
            ("yinelenen port", Tunnel { forwards: vec![forward(15432), forward(15432)], ..tunnel() }),
        ];
        for (why, t) in bad {
            assert!(s.save(t).is_err(), "kabul edildi: {why}");
        }
        assert!(s.load().unwrap().is_empty());
    }

    #[test]
    fn trims_and_accepts_ipv6() {
        let (_d, s) = store();
        assert_eq!(s.save(Tunnel { host: " ssh.example.com ".into(), ..tunnel() }).unwrap().host, "ssh.example.com");
        for host in ["2001:db8::1", "10.0.0.5"] {
            assert_eq!(s.save(Tunnel { host: host.into(), ..tunnel() }).unwrap().host, host);
        }
    }

    #[test]
    fn same_local_port_allowed_across_tunnels() {
        let (_d, s) = store();
        let a = s.save(tunnel()).unwrap();
        let b = s.save(tunnel()).unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(s.load().unwrap().len(), 2);
    }
}
