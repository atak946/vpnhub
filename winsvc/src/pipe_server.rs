//! `\\.\pipe\vpnhub-tunnel` sunucusu.
//!
//! - DACL: SYSTEM ve Administrators tam, Interactive Users okuma/yazma; başka kimse.
//! - İlk örnek FILE_FLAG_FIRST_PIPE_INSTANCE ile açılır (başka bir süreç adı önceden kapamasın).
//! - Uzak istemciler reddedilir (PIPE_REJECT_REMOTE_CLIENTS).
//! - Her bağlantıda istemci süreci, kurulum klasöründeki `vpnhub.exe` değilse reddedilir.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::thread;
use std::time::Duration;

use vpnhub_proto::pipe::{Request, Response, PIPE_NAME, PROTO_VERSION};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{FlushFileBuffers, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::paths;
use crate::tunnel::{self, Shared};

/// D:P = korumalı DACL (miras alma yok); SY/BA tam erişim, IU (Interactive) okuma+yazma
const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)";
const BUFFER_SIZE: u32 = 64 * 1024;
const MAX_REQUEST_LEN: usize = 64 * 1024;
const READ_TIMEOUT_HINT: Duration = Duration::from_secs(30);
const CREATE_RETRY_DELAY: Duration = Duration::from_millis(500);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// SDDL'den güvenlik tanımlayıcısı; süreç boyunca yaşar (her pipe örneğinde kullanılır)
struct Security {
    sd: PSECURITY_DESCRIPTOR,
}

impl Security {
    fn new() -> Result<Self, String> {
        let sddl = wide(PIPE_SDDL);
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: sddl NUL sonlu; sd LocalFree ile Drop'ta bırakılır.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut())
        };
        if ok == 0 {
            // SAFETY: GetLastError yan etkisiz.
            return Err(format!("pipe güvenlik tanımı oluşturulamadı ({})", unsafe { GetLastError() }));
        }
        Ok(Self { sd })
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.sd,
            bInheritHandle: 0,
        }
    }
}

impl Drop for Security {
    fn drop(&mut self) {
        // SAFETY: sd ConvertStringSecurityDescriptorToSecurityDescriptorW'dan geldi.
        unsafe { LocalFree(self.sd as _) };
    }
}

fn create_instance(sec: &Security, first: bool) -> Result<HANDLE, String> {
    let name = wide(PIPE_NAME);
    let attrs = sec.attributes();
    let open_mode = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    // SAFETY: name NUL sonlu, attrs geçerli bir güvenlik tanımına işaret ediyor.
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER_SIZE,
            BUFFER_SIZE,
            READ_TIMEOUT_HINT.as_millis() as u32,
            &attrs,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        // SAFETY: GetLastError yan etkisiz.
        return Err(format!("pipe oluşturulamadı ({})", unsafe { GetLastError() }));
    }
    Ok(h)
}

/// İstemci sürecinin tam yolu
fn client_image(pipe: HANDLE) -> Option<PathBuf> {
    let mut pid: u32 = 0;
    // SAFETY: pipe bağlı bir pipe tanıtıcısı.
    if unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) } == 0 {
        return None;
    }
    // SAFETY: sadece sorgu hakkıyla açılır, aşağıda kapatılır.
    let proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if proc.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: buf len kadar; len gerçek uzunlukla güncellenir.
    let ok = unsafe { QueryFullProcessImageNameW(proc, 0, buf.as_mut_ptr(), &mut len) };
    // SAFETY: proc OpenProcess'ten geldi.
    unsafe { CloseHandle(proc) };
    (ok != 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize])))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => {
            let lower = |p: &Path| p.as_os_str().encode_wide().map(|c| if c < 128 { (c as u8).to_ascii_lowercase() as u16 } else { c }).collect::<Vec<_>>();
            lower(&x) == lower(&y)
        }
        _ => false,
    }
}

fn verify_client(pipe: HANDLE) -> Result<(), String> {
    let expected = paths::app_exe()?;
    let actual = client_image(pipe).ok_or("istemci süreci belirlenemedi")?;
    if same_file(&actual, &expected) {
        Ok(())
    } else {
        Err(format!("tanınmayan istemci: {}", actual.display()))
    }
}

fn handle(shared: &Shared, req: Request) -> Response {
    match req {
        Request::Ping => Response::Pong { version: PROTO_VERSION },
        Request::Status => Response::Status(tunnel::status_of(&shared.lock().unwrap())),
        Request::Connect(p) => match tunnel::connect(shared, p) {
            Ok(()) => Response::Ok,
            Err(message) => Response::Error { message },
        },
        Request::Disconnect => {
            tunnel::disconnect(shared);
            Response::Ok
        }
        Request::Logs { since } => Response::Logs { lines: tunnel::logs_since(&shared.lock().unwrap(), since) },
    }
}

fn write_line(w: &mut File, resp: &Response) -> bool {
    let mut out = serde_json::to_string(resp).unwrap_or_else(|_| "{\"kind\":\"error\",\"message\":\"serialize\"}".into());
    out.push('\n');
    w.write_all(out.as_bytes()).is_ok()
}

fn serve(pipe: HANDLE, shared: Shared) {
    // SAFETY: pipe bu thread'e ait; File düşünce kapanır.
    let file = File::from(unsafe { OwnedHandle::from_raw_handle(pipe as _) });
    if let Err(e) = verify_client(pipe) {
        let mut inner = shared.lock().unwrap();
        tunnel::push_log(&mut inner, format!("== istemci reddedildi: {e}"));
        drop(inner);
        let mut w = file;
        let _ = write_line(&mut w, &Response::Error { message: format!("Tünel servisi bu uygulamayı tanımadı: {e}") });
        // SAFETY: pipe hâlâ açık (file sahibi).
        unsafe {
            FlushFileBuffers(pipe);
            DisconnectNamedPipe(pipe);
        }
        return;
    }
    let Ok(mut writer) = file.try_clone() else { return };
    let reader = BufReader::new(file);
    for line in reader.lines().map_while(Result::ok) {
        if line.len() > MAX_REQUEST_LEN {
            break;
        }
        let resp = match serde_json::from_str::<Request>(&line) {
            Ok(req) => handle(&shared, req),
            Err(e) => Response::Error { message: format!("Geçersiz istek: {e}") },
        };
        if !write_line(&mut writer, &resp) {
            break;
        }
    }
    // SAFETY: pipe hâlâ açık (writer sahibi).
    unsafe {
        FlushFileBuffers(pipe);
        DisconnectNamedPipe(pipe);
    }
}

/// Bağlantıları kabul eder; her istemci kendi thread'inde. stop() true dönünce çıkar.
pub fn run(shared: Shared, stop: impl Fn() -> bool) -> Result<(), String> {
    let sec = Security::new()?;
    let mut first = true;
    while !stop() {
        let pipe = match create_instance(&sec, first) {
            Ok(h) => h,
            Err(e) if first => return Err(e),
            Err(_) => {
                thread::sleep(CREATE_RETRY_DELAY);
                continue;
            }
        };
        first = false;
        // SAFETY: pipe geçerli; senkron bağlantı bekleme.
        let connected = unsafe { ConnectNamedPipe(pipe, null_mut()) } != 0
            // SAFETY: GetLastError yan etkisiz.
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if !connected || stop() {
            // SAFETY: pipe CreateNamedPipeW'dan geldi.
            unsafe { CloseHandle(pipe) };
            continue;
        }
        let shared = shared.clone();
        let pipe_addr = pipe as usize; // HANDLE Send değil; thread'e adres olarak geçer
        thread::spawn(move || serve(pipe_addr as HANDLE, shared));
    }
    Ok(())
}

/// Servis durdurulurken ConnectNamedPipe'ta bekleyen döngüyü uyandırır
pub fn wake() {
    let _ = std::fs::OpenOptions::new().read(true).write(true).open(PIPE_NAME);
}
