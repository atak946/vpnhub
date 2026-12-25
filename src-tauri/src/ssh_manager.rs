//! Açık SSH tünelleri: durum, giriş soruları, yeniden bağlanma.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::sync::watch;

use crate::ssh_store::{self, Tunnel, TunnelStore};
use crate::ssh_tunnel::{Asker, ForwardStatus, Listeners, Question, Session, SshError};

const FIRST_WAIT: Duration = Duration::from_secs(2);
const MAX_WAIT: Duration = Duration::from_secs(60);
/// Bu kadar ayakta kalan bağlantı sağlıklı sayılır ve bekleme süresi başa döner;
/// bağlanır bağlanmaz atan sunucu her 2 sn'de bir denenmesin
const STABLE_AFTER: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Off,
    Connecting,
    Connected,
    Reconnecting,
    Failed,
}

#[derive(Clone, Serialize)]
pub struct TunnelState {
    pub id: String,
    pub phase: Phase,
    /// Bağlandığı an (unix sn)
    pub since: Option<u64>,
    pub message: Option<String>,
    pub forwards: Vec<ForwardStatus>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SshPrompt {
    HostKey { fingerprint: String },
    Password { retry: bool },
    Question { text: String, secret: bool },
}

/// HostKey onayında value yok sayılır
pub struct Answer {
    pub value: String,
    pub remember: bool,
}

pub type PromptFuture<'a> = Pin<Box<dyn Future<Output = Option<Answer>> + Send + 'a>>;

pub trait SshUi: Send + Sync + 'static {
    fn changed(&self, states: Vec<TunnelState>);
    /// None: kullanıcı vazgeçti. Tünel kesilirse future yarıda bırakılır (drop).
    fn prompt(&self, tunnel_id: &str, p: SshPrompt) -> PromptFuture<'_>;
    fn notify(&self, title: &str, body: &str);
}

/// Üründe Keychain, testte bellek. Çağrılar bloklayabilir (macOS izin penceresi).
pub trait Secrets: Send + Sync + 'static {
    fn get(&self, id: &str) -> Result<Option<String>, String>;
    fn set(&self, id: &str, password: &str) -> Result<(), String>;
    fn delete(&self, id: &str) -> Result<(), String>;
}

struct Run {
    cancel: watch::Sender<bool>,
    /// Görev bitince (portlar boşalınca) kapanır
    done: watch::Receiver<()>,
}

struct Entry {
    state: TunnelState,
    run: Option<Run>,
}

struct Inner {
    store: Arc<TunnelStore>,
    secrets: Arc<dyn Secrets>,
    ui: Arc<dyn SshUi>,
    rt: tokio::runtime::Handle,
    entries: Mutex<HashMap<String, Entry>>,
    /// Durum olayları arayüze oluştukları sırayla gitsin
    publish: Mutex<()>,
    first_wait: Duration,
}

#[derive(Clone)]
pub struct Manager(Arc<Inner>);

impl Manager {
    pub fn new(
        store: Arc<TunnelStore>,
        secrets: Arc<dyn Secrets>,
        ui: Arc<dyn SshUi>,
        rt: tokio::runtime::Handle,
    ) -> Self {
        Self(Arc::new(Inner {
            store,
            secrets,
            ui,
            rt,
            entries: Mutex::default(),
            publish: Mutex::default(),
            first_wait: FIRST_WAIT,
        }))
    }

    /// Kullanıcı istedi: gerekirse soru sorar. Tünel zaten açık ya da açılıyorsa bir şey yapmaz.
    pub fn connect(&self, id: &str) {
        self.start(id, true, false);
    }

    /// "Uygulama açılınca bağlan" işaretli tüneller. Soru gerektirecek olanlar atlanır.
    pub fn start_auto(&self) {
        for t in self.0.store.load().unwrap_or_default() {
            if t.auto_start && t.has_password && t.host_key.is_some() {
                self.start(&t.id, false, true);
            }
        }
    }

    /// attended: soru sorulabilir. retrying: sunucuya ulaşılamazsa pes etmeden yeniden denenir.
    fn start(&self, id: &str, attended: bool, retrying: bool) {
        let (cancel, mut cancelled) = watch::channel(false);
        let (done_tx, done) = watch::channel(());
        {
            let mut entries = self.0.entries.lock().unwrap();
            if entries.get(id).is_some_and(|e| e.run.is_some()) {
                return;
            }
            let state = TunnelState {
                id: id.into(),
                phase: Phase::Connecting,
                since: None,
                message: None,
                forwards: Vec::new(),
            };
            entries.insert(id.into(), Entry { state, run: Some(Run { cancel, done }) });
        }
        self.0.publish();
        let (inner, id) = (self.0.clone(), id.to_string());
        self.0.rt.spawn(async move {
            let _done = done_tx;
            let mut live = Live::default();
            let end = tokio::select! {
                _ = cancelled.wait_for(|c| *c) => Err(SshError::Cancelled.into()),
                r = inner.run(&id, attended, retrying, &mut live) => r,
            };
            live.close().await;
            inner.finish(&id, end.err());
        });
    }

    /// Portlar boşalınca döner
    pub async fn disconnect(&self, id: &str) {
        let done = {
            let entries = self.0.entries.lock().unwrap();
            entries.get(id).and_then(|e| e.run.as_ref()).map(|r| {
                r.cancel.send_replace(true);
                r.done.clone()
            })
        };
        if let Some(mut done) = done {
            while done.changed().await.is_ok() {}
        }
    }

    pub async fn disconnect_all(&self) {
        let ids: Vec<String> = {
            let entries = self.0.entries.lock().unwrap();
            for r in entries.values().filter_map(|e| e.run.as_ref()) {
                r.cancel.send_replace(true);
            }
            entries.keys().cloned().collect()
        };
        for id in ids {
            self.disconnect(&id).await;
        }
    }

    /// Açık tünel yeni ayarlarla yeniden bağlanır; geçersiz kayıt açık tüneli etkilemez
    pub async fn save(&self, t: Tunnel, password: Option<String>) -> Result<Tunnel, String> {
        let t = ssh_store::checked(t)?;
        let is_new = t.id.is_empty();
        let (was_open, retrying) = match self.0.entries.lock().unwrap().get(&t.id) {
            // Bağlanmış ya da yeniden deneyen tünel, düzenlenince de denemeyi sürdürür
            Some(e) if e.run.is_some() => (true, matches!(e.state.phase, Phase::Connected | Phase::Reconnecting)),
            _ => (false, false),
        };
        if was_open {
            self.disconnect(&t.id).await;
        }
        let id = t.id.clone();
        let result = self.store_with_password(t, password, is_new).await;
        if was_open {
            self.start(&id, true, retrying);
        }
        result
    }

    async fn store_with_password(&self, t: Tunnel, password: Option<String>, is_new: bool) -> Result<Tunnel, String> {
        let mut saved = self.0.store.save(t)?;
        if let Some(pw) = password.filter(|p| !p.is_empty()) {
            if let Err(e) = self.0.remember(&saved.id, pw).await {
                // Form açık kalıp yeniden denenecek: yarım kayıt ikinci bir kopya bırakmasın
                if is_new {
                    let _ = self.0.store.delete(&saved.id);
                }
                return Err(e);
            }
            saved.has_password = true;
        } else if !saved.has_password && !is_new {
            // Sunucu ya da kullanıcı değişince eski parola Keychain'de de kalmasın
            let (secrets, id) = (self.0.secrets.clone(), saved.id.clone());
            tokio::task::spawn_blocking(move || secrets.delete(&id)).await.map_err(|e| e.to_string())??;
        }
        Ok(saved)
    }

    pub async fn delete(&self, id: &str) -> Result<(), String> {
        // Önce kayıt silinir: araya giren bir "Bağlan" tüneli yeniden açamaz
        self.0.store.delete(id)?;
        self.disconnect(id).await;
        self.0.entries.lock().unwrap().remove(id);
        self.0.publish();
        self.0.secrets.delete(id)
    }

    pub fn forget_password(&self, id: &str) -> Result<(), String> {
        self.0.secrets.delete(id)?;
        self.0.store.set_has_password(id, false)
    }

    pub fn reset_host_key(&self, id: &str) -> Result<(), String> {
        self.0.store.set_host_key(id, None)
    }

    /// Bu çalışmada hiç açılmamış tüneller listede olmaz (kapalı sayılır)
    pub fn states(&self) -> Vec<TunnelState> {
        self.0.states()
    }
}

/// Görevin elindeki kaynaklar; iptal edilse de düzgün kapatılır
#[derive(Default)]
struct Live {
    listeners: Option<Listeners>,
    session: Option<Session>,
}

impl Live {
    async fn close(self) {
        if let Some(l) = self.listeners {
            l.close().await;
        }
        if let Some(s) = self.session {
            s.disconnect().await;
        }
    }
}

struct Stop {
    error: SshError,
    message: String,
}

impl From<SshError> for Stop {
    fn from(error: SshError) -> Self {
        Self { message: error.to_string(), error }
    }
}

/// Sunucunun ek sorularını arayüze taşır
struct UiAsker<'a> {
    ui: &'a dyn SshUi,
    id: &'a str,
}

impl Asker for UiAsker<'_> {
    fn ask(&self, q: Question) -> Pin<Box<dyn Future<Output = Option<String>> + Send + '_>> {
        let answer = self.ui.prompt(self.id, SshPrompt::Question { text: q.text, secret: q.secret });
        Box::pin(async move { answer.await.map(|a| a.value) })
    }
}

impl Inner {
    fn states(&self) -> Vec<TunnelState> {
        self.entries.lock().unwrap().values().map(|e| e.state.clone()).collect()
    }

    fn publish(&self) {
        let _order = self.publish.lock().unwrap();
        self.ui.changed(self.states());
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut Entry)) {
        if let Some(e) = self.entries.lock().unwrap().get_mut(id) {
            f(e);
        }
        self.publish();
    }

    fn finish(&self, id: &str, stop: Option<Stop>) {
        let stop = stop.filter(|s| s.error != SshError::Cancelled);
        self.update(id, |e| {
            e.run = None;
            e.state.phase = if stop.is_some() { Phase::Failed } else { Phase::Off };
            e.state.message = stop.map(|s| s.message);
            e.state.since = None;
            e.state.forwards.clear();
        });
    }

    /// Tünel kapanana kadar sürer; hep Err ile biter
    async fn run(&self, id: &str, mut attended: bool, mut retrying: bool, live: &mut Live) -> Result<(), Stop> {
        let mut dropped = false;
        let mut wait = self.first_wait;
        loop {
            let t = self.store.get(id).map_err(|message| Stop { error: SshError::InputRequired, message })?;
            match self.login(&t, attended).await {
                Ok(session) => {
                    // Port açılamazsa da live.close() oturumu düzgün kapatır
                    let session = live.session.insert(session);
                    let listeners = match &mut live.listeners {
                        Some(l) => l,
                        none => none.insert(Listeners::bind(&t.forwards).await?),
                    };
                    listeners.attach(Some(session));
                    let forwards = listeners.status();
                    self.update(id, |e| {
                        e.state.phase = Phase::Connected;
                        e.state.since = SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
                        e.state.message = None;
                        e.state.forwards = forwards;
                    });
                    let up = Instant::now();
                    session.closed().await;
                    listeners.attach(None);
                    live.session = None;

                    let t = self.store.get(id).unwrap_or(t);
                    let title = format!("{} tüneli koptu", t.name);
                    if !t.auto_reconnect {
                        self.ui.notify(&title, "Yeniden bağlanma kapalı.");
                        return Err(SshError::Unreachable("bağlantı koptu".into()).into());
                    }
                    if !t.has_password {
                        self.ui.notify(&title, "Yeniden bağlanmak için giriş gerekiyor.");
                        return Err(SshError::InputRequired.into());
                    }
                    let flapping = dropped && up.elapsed() < STABLE_AFTER;
                    if !flapping {
                        self.ui.notify(&title, "Yeniden bağlanılıyor…");
                        wait = self.first_wait;
                    }
                    (attended, retrying, dropped) = (false, true, true);
                    self.reconnecting(id, None);
                }
                Err(Stop { error: SshError::Unreachable(_), message }) if retrying => self.reconnecting(id, Some(message)),
                Err(stop) => {
                    if !attended && stop.error != SshError::Cancelled {
                        self.ui.notify(&format!("{} tüneli bağlanamadı", t.name), &stop.message);
                    }
                    return Err(stop);
                }
            }
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(MAX_WAIT);
        }
    }

    fn reconnecting(&self, id: &str, message: Option<String>) {
        self.update(id, |e| {
            e.state.phase = Phase::Reconnecting;
            e.state.since = None;
            e.state.message = message;
        });
    }

    async fn login(&self, t: &Tunnel, attended: bool) -> Result<Session, Stop> {
        if !attended {
            let password = self.saved_password(t).await.map_err(|e| Stop {
                error: SshError::InputRequired,
                message: format!("Giriş gerekiyor: kayıtlı parola okunamadı ({e})"),
            })?;
            let password = password.ok_or(SshError::InputRequired)?;
            return Ok(Session::open(t, &password, None).await?);
        }

        let mut t = t.clone();
        if t.host_key.is_none() {
            // Kimlik kayıtlı değilken open() parola aşamasına geçmez, sadece parmak izini getirir
            let fingerprint = match Session::open(&t, "", None).await {
                Err(SshError::UnknownHostKey { fingerprint }) => fingerprint,
                Err(e) => return Err(e.into()),
                Ok(_) => return Err(SshError::Unreachable("sunucu kimliği okunamadı".into()).into()),
            };
            self.ask(&t.id, SshPrompt::HostKey { fingerprint: fingerprint.clone() }).await?;
            t.host_key = Some(fingerprint);
            self.store
                .set_host_key(&t.id, t.host_key.clone())
                .map_err(|message| Stop { error: SshError::InputRequired, message })?;
        }

        // Okunamayan parola yok sayılır: kullanıcı burada, yeniden sorulur
        let mut answer = self.saved_password(&t).await.ok().flatten().map(|value| Answer { value, remember: false });
        let mut retry = false;
        let asker = UiAsker { ui: &*self.ui, id: &t.id };
        loop {
            let a = match answer.take() {
                Some(a) => a,
                None => self.ask(&t.id, SshPrompt::Password { retry }).await?,
            };
            match Session::open(&t, &a.value, Some(&asker)).await {
                Err(SshError::AuthRejected) => retry = true,
                Err(e) => return Err(e.into()),
                Ok(session) => {
                    if a.remember {
                        if let Err(e) = self.remember(&t.id, a.value).await {
                            self.ui.notify(&format!("{}: parola kaydedilemedi", t.name), &e);
                        }
                    }
                    return Ok(session);
                }
            }
        }
    }

    async fn ask(&self, id: &str, p: SshPrompt) -> Result<Answer, SshError> {
        self.ui.prompt(id, p).await.ok_or(SshError::Cancelled)
    }

    async fn saved_password(&self, t: &Tunnel) -> Result<Option<String>, String> {
        if !t.has_password {
            return Ok(None);
        }
        let (secrets, id) = (self.secrets.clone(), t.id.clone());
        tokio::task::spawn_blocking(move || secrets.get(&id)).await.map_err(|e| e.to_string())?
    }

    async fn remember(&self, id: &str, password: String) -> Result<(), String> {
        let (secrets, key) = (self.secrets.clone(), id.to_string());
        tokio::task::spawn_blocking(move || secrets.set(&key, &password)).await.map_err(|e| e.to_string())??;
        self.store.set_has_password(id, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh_store::Forward;
    use crate::ssh_test_server::{echo_server, free_port, Options, TestServer, PASSWORD};
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    /// Sıradaki cevapları verir; cevap kalmadıysa pencere açık kalmış gibi bekler
    #[derive(Default)]
    struct FakeUi {
        answers: Mutex<VecDeque<Option<Answer>>>,
        asked: Mutex<Vec<String>>,
        phases: Mutex<Vec<Phase>>,
        notices: Mutex<Vec<String>>,
    }
    impl SshUi for FakeUi {
        fn changed(&self, states: Vec<TunnelState>) {
            self.phases.lock().unwrap().extend(states.first().map(|s| s.phase));
        }
        fn prompt(&self, _id: &str, p: SshPrompt) -> Pin<Box<dyn Future<Output = Option<Answer>> + Send + '_>> {
            self.asked.lock().unwrap().push(match p {
                SshPrompt::HostKey { .. } => "key".into(),
                SshPrompt::Password { retry } => format!("password retry={retry}"),
                SshPrompt::Question { text, .. } => text,
            });
            let next = self.answers.lock().unwrap().pop_front();
            Box::pin(async move {
                match next {
                    Some(a) => a,
                    None => std::future::pending().await,
                }
            })
        }
        fn notify(&self, title: &str, _body: &str) {
            self.notices.lock().unwrap().push(title.into());
        }
    }

    #[derive(Default)]
    struct MemSecrets(Mutex<HashMap<String, String>>);
    impl Secrets for MemSecrets {
        fn get(&self, id: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(id).cloned())
        }
        fn set(&self, id: &str, password: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(id.into(), password.into());
            Ok(())
        }
        fn delete(&self, id: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(id);
            Ok(())
        }
    }

    struct World {
        dir: PathBuf,
        m: Manager,
        ui: Arc<FakeUi>,
        secrets: Arc<MemSecrets>,
        store: Arc<TunnelStore>,
        srv: TestServer,
        port: u16,
        id: String,
    }
    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const WAIT: Duration = Duration::from_millis(100);

    /// Kayıtlı, henüz hiç bağlanılmamış bir tünel
    async fn world(opts: Options) -> World {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("vpnhub-ssh-manager-{}-{n}", std::process::id()));
        let (srv, port) = (TestServer::start(opts).await, free_port());
        let store = Arc::new(TunnelStore::new(dir.clone()));
        let t = store
            .save(Tunnel {
                id: String::new(),
                name: "Test".into(),
                host: "127.0.0.1".into(),
                port: srv.port,
                username: "ali".into(),
                forwards: vec![Forward {
                    label: String::new(),
                    local_port: port,
                    remote_host: "127.0.0.1".into(),
                    remote_port: echo_server().await,
                }],
                host_key: None,
                has_password: false,
                auto_start: false,
                auto_reconnect: true,
            })
            .unwrap();
        let (ui, secrets) = (Arc::new(FakeUi::default()), Arc::new(MemSecrets::default()));
        let mut m = Manager::new(store.clone(), secrets.clone(), ui.clone(), tokio::runtime::Handle::current());
        Arc::get_mut(&mut m.0).unwrap().first_wait = WAIT;
        World { dir, m, ui, secrets, store, srv, port, id: t.id }
    }

    /// Kimliği onaylı ve parolası kayıtlı tünel
    async fn ready(opts: Options) -> World {
        let w = world(opts).await;
        w.store.set_host_key(&w.id, Some(w.srv.fingerprint.clone())).unwrap();
        w.remember(PASSWORD);
        w
    }

    impl World {
        fn remember(&self, pw: &str) {
            self.secrets.set(&self.id, pw).unwrap();
            self.store.set_has_password(&self.id, true).unwrap();
        }
        fn will_answer(&self, value: &str, remember: bool) {
            self.ui.answers.lock().unwrap().push_back(Some(Answer { value: value.into(), remember }));
        }
        fn will_dismiss(&self) {
            self.ui.answers.lock().unwrap().push_back(None);
        }
        fn asked(&self) -> Vec<String> {
            self.ui.asked.lock().unwrap().clone()
        }
        fn state(&self) -> Option<TunnelState> {
            self.m.states().into_iter().find(|s| s.id == self.id)
        }
        async fn until(&self, what: &str, ok: impl Fn(&World) -> bool) {
            for _ in 0..500 {
                if ok(self) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("beklenen olmadı: {what}; durum {:?}", self.state().map(|s| (s.phase, s.message)));
        }
        async fn phase(&self, p: Phase) {
            self.until(&format!("{p:?}"), |w| w.state().map_or(Phase::Off, |s| s.phase) == p).await;
        }
        async fn echoes(&self, port: u16) -> bool {
            let Ok(mut c) = TcpStream::connect(("127.0.0.1", port)).await else { return false };
            let mut buf = [0; 5];
            c.write_all(b"selam").await.is_ok() && c.read_exact(&mut buf).await.is_ok() && &buf == b"selam"
        }
    }

    async fn is_free(port: u16) -> bool {
        TcpListener::bind(("127.0.0.1", port)).await.is_ok()
    }

    #[tokio::test]
    async fn first_connect_asks_key_then_password_and_remembers() {
        let w = world(Options::default()).await;
        w.will_answer("", false);
        w.will_answer(PASSWORD, true);
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        assert_eq!(w.asked(), ["key", "password retry=false"]);
        assert!(w.echoes(w.port).await);
        let t = w.store.get(&w.id).unwrap();
        assert_eq!(t.host_key.as_ref(), Some(&w.srv.fingerprint));
        assert!(t.has_password);
        assert_eq!(w.secrets.get(&w.id).unwrap().as_deref(), Some(PASSWORD));
        assert!(w.state().unwrap().since.is_some());
    }

    #[tokio::test]
    async fn unremembered_password_is_not_stored() {
        let w = world(Options::default()).await;
        w.will_answer("", false);
        w.will_answer(PASSWORD, false);
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        assert!(w.secrets.0.lock().unwrap().is_empty());
        assert!(!w.store.get(&w.id).unwrap().has_password);
        w.srv.drop_connections();
        w.phase(Phase::Failed).await;
        assert_eq!(w.state().unwrap().message.as_deref(), Some("Giriş gerekiyor"));
        assert_eq!(w.asked().len(), 2);
        assert!(is_free(w.port).await);
    }

    #[tokio::test]
    async fn saved_credentials_connect_without_prompt() {
        let w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        assert!(w.asked().is_empty());
    }

    #[tokio::test]
    async fn wrong_saved_password_asks_again_and_keeps_old_until_success() {
        let w = ready(Options::default()).await;
        w.remember("eski");
        w.will_dismiss();
        w.m.connect(&w.id);
        w.until("ilk soru", |w| w.asked().len() == 1).await;
        w.phase(Phase::Off).await;
        assert_eq!(w.asked(), ["password retry=true"]);
        assert_eq!(w.secrets.get(&w.id).unwrap().as_deref(), Some("eski"));

        w.will_answer("bu da yanlis", true);
        w.will_answer(PASSWORD, true);
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        assert_eq!(w.secrets.get(&w.id).unwrap().as_deref(), Some(PASSWORD));
    }

    #[tokio::test]
    async fn dismissed_prompt_returns_to_off() {
        let w = world(Options::default()).await;
        w.will_dismiss();
        w.m.connect(&w.id);
        w.until("soru", |w| w.asked() == ["key"]).await;
        w.phase(Phase::Off).await;
        assert!(is_free(w.port).await);
        assert_eq!(w.store.get(&w.id).unwrap().host_key, None);
        assert_eq!(w.srv.password_attempts(), 0);
    }

    #[tokio::test]
    async fn double_connect_opens_one_session() {
        let w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        w.m.connect(&w.id);
        tokio::time::sleep(WAIT).await;
        assert_eq!(w.srv.logins(), 1);
        assert_eq!(w.state().unwrap().forwards[0].error, None);
    }

    #[tokio::test]
    async fn reconnects_after_drop() {
        let w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        w.srv.drop_connections();
        w.phase(Phase::Reconnecting).await;
        assert!(!is_free(w.port).await, "port yeniden bağlanırken bırakılmamalı");
        w.phase(Phase::Connected).await;
        assert!(w.echoes(w.port).await);
        assert_eq!(w.ui.notices.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn no_reconnect_when_turned_off() {
        let w = ready(Options::default()).await;
        w.store.save(Tunnel { auto_reconnect: false, ..w.store.get(&w.id).unwrap() }).unwrap();
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        w.srv.drop_connections();
        w.phase(Phase::Failed).await;
        assert!(is_free(w.port).await);
    }

    #[tokio::test]
    async fn first_connect_to_unreachable_server_fails_once() {
        let mut w = ready(Options::default()).await;
        let gone = std::mem::replace(&mut w.srv, TestServer::start(Options::default()).await);
        gone.stop().await;
        w.m.connect(&w.id);
        w.phase(Phase::Failed).await;
        assert!(w.state().unwrap().message.unwrap().contains("bağlanılamadı"));
    }

    #[tokio::test]
    async fn disconnect_during_backoff_stays_off() {
        let w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        w.srv.drop_connections();
        w.phase(Phase::Reconnecting).await;
        w.m.disconnect(&w.id).await;
        assert!(is_free(w.port).await);
        tokio::time::sleep(WAIT * 4).await;
        assert_eq!(w.state().unwrap().phase, Phase::Off);
        assert_eq!(w.srv.logins(), 1);
    }

    #[tokio::test]
    async fn disconnect_while_prompt_open() {
        let w = world(Options::default()).await;
        w.m.connect(&w.id);
        w.until("soru", |w| w.asked() == ["key"]).await;
        w.m.disconnect(&w.id).await;
        tokio::time::sleep(WAIT).await;
        assert_eq!(w.state().unwrap().phase, Phase::Off);
        assert_eq!(w.srv.logins(), 0);
    }

    #[tokio::test]
    async fn reconnect_stops_on_rejected_password() {
        let w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        w.remember("degisti");
        w.srv.drop_connections();
        w.phase(Phase::Failed).await;
        tokio::time::sleep(WAIT * 4).await;
        assert_eq!(w.srv.password_attempts(), 1 + 2, "parola + keyboard-interactive, bir tur");
        assert!(w.asked().is_empty());
    }

    #[tokio::test]
    async fn reconnect_stops_on_changed_key() {
        let mut w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        let port = w.srv.port;
        let old = std::mem::replace(&mut w.srv, TestServer::start(Options::default()).await);
        old.stop().await;
        w.srv = TestServer::start(Options { key_seed: 9, port, ..Default::default() }).await;
        w.phase(Phase::Failed).await;
        assert!(w.state().unwrap().message.unwrap().contains(&w.srv.fingerprint));
        assert_eq!(w.srv.password_attempts(), 0);
    }

    #[tokio::test]
    async fn delete_connected_tunnel() {
        let w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        w.m.delete(&w.id).await.unwrap();
        assert!(is_free(w.port).await);
        assert!(w.store.load().unwrap().is_empty());
        assert!(w.secrets.0.lock().unwrap().is_empty());
        assert!(w.state().is_none());
    }

    #[tokio::test]
    async fn save_connected_tunnel_reconnects_with_new_ports() {
        let w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        let new_port = free_port();
        let mut t = w.store.get(&w.id).unwrap();
        t.forwards[0].local_port = new_port;
        w.m.save(t, None).await.unwrap();
        w.phase(Phase::Connected).await;
        assert!(is_free(w.port).await);
        assert!(w.echoes(new_port).await);
    }

    #[tokio::test]
    async fn renaming_while_reconnecting_keeps_trying() {
        let mut w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        let port = w.srv.port;
        let old = std::mem::replace(&mut w.srv, TestServer::start(Options::default()).await);
        old.stop().await;
        w.phase(Phase::Reconnecting).await;
        let t = Tunnel { name: "Yeni ad".into(), ..w.store.get(&w.id).unwrap() };
        w.m.save(t, None).await.unwrap();
        w.phase(Phase::Reconnecting).await;
        w.srv = TestServer::start(Options { port, ..Default::default() }).await;
        w.phase(Phase::Connected).await;
    }

    #[tokio::test]
    async fn invalid_save_leaves_tunnel_running() {
        let w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        let t = Tunnel { name: "".into(), ..w.store.get(&w.id).unwrap() };
        assert!(w.m.save(t, None).await.is_err());
        assert!(w.echoes(w.port).await);
        assert_eq!(w.srv.logins(), 1);
    }

    #[tokio::test]
    async fn save_stores_password_and_forget_removes_it() {
        let w = world(Options::default()).await;
        let t = w.store.get(&w.id).unwrap();
        assert!(w.m.save(t, Some("yeni".into())).await.unwrap().has_password);
        assert_eq!(w.secrets.get(&w.id).unwrap().as_deref(), Some("yeni"));
        assert!(w.state().is_none_or(|s| s.phase == Phase::Off), "kapalı tünel kaydedilince bağlanmaz");
        w.m.forget_password(&w.id).unwrap();
        assert!(!w.store.get(&w.id).unwrap().has_password);
        assert!(w.secrets.0.lock().unwrap().is_empty());
    }

    /// Parola yalnızca girildiği sunucu ve kullanıcı içindir
    #[tokio::test]
    async fn changing_server_or_user_forgets_password() {
        for change in [
            |t: &mut Tunnel| t.host = "localhost".into(),
            |t: &mut Tunnel| t.port = 2222,
            |t: &mut Tunnel| t.username = "veli".into(),
        ] {
            let w = ready(Options::default()).await;
            let mut t = w.store.get(&w.id).unwrap();
            change(&mut t);
            assert!(!w.m.save(t.clone(), None).await.unwrap().has_password);
            assert!(w.secrets.0.lock().unwrap().is_empty());
            t.host = "ssh.example.com".into();
            assert!(w.m.save(t, Some("yeni".into())).await.unwrap().has_password);
            assert_eq!(w.secrets.get(&w.id).unwrap().as_deref(), Some("yeni"));
        }
    }

    #[tokio::test]
    async fn start_auto_skips_unready_and_retries_unreachable() {
        let mut w = ready(Options::default()).await;
        let mut t = w.store.get(&w.id).unwrap();
        t.auto_start = true;
        w.store.save(t.clone()).unwrap();
        let unready = w.store.save(Tunnel { id: String::new(), ..t }).unwrap();

        let port = w.srv.port;
        let old = std::mem::replace(&mut w.srv, TestServer::start(Options::default()).await);
        old.stop().await;
        w.m.start_auto();
        w.phase(Phase::Reconnecting).await;
        w.srv = TestServer::start(Options { port, ..Default::default() }).await;
        w.phase(Phase::Connected).await;
        assert!(w.asked().is_empty());
        assert!(w.m.states().iter().all(|s| s.id != unready.id));
        assert!(w.ui.notices.lock().unwrap().is_empty(), "açılışta kopma bildirimi olmaz");
    }

    #[tokio::test]
    async fn disconnect_all_frees_ports() {
        let w = ready(Options::default()).await;
        w.m.connect(&w.id);
        w.phase(Phase::Connected).await;
        w.m.disconnect_all().await;
        assert!(is_free(w.port).await);
        assert_eq!(w.state().unwrap().phase, Phase::Off);
    }
}
