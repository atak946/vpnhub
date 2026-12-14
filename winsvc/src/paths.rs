//! Kurulum klasörü yolları. Hepsi servis exe'sinin klasöründen hesaplanır
//! (Program Files altında, kullanıcı yazamaz); başka bir yer kullanılmaz.

use std::path::PathBuf;

pub const APP_EXE: &str = "vpnhub.exe";
const OPENCONNECT_DIR: &str = "openconnect";
const STATE_DIR: &str = "state";

pub fn install_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("servis yolu alınamadı: {e}"))?;
    exe.parent().map(PathBuf::from).ok_or_else(|| "servis klasörü bulunamadı".into())
}

pub fn openconnect_dir() -> Result<PathBuf, String> {
    Ok(install_dir()?.join(OPENCONNECT_DIR))
}

pub fn openconnect_exe() -> Result<PathBuf, String> {
    Ok(openconnect_dir()?.join("openconnect.exe"))
}

/// OpenVPN 3 istemcisi (wintun.dll ile aynı klasörde; onu oradan yükler)
pub fn ovpn_exe() -> Result<PathBuf, String> {
    Ok(openconnect_dir()?.join("vpnhub-ovpn.exe"))
}

pub fn vpnc_script() -> Result<PathBuf, String> {
    Ok(openconnect_dir()?.join("vpnc-script-win.js"))
}

pub fn app_exe() -> Result<PathBuf, String> {
    Ok(install_dir()?.join(APP_EXE))
}

/// Wrapper'ın bağlantı ortamını sakladığı yer (zorla kapatmada temizlik için).
/// Program Files altında: kullanıcı okuyabilir ama yazamaz; içinde gizli bilgi yok.
pub fn state_dir() -> Result<PathBuf, String> {
    Ok(install_dir()?.join(STATE_DIR))
}

/// %SystemRoot%\System32 (mutlak; PATH aramasına güvenilmez)
pub fn system32() -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32")
}

pub fn cscript() -> PathBuf {
    system32().join("cscript.exe")
}

pub fn powershell() -> PathBuf {
    system32().join(r"WindowsPowerShell\v1.0\powershell.exe")
}
