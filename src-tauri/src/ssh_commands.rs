//! SSH tünellerini Tauri'ye bağlar: komutlar, olaylar, soru penceresi, tepsi menüsü satırları.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager as _};
use tokio::sync::oneshot;

use crate::ssh_manager::{Answer, Manager, Phase, PromptFuture, Secrets, SshPrompt, SshUi, TunnelState};
use crate::ssh_store::{keychain_account, Tunnel, TunnelStore};
use crate::{profiles, rebuild_tray, show_window, watch, AppState};

/// Çıkışta tünellerin düzgün kapanması için en fazla beklenecek süre
const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

/// AppState'te durur
pub struct Ssh {
    manager: Manager,
    store: Arc<TunnelStore>,
    prompts: Arc<Prompts>,
}

impl Ssh {
    pub fn new(app: &AppHandle, dir: PathBuf) -> Self {
        let store = Arc::new(TunnelStore::new(dir));
        let prompts = Arc::new(Prompts::default());
        let ui = Arc::new(TauriSshUi { app: app.clone(), store: store.clone(), prompts: prompts.clone() });
        let rt = tauri::async_runtime::handle().inner().clone();
        Self { manager: Manager::new(store.clone(), Arc::new(KeychainSecrets), ui, rt), store, prompts }
    }

    pub fn start_auto(&self) {
        self.manager.start_auto();
    }

    pub fn close_all(&self) {
        let _ = tauri::async_runtime::block_on(async {
            tokio::time::timeout(QUIT_TIMEOUT, self.manager.disconnect_all()).await
        });
    }

    /// Tepsi menüsü satırları: (öğe kimliği, metin)
    pub fn menu_items(&self) -> Vec<(String, String)> {
        menu_items(&self.store.load().unwrap_or_default(), &self.manager.states())
    }

    /// Menü öğesi SSH tüneline aitse işler
    pub fn on_menu(&self, item: &str) -> bool {
        if let Some(id) = item.strip_prefix("ssh-connect:") {
            self.manager.connect(id);
        } else if let Some(id) = item.strip_prefix("ssh-disconnect:") {
            let (manager, id) = (self.manager.clone(), id.to_string());
            tauri::async_runtime::spawn(async move { manager.disconnect(&id).await });
        } else {
            return false;
        }
        true
    }
}

fn menu_items(tunnels: &[Tunnel], states: &[TunnelState]) -> Vec<(String, String)> {
    tunnels
        .iter()
        .map(|t| {
            let phase = states.iter().find(|s| s.id == t.id).map_or(Phase::Off, |s| s.phase);
            match phase {
                Phase::Off | Phase::Failed => (format!("ssh-connect:{}", t.id), format!("{} — Bağlan", t.name)),
                Phase::Connected => (format!("ssh-disconnect:{}", t.id), format!("● {} — Kes", t.name)),
                Phase::Connecting | Phase::Reconnecting => {
                    (format!("ssh-disconnect:{}", t.id), format!("{} — Bağlanıyor… (Kes)", t.name))
                }
            }
        })
        .collect()
}

struct KeychainSecrets;

impl Secrets for KeychainSecrets {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        profiles::get_password(&keychain_account(id))
    }
    fn set(&self, id: &str, password: &str) -> Result<(), String> {
        profiles::set_password(&keychain_account(id), password)
    }
    fn delete(&self, id: &str) -> Result<(), String> {
        profiles::delete_password(&keychain_account(id))
    }
}

// ---------- Sorular ----------

#[derive(Clone, Serialize)]
pub struct PromptEvent {
    prompt_id: u64,
    tunnel_id: String,
    tunnel_name: String,
    prompt: SshPrompt,
}

type Reply = oneshot::Sender<Option<Answer>>;

/// Cevap bekleyen sorular. Birden çok tünel aynı anda soru sorabilir.
#[derive(Default)]
struct Prompts(Mutex<OpenPrompts>);

#[derive(Default)]
struct OpenPrompts {
    last_id: u64,
    waiting: BTreeMap<u64, (PromptEvent, Reply)>,
}

impl Prompts {
    fn open(&self, tunnel_id: &str, tunnel_name: &str, prompt: SshPrompt) -> (PromptEvent, oneshot::Receiver<Option<Answer>>) {
        let (tx, rx) = oneshot::channel();
        let mut inner = self.0.lock().unwrap();
        inner.last_id += 1;
        let event =
            PromptEvent { prompt_id: inner.last_id, tunnel_id: tunnel_id.into(), tunnel_name: tunnel_name.into(), prompt };
        inner.waiting.insert(event.prompt_id, (event.clone(), tx));
        (event, rx)
    }

    fn answer(&self, prompt_id: u64, answer: Option<Answer>) {
        if let Some((_, reply)) = self.0.lock().unwrap().waiting.remove(&prompt_id) {
            let _ = reply.send(answer);
        }
    }

    /// Soru hâlâ açıksa kapatır ve true döner
    fn close(&self, prompt_id: u64) -> bool {
        self.0.lock().unwrap().waiting.remove(&prompt_id).is_some()
    }

    fn pending(&self) -> Vec<PromptEvent> {
        self.0.lock().unwrap().waiting.values().map(|(e, _)| e.clone()).collect()
    }
}

struct TauriSshUi {
    app: AppHandle,
    store: Arc<TunnelStore>,
    prompts: Arc<Prompts>,
}

/// Cevaplansa da tünel kesilse de soru penceresi kapanır
struct OpenPrompt<'a> {
    ui: &'a TauriSshUi,
    id: u64,
}

impl Drop for OpenPrompt<'_> {
    fn drop(&mut self) {
        self.ui.prompts.close(self.id);
        let _ = self.ui.app.emit("ssh-prompt-closed", self.id);
    }
}

impl SshUi for TauriSshUi {
    fn changed(&self, states: Vec<TunnelState>) {
        let _ = self.app.emit("ssh-tunnels", states);
        // Beklemeden sıraya koyar: ana iş parçacığı o sırada yöneticiyi bekliyor olabilir
        let app = self.app.clone();
        let _ = self.app.run_on_main_thread(move || rebuild_tray(&app));
    }

    fn prompt(&self, tunnel_id: &str, p: SshPrompt) -> PromptFuture<'_> {
        let name = self.store.get(tunnel_id).map(|t| t.name).unwrap_or_default();
        let (event, reply) = self.prompts.open(tunnel_id, &name, p);
        let open = OpenPrompt { ui: self, id: event.prompt_id };
        let app = self.app.clone();
        let _ = self.app.run_on_main_thread(move || show_window(&app));
        let _ = self.app.emit("ssh-prompt", event);
        Box::pin(async move {
            let _open = open;
            reply.await.ok().flatten()
        })
    }

    fn notify(&self, title: &str, body: &str) {
        watch::notify(&self.app, title, body);
    }
}

// ---------- Tauri komutları ----------

fn manager(app: &AppHandle) -> Manager {
    app.state::<AppState>().ssh.manager.clone()
}

/// Keychain erişimi izin penceresinde bekleyebilir; arayüzü dondurmasın
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// Kayıt değişti: tepsi menüsü ve diğer pencereler listeyi yenilesin
fn list_changed(app: &AppHandle) {
    let _ = app.emit("ssh-tunnels", manager(app).states());
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || rebuild_tray(&handle));
}

#[tauri::command]
pub fn list_ssh_tunnels(app: AppHandle) -> Result<Vec<Tunnel>, String> {
    app.state::<AppState>().ssh.store.load()
}

#[tauri::command]
pub fn ssh_tunnel_states(app: AppHandle) -> Vec<TunnelState> {
    manager(&app).states()
}

#[tauri::command]
pub async fn save_ssh_tunnel(app: AppHandle, tunnel: Tunnel, password: Option<String>) -> Result<Tunnel, String> {
    let saved = manager(&app).save(tunnel, password).await;
    list_changed(&app);
    saved
}

#[tauri::command]
pub async fn delete_ssh_tunnel(app: AppHandle, id: String) -> Result<(), String> {
    let result = manager(&app).delete(&id).await;
    list_changed(&app);
    result
}

#[tauri::command]
pub fn connect_ssh_tunnel(app: AppHandle, id: String) {
    manager(&app).connect(&id);
}

#[tauri::command]
pub async fn disconnect_ssh_tunnel(app: AppHandle, id: String) {
    manager(&app).disconnect(&id).await;
}

#[tauri::command]
pub async fn forget_ssh_password(app: AppHandle, id: String) -> Result<(), String> {
    let m = manager(&app);
    let result = blocking(move || m.forget_password(&id)).await;
    list_changed(&app);
    result
}

#[tauri::command]
pub fn reset_ssh_host_key(app: AppHandle, id: String) -> Result<(), String> {
    let result = manager(&app).reset_host_key(&id);
    list_changed(&app);
    result
}

/// value None: kullanıcı vazgeçti
#[tauri::command]
pub fn answer_ssh_prompt(app: AppHandle, prompt_id: u64, value: Option<String>, remember: bool) {
    let answer = value.map(|value| Answer { value, remember });
    app.state::<AppState>().ssh.prompts.answer(prompt_id, answer);
}

/// Soru sorulurken yüklenmekte olan pencere olayı kaçırmış olabilir
#[tauri::command]
pub fn pending_ssh_prompts(app: AppHandle) -> Vec<PromptEvent> {
    app.state::<AppState>().ssh.prompts.pending()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh_manager::Phase;

    fn tunnel(id: &str) -> Tunnel {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": "Ad", "host": "ssh.example.com", "username": "ali", "forwards": []
        }))
        .unwrap()
    }

    fn state(phase: Phase) -> TunnelState {
        TunnelState { id: "a".into(), phase, since: None, message: None, forwards: vec![] }
    }

    #[test]
    fn menu_offers_the_opposite_of_the_current_state() {
        let row = |phase| menu_items(&[tunnel("a")], &[state(phase)]).remove(0);
        let own = |a: &str, b: &str| (a.to_string(), b.to_string());
        for phase in [Phase::Off, Phase::Failed] {
            assert_eq!(row(phase), own("ssh-connect:a", "Ad — Bağlan"));
        }
        assert_eq!(row(Phase::Connected), own("ssh-disconnect:a", "● Ad — Kes"));
        for phase in [Phase::Connecting, Phase::Reconnecting] {
            assert_eq!(row(phase), own("ssh-disconnect:a", "Ad — Bağlanıyor… (Kes)"));
        }
    }

    #[test]
    fn menu_without_state_or_tunnels() {
        assert_eq!(menu_items(&[tunnel("b")], &[state(Phase::Connected)])[0].0, "ssh-connect:b");
        assert!(menu_items(&[], &[]).is_empty());
    }

    #[test]
    fn answers_reach_only_their_own_prompt() {
        let book = Prompts::default();
        let (a, mut rx_a) = book.open("a", "A", SshPrompt::Password { retry: false });
        let (b, mut rx_b) = book.open("b", "B", SshPrompt::Password { retry: false });
        assert_ne!(a.prompt_id, b.prompt_id);
        assert_eq!(book.pending().len(), 2);

        book.answer(b.prompt_id, Some(Answer { value: "x".into(), remember: true }));
        assert_eq!(rx_b.try_recv().unwrap().unwrap().value, "x");
        assert!(rx_a.try_recv().is_err());
        assert_eq!(book.pending().len(), 1);

        assert!(book.close(a.prompt_id));
        assert!(!book.close(a.prompt_id));
        assert!(book.pending().is_empty());
    }

    #[test]
    fn answering_unknown_prompt_is_ignored() {
        Prompts::default().answer(42, None);
    }
}
