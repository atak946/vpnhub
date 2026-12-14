//! VPN Hub Windows tünel servisi.
//!
//! LocalSystem olarak çalışır ve openconnect.exe'yi ya da OpenVPN profilleri için
//! vpnhub-ovpn.exe'yi (OpenVPN 3 çekirdeği; ikisi de wintun ile) yönetir. Kimlik doğrulama
//! burada yapılmaz: uygulama kullanıcı yetkisinde `openconnect --authenticate` ile cookie alır,
//! servis sadece o cookie ile tüneli kurar. Uygulamayla `\\.\pipe\vpnhub-tunnel` üzerinden
//! satır başına bir JSON ile konuşur; sadece kurulum klasöründeki `vpnhub.exe` kabul edilir.
//!
//! Komutlar: `install`, `uninstall`, `run` (SCM), `vpnc-wrapper` (openconnect --script).

#[cfg(windows)]
mod acl;
#[cfg(windows)]
mod ovpn;
#[cfg(windows)]
mod paths;
#[cfg(windows)]
mod pipe_server;
#[cfg(windows)]
mod service;
#[cfg(windows)]
mod tunnel;
#[cfg(windows)]
mod wrapper;

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let code = match args.get(1).map(String::as_str) {
        Some("install") => report(service::install()),
        Some("uninstall") => report(service::uninstall()),
        Some("run") => report(service::run_dispatcher()),
        Some("vpnc-wrapper") => wrapper::run(),
        // openconnect --script değerini tek bir program yolu olarak çalıştırırsa argüman gelmez;
        // vpnc-script ortamı ("reason") varsa wrapper modundayız demektir.
        None if std::env::var_os("reason").is_some() => wrapper::run(),
        _ => {
            eprintln!("kullanım: vpnhub-service.exe install | uninstall | run | vpnc-wrapper");
            2
        }
    };
    std::process::exit(code);
}

#[cfg(windows)]
fn report(r: Result<(), String>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("vpnhub-service sadece Windows'ta çalışır");
    std::process::exit(1);
}
