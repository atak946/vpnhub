//! Testler için süreç içi SSH sunucusu: parola, keyboard-interactive ve direct-tcpip.

use std::borrow::Cow;
use std::net::Shutdown;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::keys::{HashAlg, PrivateKey};
use russh::server::{self, Auth, Msg, Response, Session};
use russh::{Channel, ChannelOpenFailure, MethodKind, MethodSet};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};

pub const PASSWORD: &str = "dogru-parola";

#[derive(Clone)]
pub struct Options {
    /// Sunucu anahtarının tohumu: aynı değer aynı kimlik
    pub key_seed: u8,
    /// 0: boş bir port seçilir
    pub port: u16,
    pub keyboard_only: bool,
    /// Parolayla giriş kapalı, sadece SSH anahtarı
    pub key_only: bool,
    /// Paroladan sonra sorulan soru ve beklenen cevap (keyboard-interactive)
    pub extra: Option<(&'static str, &'static str)>,
}

impl Default for Options {
    fn default() -> Self {
        Self { key_seed: 1, port: 0, keyboard_only: false, key_only: false, extra: None }
    }
}

#[derive(Default)]
struct Shared {
    attempts: AtomicUsize,
    logins: AtomicUsize,
    sockets: Mutex<Vec<std::net::TcpStream>>,
}

pub struct TestServer {
    pub port: u16,
    pub fingerprint: String,
    shared: Arc<Shared>,
    accept: tokio::task::JoinHandle<()>,
}

impl TestServer {
    pub async fn start(opts: Options) -> Self {
        let key = PrivateKey::from(Ed25519Keypair::from_seed(&[opts.key_seed; 32]));
        let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        let mut methods = MethodSet::empty();
        methods.push(MethodKind::KeyboardInteractive);
        if !opts.keyboard_only {
            methods.push(MethodKind::Password);
        }
        if opts.key_only {
            methods = MethodSet::empty();
            methods.push(MethodKind::PublicKey);
        }
        let mut config = server::Config::default();
        config.keys = vec![key];
        config.methods = methods;
        config.auth_rejection_time = std::time::Duration::ZERO;
        let config = Arc::new(config);
        let listener = TcpListener::bind(("127.0.0.1", opts.port)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Shared::default());
        let state = shared.clone();
        let accept = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let socket = socket.into_std().unwrap();
                state.sockets.lock().unwrap().push(socket.try_clone().unwrap());
                let socket = TcpStream::from_std(socket).unwrap();
                let handler = Conn { opts: opts.clone(), shared: state.clone(), password_ok: false };
                let config = config.clone();
                tokio::spawn(async move {
                    if let Ok(session) = server::run_stream(config, socket, handler).await {
                        let _ = session.await;
                    }
                });
            }
        });
        Self { port, fingerprint, shared, accept }
    }

    pub fn password_attempts(&self) -> usize {
        self.shared.attempts.load(Ordering::SeqCst)
    }

    pub fn logins(&self) -> usize {
        self.shared.logins.load(Ordering::SeqCst)
    }

    /// Ağ kopması gibi: SSH kapanış mesajı gönderilmez
    pub fn drop_connections(&self) {
        for s in self.shared.sockets.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    pub async fn stop(mut self) {
        self.accept.abort();
        let _ = (&mut self.accept).await;
        self.drop_connections();
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.accept.abort();
        self.drop_connections();
    }
}

struct Conn {
    opts: Options,
    shared: Arc<Shared>,
    password_ok: bool,
}

impl Conn {
    fn check(&self, password: &str) -> bool {
        self.shared.attempts.fetch_add(1, Ordering::SeqCst);
        password == PASSWORD
    }

    fn accept(&self) -> Auth {
        self.shared.logins.fetch_add(1, Ordering::SeqCst);
        Auth::Accept
    }

    fn question(text: &'static str) -> Auth {
        Auth::Partial { name: "".into(), instructions: "".into(), prompts: Cow::Owned(vec![(text.into(), false)]) }
    }
}

impl server::Handler for Conn {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        // Ek soru soran sunucuda düz parola tek başına yetmez
        Ok(if self.check(password) && self.opts.extra.is_none() { self.accept() } else { Auth::reject() })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _user: &str,
        _submethods: &str,
        response: Option<Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Some(mut response) = response else { return Ok(Self::question("Password: ")) };
        let answer = response.next().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        if !self.password_ok {
            if !self.check(&answer) {
                return Ok(Auth::reject());
            }
            self.password_ok = true;
            return Ok(match self.opts.extra {
                Some((q, _)) => Self::question(q),
                None => self.accept(),
            });
        }
        let expected = self.opts.extra.map(|(_, a)| a).unwrap_or_default();
        Ok(if answer == expected { self.accept() } else { Auth::reject() })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _origin: &str,
        _origin_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        match TcpStream::connect((host, port as u16)).await {
            Ok(mut target) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let _ = tokio::io::copy_bidirectional(&mut channel.into_stream(), &mut target).await;
                });
            }
            Err(_) => reply.reject(ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}

/// Aldığını geri gönderen TCP sunucusu; portunu döner
pub async fn echo_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

/// İstemci yazmayı bitirince (EOF) `reply` gönderip kapatan sunucu
pub async fn reply_after_eof(reply: Vec<u8>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let reply = reply.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let _ = s.read_to_end(&mut request).await;
                let _ = s.write_all(&reply).await;
            });
        }
    });
    port
}

/// Hedefin önünde duran, istenince veri taşımayı bırakan ağ: bağlantı açık kalır ama hiçbir şey geçmez
pub async fn freezable_proxy(target: u16) -> (u16, Arc<AtomicBool>) {
    let frozen = Arc::new(AtomicBool::new(false));
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    // Küçük tampon: donunca gönderen taraf hemen dolsun
    socket.set_recv_buffer_size(8 * 1024).unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let l = socket.listen(8).unwrap();
    let port = l.local_addr().unwrap().port();
    let state = frozen.clone();
    tokio::spawn(async move {
        while let Ok((a, _)) = l.accept().await {
            let b = TcpStream::connect(("127.0.0.1", target)).await.unwrap();
            let ((ar, aw), (br, bw)) = (a.into_split(), b.into_split());
            tokio::spawn(pump(ar, bw, state.clone()));
            tokio::spawn(pump(br, aw, state.clone()));
        }
    });
    (port, frozen)
}

async fn pump(mut from: OwnedReadHalf, mut to: OwnedWriteHalf, frozen: Arc<AtomicBool>) {
    let mut buf = [0; 4096];
    while let Ok(n) = from.read(&mut buf).await {
        if frozen.load(Ordering::SeqCst) {
            // Soketler açık kalsın
            std::future::pending::<()>().await;
        }
        if n == 0 || to.write_all(&buf[..n]).await.is_err() {
            break;
        }
    }
}

/// Şu an kimsenin dinlemediği bir port
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}
