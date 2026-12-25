//! Tek bir SSH oturumu (russh) ve yerel port yönlendirmeleri.

use std::fmt;
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse as KbdResponse};
use russh::keys::{HashAlg, PublicKeyOrCertificate};
use russh::{Disconnect, MethodKind};
use serde::Serialize;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};

use crate::ssh_store::{Forward, Tunnel};

/// TCP bağlantısı ve el sıkışma için toplam süre
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Sunucunun bir kimlik doğrulama adımına cevap süresi (kullanıcının cevabı buna dahil değil)
const AUTH_TIMEOUT: Duration = Duration::from_secs(30);
const KEEPALIVE: Duration = Duration::from_secs(30);
const KEEPALIVE_MAX: usize = 4;
/// Yazma takılıysa (yükleme sırasında ağ gitti) russh keepalive sayamaz; bunu inactivity sınırı yakalar.
/// Sağlam bağlantıda keepalive cevapları geldiği için dolmaz.
const INACTIVITY: Duration = Duration::from_secs(150);
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const PORT_PROBE_TIMEOUT: Duration = Duration::from_millis(500);
/// accept() hata verirse (ör. dosya tanıtıcısı bitti) boşa dönmeyi önler
const ACCEPT_RETRY: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, PartialEq)]
pub enum SshError {
    /// TCP, zaman aşımı, el sıkışma ya da kopan bağlantı
    Unreachable(String),
    UnknownHostKey { fingerprint: String },
    HostKeyChanged { expected: String, actual: String },
    AuthRejected,
    /// Sunucu sadece SSH anahtarı gibi başka yöntemler kabul ediyor
    PasswordNotSupported,
    /// Sunucu ek soru sordu ama cevaplayacak kullanıcı yok
    InputRequired,
    Cancelled,
    NoPorts,
}

impl fmt::Display for SshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(e) => write!(f, "Sunucuya bağlanılamadı: {e}"),
            Self::UnknownHostKey { fingerprint } => write!(f, "Sunucu kimliği onaylanmamış: {fingerprint}"),
            Self::HostKeyChanged { expected, actual } => write!(
                f,
                "Sunucu kimliği değişmiş, bağlantı reddedildi. Kayıtlı: {expected} · Gelen: {actual}. \
                 Değişiklik beklenen bir şeyse tüneli düzenleyip sunucu kimliğini sıfırla."
            ),
            Self::AuthRejected => write!(f, "Kullanıcı adı ya da parola kabul edilmedi"),
            Self::PasswordNotSupported => {
                write!(f, "Sunucu parolayla girişe izin vermiyor. VPN Hub SSH anahtarını desteklemiyor.")
            }
            Self::InputRequired => write!(f, "Giriş gerekiyor"),
            Self::Cancelled => write!(f, "Vazgeçildi"),
            Self::NoPorts => write!(f, "Yerel portların hiçbiri açılamadı; başka bir program kullanıyor olabilir"),
        }
    }
}

impl From<russh::Error> for SshError {
    fn from(e: russh::Error) -> Self {
        Self::Unreachable(e.to_string())
    }
}

pub struct Question {
    pub text: String,
    pub secret: bool,
}

/// Sunucunun ek sorularını kullanıcıya iletir. None: kullanıcı vazgeçti.
pub trait Asker: Send + Sync {
    fn ask(&self, q: Question) -> Pin<Box<dyn Future<Output = Option<String>> + Send + '_>>;
}

// ---------- Oturum ----------

struct Client {
    expected: Option<String>,
    presented: Arc<Mutex<Option<String>>>,
    /// Oturum görevi bitince bununla birlikte düşer; Session::closed bunu bekler
    _alive: watch::Sender<()>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let fingerprint = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.fingerprint(HashAlg::Sha256),
            PublicKeyOrCertificate::Certificate(c) => c.public_key().fingerprint(HashAlg::Sha256),
        }
        .to_string();
        let ok = self.expected.as_ref() == Some(&fingerprint);
        *self.presented.lock().unwrap() = Some(fingerprint);
        Ok(ok)
    }
}

pub struct Session {
    handle: Arc<Handle<Client>>,
    alive: watch::Receiver<()>,
}

impl Session {
    /// Kayıtlı kimlik yoksa ya da uymuyorsa parola gönderilmeden hata döner.
    /// `asker` None ise (gözetimsiz bağlantı) ek sorular InputRequired olur.
    pub async fn open(t: &Tunnel, password: &str, asker: Option<&dyn Asker>) -> Result<Session, SshError> {
        let presented = Arc::new(Mutex::new(None));
        let (alive_tx, alive) = watch::channel(());
        let handler = Client { expected: t.host_key.clone(), presented: presented.clone(), _alive: alive_tx };
        let mut config = client::Config::default();
        config.keepalive_interval = Some(KEEPALIVE);
        config.keepalive_max = KEEPALIVE_MAX;
        config.inactivity_timeout = Some(INACTIVITY);
        config.nodelay = true;
        let connected = tokio::time::timeout(CONNECT_TIMEOUT, client::connect(Arc::new(config), (t.host.as_str(), t.port), handler))
            .await
            .map_err(|_| SshError::Unreachable("zaman aşımı".into()))?;
        let mut handle = match connected {
            Ok(h) => h,
            Err(e) => {
                let actual = presented.lock().unwrap().take();
                return Err(match (actual, t.host_key.clone()) {
                    (Some(fingerprint), None) => SshError::UnknownHostKey { fingerprint },
                    (Some(actual), Some(expected)) if actual != expected => SshError::HostKeyChanged { expected, actual },
                    _ => e.into(),
                });
            }
        };
        authenticate(&mut handle, &t.username, password, asker).await?;
        Ok(Session { handle: Arc::new(handle), alive })
    }

    /// Bağlantı kopunca döner
    pub async fn closed(&self) {
        wait_closed(self.alive.clone()).await
    }

    pub async fn disconnect(&self) {
        // Takılmış oturumun kuyruğu dolu olabilir; veda mesajı için beklenmez
        let bye = self.handle.disconnect(Disconnect::ByApplication, "", "");
        let _ = tokio::time::timeout(DISCONNECT_TIMEOUT, bye).await;
    }
}

async fn wait_closed(mut alive: watch::Receiver<()>) {
    while alive.changed().await.is_ok() {}
}

async fn reply<T>(step: impl Future<Output = Result<T, russh::Error>>) -> Result<T, SshError> {
    match tokio::time::timeout(AUTH_TIMEOUT, step).await {
        Ok(r) => r.map_err(Into::into),
        Err(_) => Err(SshError::Unreachable("sunucu kimlik doğrulamaya cevap vermedi".into())),
    }
}

async fn authenticate(
    handle: &mut Handle<Client>,
    user: &str,
    password: &str,
    asker: Option<&dyn Asker>,
) -> Result<(), SshError> {
    // Boş deneme sunucunun kabul ettiği yöntemleri öğretir; başarısız giriş sayılmaz
    match reply(handle.authenticate_none(user)).await? {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure { remaining_methods: m, .. } => {
            if !m.contains(&MethodKind::Password) && !m.contains(&MethodKind::KeyboardInteractive) {
                return Err(SshError::PasswordNotSupported);
            }
        }
    }

    // Parola kabul edilip ikinci adım istendiyse ilk soru artık parola değildir
    let password_accepted = match reply(handle.authenticate_password(user, password)).await? {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure { remaining_methods, partial_success } => {
            if !remaining_methods.contains(&MethodKind::KeyboardInteractive) {
                return Err(SshError::AuthRejected);
            }
            partial_success
        }
    };

    let mut unused_password = (!password_accepted).then_some(password);
    let mut password_question: Option<String> = None;
    let mut step = reply(handle.authenticate_keyboard_interactive_start(user, None::<String>)).await?;
    loop {
        let prompts = match step {
            KbdResponse::Success => return Ok(()),
            KbdResponse::Failure { .. } => return Err(SshError::AuthRejected),
            KbdResponse::InfoRequest { prompts, .. } => prompts,
        };
        let mut answers = Vec::with_capacity(prompts.len());
        let single_hidden = prompts.len() == 1 && !prompts[0].echo;
        for p in prompts {
            // Aynı parola sorusu yeniden geldiyse parola yanlıştı
            if password_question.as_ref() == Some(&p.prompt) {
                return Err(SshError::AuthRejected);
            }
            if single_hidden {
                if let Some(pw) = unused_password.take() {
                    password_question = Some(p.prompt);
                    answers.push(pw.to_string());
                    continue;
                }
            }
            let asker = asker.ok_or(SshError::InputRequired)?;
            let q = Question { text: p.prompt.trim().to_string(), secret: !p.echo };
            answers.push(asker.ask(q).await.ok_or(SshError::Cancelled)?);
        }
        step = reply(handle.authenticate_keyboard_interactive_respond(answers)).await?;
    }
}

// ---------- Yerel portlar ----------

const PORT_BUSY: &str = "port kullanımda";

#[derive(Clone, Serialize, PartialEq, Debug)]
pub struct ForwardStatus {
    pub local_port: u16,
    pub error: Option<String>,
}

#[derive(Clone)]
struct Link {
    handle: Arc<Handle<Client>>,
    alive: watch::Receiver<()>,
}

/// Yerel dinleyiciler oturumdan uzun yaşar: yeniden bağlanırken portlar başkasına kaptırılmaz.
pub struct Listeners {
    status: Vec<ForwardStatus>,
    #[cfg_attr(not(test), allow(dead_code))]
    addrs: Vec<SocketAddr>,
    link: watch::Sender<Option<Link>>,
    tasks: Vec<JoinHandle<()>>,
}

impl Listeners {
    pub async fn bind(forwards: &[Forward]) -> Result<Listeners, SshError> {
        let (link, _) = watch::channel(None);
        let mut out = Listeners { status: Vec::new(), addrs: Vec::new(), link, tasks: Vec::new() };
        for f in forwards {
            if someone_listens(f.local_port).await {
                out.status.push(ForwardStatus { local_port: f.local_port, error: Some(PORT_BUSY.into()) });
                continue;
            }
            let error = match TcpListener::bind((Ipv4Addr::LOCALHOST, f.local_port)).await {
                Ok(l) => {
                    out.addrs.extend(l.local_addr().ok());
                    out.tasks.push(tokio::spawn(accept_loop(l, f.clone(), out.link.subscribe())));
                    None
                }
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => Some(PORT_BUSY.to_string()),
                Err(e) => Some(format!("port açılamadı: {e}")),
            };
            out.status.push(ForwardStatus { local_port: f.local_port, error });
        }
        if out.tasks.is_empty() {
            return Err(SshError::NoPorts);
        }
        Ok(out)
    }

    pub fn status(&self) -> Vec<ForwardStatus> {
        self.status.clone()
    }

    #[cfg(test)]
    pub fn addrs(&self) -> &[SocketAddr] {
        &self.addrs
    }

    /// None: oturum yok, gelen bağlantılar hemen kapatılır
    pub fn attach(&self, s: Option<&Session>) {
        self.link.send_replace(s.map(|s| Link { handle: s.handle.clone(), alive: s.alive.clone() }));
    }

    /// Portlar gerçekten boşalınca döner
    pub async fn close(mut self) {
        for t in std::mem::take(&mut self.tasks) {
            t.abort();
            let _ = t.await;
        }
    }
}

impl Drop for Listeners {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// macOS, 0.0.0.0'ı dinleyen bir program varken 127.0.0.1'e bağlanmaya izin verir; o zaman tünel
/// programın trafiğini sessizce üzerine alırdı.
async fn someone_listens(port: u16) -> bool {
    let connect = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
    match tokio::time::timeout(PORT_PROBE_TIMEOUT, connect).await {
        // Kaynak port hedefle aynı seçilirse TCP kendine bağlanır: dinleyen yok demektir
        Ok(Ok(s)) => s.local_addr().ok() != s.peer_addr().ok(),
        _ => false,
    }
}

async fn accept_loop(listener: TcpListener, f: Forward, link: watch::Receiver<Option<Link>>) {
    // Görev iptal edilince açık bağlantılar da JoinSet ile birlikte kapanır
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((socket, _)) => {
                    let link = link.borrow().clone();
                    if let Some(link) = link {
                        connections.spawn(relay(socket, f.clone(), link));
                    }
                }
                Err(_) => tokio::time::sleep(ACCEPT_RETRY).await,
            },
            Some(_) = connections.join_next() => {}
        }
    }
}

async fn relay(mut socket: TcpStream, f: Forward, link: Link) {
    let _ = socket.set_nodelay(true);
    let copy = async {
        let origin = socket.peer_addr().map(|a| a.port()).unwrap_or(0);
        let open = link.handle.channel_open_direct_tcpip(f.remote_host, f.remote_port.into(), "127.0.0.1", origin.into());
        if let Ok(channel) = open.await {
            let _ = tokio::io::copy_bidirectional(&mut socket, &mut channel.into_stream()).await;
        }
    };
    tokio::select! {
        _ = copy => {}
        _ = wait_closed(link.alive) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh_test_server::{echo_server, free_port, freezable_proxy, reply_after_eof, Options, TestServer, PASSWORD};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct Answers {
        reply: Option<&'static str>,
        asked: AtomicUsize,
    }
    impl Answers {
        fn new(reply: Option<&'static str>) -> Self {
            Self { reply, asked: AtomicUsize::new(0) }
        }
    }
    impl Asker for Answers {
        fn ask(&self, _q: Question) -> Pin<Box<dyn Future<Output = Option<String>> + Send + '_>> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { self.reply.map(String::from) })
        }
    }

    fn forward(local_port: u16, remote_port: u16) -> Forward {
        Forward { label: String::new(), local_port, remote_host: "127.0.0.1".into(), remote_port }
    }

    fn tunnel(server: &TestServer, forwards: Vec<Forward>) -> Tunnel {
        Tunnel {
            id: "t".into(),
            name: "Test".into(),
            host: "127.0.0.1".into(),
            port: server.port,
            username: "ali".into(),
            forwards,
            host_key: Some(server.fingerprint.clone()),
            has_password: true,
            auto_start: false,
            auto_reconnect: true,
        }
    }

    /// Oturumu açar, portları bağlar
    async fn up(server: &TestServer, forwards: Vec<Forward>) -> (Session, Listeners) {
        let t = tunnel(server, forwards);
        let l = Listeners::bind(&t.forwards).await.unwrap();
        let s = Session::open(&t, PASSWORD, None).await.unwrap();
        l.attach(Some(&s));
        (s, l)
    }

    async fn round_trip(port: u16, data: &[u8]) -> Vec<u8> {
        let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (mut r, mut w) = c.split();
        let mut out = vec![0; data.len()];
        let (a, b) = tokio::join!(w.write_all(data), r.read_exact(&mut out));
        a.unwrap();
        b.unwrap();
        out
    }

    #[tokio::test]
    async fn unknown_key_is_reported_before_password() {
        let srv = TestServer::start(Options::default()).await;
        let t = Tunnel { host_key: None, ..tunnel(&srv, vec![]) };
        match Session::open(&t, PASSWORD, None).await.err() {
            Some(SshError::UnknownHostKey { fingerprint }) => assert_eq!(fingerprint, srv.fingerprint),
            e => panic!("{e:?}"),
        }
        assert_eq!(srv.password_attempts(), 0);
    }

    #[tokio::test]
    async fn changed_key_is_rejected_before_password() {
        let srv = TestServer::start(Options::default()).await;
        let t = Tunnel { host_key: Some("SHA256:eski".into()), ..tunnel(&srv, vec![]) };
        match Session::open(&t, PASSWORD, None).await.err() {
            Some(SshError::HostKeyChanged { expected, actual }) => {
                assert_eq!((expected.as_str(), actual), ("SHA256:eski", srv.fingerprint.clone()))
            }
            e => panic!("{e:?}"),
        }
        assert_eq!(srv.password_attempts(), 0);
    }

    #[tokio::test]
    async fn wrong_password() {
        let srv = TestServer::start(Options::default()).await;
        let e = Session::open(&tunnel(&srv, vec![]), "yanlis-gizli", None).await.err().unwrap();
        assert!(matches!(e, SshError::AuthRejected), "{e:?}");
        assert!(!format!("{e} {e:?}").contains("yanlis-gizli"));
    }

    #[tokio::test]
    async fn keyboard_interactive_uses_password() {
        let srv = TestServer::start(Options { keyboard_only: true, ..Default::default() }).await;
        let asker = Answers::new(None);
        Session::open(&tunnel(&srv, vec![]), PASSWORD, Some(&asker)).await.unwrap();
        assert_eq!(asker.asked.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn extra_question() {
        let opts = Options { keyboard_only: true, extra: Some(("Kod: ", "123456")), ..Default::default() };
        let srv = TestServer::start(opts).await;
        let t = tunnel(&srv, vec![]);
        let without = Session::open(&t, PASSWORD, None).await.err();
        assert!(matches!(without, Some(SshError::InputRequired)), "{without:?}");
        let dismissed = Session::open(&t, PASSWORD, Some(&Answers::new(None))).await.err();
        assert!(matches!(dismissed, Some(SshError::Cancelled)), "{dismissed:?}");
        Session::open(&t, PASSWORD, Some(&Answers::new(Some("123456")))).await.unwrap();
    }

    #[tokio::test]
    async fn forwards_data_both_ways() {
        let srv = TestServer::start(Options::default()).await;
        let port = free_port();
        let _up = up(&srv, vec![forward(port, echo_server().await)]).await;
        let data: Vec<u8> = (0..1024 * 1024).map(|i| (i % 251) as u8).collect();
        assert!(round_trip(port, &data).await == data);
    }

    #[tokio::test]
    async fn half_close_delivers_rest_of_response() {
        let srv = TestServer::start(Options::default()).await;
        let reply: Vec<u8> = (0..64 * 1024).map(|i| (i % 249) as u8).collect();
        let port = free_port();
        let _up = up(&srv, vec![forward(port, reply_after_eof(reply.clone()).await)]).await;
        let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        c.write_all(b"istek").await.unwrap();
        c.shutdown().await.unwrap();
        let mut got = Vec::new();
        c.read_to_end(&mut got).await.unwrap();
        assert!(got == reply, "{} bayt geldi", got.len());
    }

    #[tokio::test]
    async fn refused_target_closes_only_that_connection() {
        let srv = TestServer::start(Options::default()).await;
        let (dead, live) = (free_port(), free_port());
        let _up = up(&srv, vec![forward(dead, free_port()), forward(live, echo_server().await)]).await;
        let mut c = TcpStream::connect(("127.0.0.1", dead)).await.unwrap();
        let read = tokio::time::timeout(Duration::from_secs(5), c.read(&mut [0; 8])).await.unwrap();
        assert!(matches!(read, Ok(0) | Err(_)));
        assert_eq!(round_trip(live, b"merhaba").await, b"merhaba");
    }

    #[tokio::test]
    async fn busy_port_marks_only_that_forward() {
        let srv = TestServer::start(Options::default()).await;
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let busy = taken.local_addr().unwrap().port();
        let ok = free_port();
        let echo = echo_server().await;
        let (_s, l) = up(&srv, vec![forward(busy, echo), forward(ok, echo)]).await;
        let st = l.status();
        assert_eq!((st[0].local_port, st[0].error.is_some()), (busy, true));
        assert_eq!((st[1].local_port, st[1].error.is_some()), (ok, false));
        assert_eq!(round_trip(ok, b"x").await, b"x");
    }

    #[tokio::test]
    async fn all_ports_busy() {
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let e = Listeners::bind(&[forward(taken.local_addr().unwrap().port(), 1)]).await.err();
        assert!(matches!(e, Some(SshError::NoPorts)), "{e:?}");
    }

    #[tokio::test]
    async fn listens_on_loopback_only() {
        let l = Listeners::bind(&[forward(free_port(), 1)]).await.unwrap();
        assert!(!l.addrs().is_empty());
        assert!(l.addrs().iter().all(|a| a.ip() == std::net::Ipv4Addr::LOCALHOST));
    }

    #[tokio::test]
    async fn closes_connections_without_a_session_and_frees_ports() {
        let port = free_port();
        let l = Listeners::bind(&[forward(port, 1)]).await.unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let read = tokio::time::timeout(Duration::from_secs(5), c.read(&mut [0; 8])).await.unwrap();
        assert!(matches!(read, Ok(0) | Err(_)));
        l.close().await;
        TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn unreachable_server_times_out() {
        let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut t = tunnel(&TestServer::start(Options::default()).await, vec![]);
        t.port = silent.local_addr().unwrap().port();
        let began = tokio::time::Instant::now();
        let e = Session::open(&t, PASSWORD, None).await.err();
        assert!(matches!(e, Some(SshError::Unreachable(_))), "{e:?}");
        assert_eq!(began.elapsed().as_secs(), 15);
    }

    #[tokio::test]
    async fn closed_resolves_when_server_drops() {
        let srv = TestServer::start(Options::default()).await;
        let s = Session::open(&tunnel(&srv, vec![]), PASSWORD, None).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(200), s.closed()).await.is_err());
        srv.drop_connections();
        tokio::time::timeout(Duration::from_secs(2), s.closed()).await.unwrap();
    }

    /// Yükleme sürerken ağ giderse russh'ın yazması takılır ve keepalive işlemez
    #[tokio::test]
    async fn frozen_upload_is_noticed_and_disconnect_does_not_hang() {
        let srv = TestServer::start(Options::default()).await;
        let (proxy, frozen) = freezable_proxy(srv.port).await;
        let port = free_port();
        let mut t = tunnel(&srv, vec![forward(port, echo_server().await)]);
        t.port = proxy;
        let l = Listeners::bind(&t.forwards).await.unwrap();
        let s = Session::open(&t, PASSWORD, None).await.unwrap();
        l.attach(Some(&s));
        let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        c.write_all(b"x").await.unwrap();
        c.read_exact(&mut [0]).await.unwrap();

        frozen.store(true, Ordering::SeqCst);
        let chunk = vec![7; 64 * 1024];
        while tokio::time::timeout(Duration::from_millis(500), c.write_all(&chunk)).await.is_ok() {}
        let mut waiting = Vec::new();
        for _ in 0..20 {
            waiting.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;

        tokio::time::pause();
        tokio::time::timeout(Duration::from_secs(5), s.disconnect()).await.expect("kesme takıldı");
        tokio::time::timeout(Duration::from_secs(200), s.closed()).await.expect("kopma fark edilmedi");
    }

    #[tokio::test]
    async fn port_taken_on_all_interfaces_is_busy() {
        let taken = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let e = Listeners::bind(&[forward(taken.local_addr().unwrap().port(), 1)]).await.err();
        assert!(matches!(e, Some(SshError::NoPorts)), "{e:?}");
    }

    #[tokio::test]
    async fn key_only_server_is_not_a_wrong_password() {
        let srv = TestServer::start(Options { key_only: true, ..Default::default() }).await;
        let e = Session::open(&tunnel(&srv, vec![]), PASSWORD, None).await.err();
        assert!(matches!(e, Some(SshError::PasswordNotSupported)), "{e:?}");
        assert_eq!(srv.password_attempts(), 0);
    }
}
