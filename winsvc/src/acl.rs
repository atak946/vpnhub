//! openconnect klasörünün sadece yöneticiler tarafından değiştirilebildiğini doğrular.
//!
//! Servis LocalSystem olarak openconnect.exe'yi, aynı klasördeki DLL'leri ve vpnc-script'i
//! çalıştırır. Bunlardan biri (ya da klasörün kendisi: yeni DLL bırakılabilir) sıradan
//! kullanıcılara yazma veriyorsa, kullanıcı hesabındaki bir kod SYSTEM yetkisi alabilirdi.
//! Program Files bunu varsayılan olarak engeller; yine de her bağlantıda kontrol edilir.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSidToSidW, GetEffectiveRightsFromAclW, GetNamedSecurityInfoW, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT,
    TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
};
use windows_sys::Win32::Security::{ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_APPEND_DATA, FILE_WRITE_DATA, WRITE_DAC, WRITE_OWNER};

/// Everyone, Authenticated Users, Interactive, Users
const UNPRIVILEGED_SIDS: &[&str] = &["S-1-1-0", "S-1-5-11", "S-1-5-4", "S-1-5-32-545"];
/// Dosyada: içerik değiştirme; klasörde FILE_WRITE_DATA = dosya ekleme, FILE_APPEND_DATA = klasör ekleme
const WRITE_RIGHTS: u32 = FILE_WRITE_DATA | FILE_APPEND_DATA | WRITE_DAC | WRITE_OWNER | DELETE;

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

/// Yolun DACL'i sıradan kullanıcılara yazma veriyor mu
fn writable_by_users(path: &Path) -> Result<bool, String> {
    let name = wide(path);
    let mut dacl: *mut ACL = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: name NUL sonlu; çıktı işaretçileri geçerli. sd LocalFree ile bırakılır.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut sd,
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(format!("{}: güvenlik bilgisi okunamadı ({rc})", path.display()));
    }
    // DACL yoksa herkes tam erişimli demektir
    let result = if dacl.is_null() { Ok(true) } else { check_sids(dacl) };
    // SAFETY: sd GetNamedSecurityInfoW'dan geldi.
    unsafe { LocalFree(sd as _) };
    result
}

fn check_sids(dacl: *mut ACL) -> Result<bool, String> {
    for sid_str in UNPRIVILEGED_SIDS {
        let sid_w: Vec<u16> = sid_str.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sid: PSID = null_mut();
        // SAFETY: sid_w NUL sonlu; sid LocalFree ile bırakılır.
        if unsafe { ConvertStringSidToSidW(sid_w.as_ptr(), &mut sid) } == 0 {
            return Err(format!("SID çözülemedi: {sid_str}"));
        }
        let trustee = TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
            ptstrName: sid as _,
        };
        let mut rights: u32 = 0;
        // SAFETY: dacl geçerli bir ACL, trustee SID'i yukarıda ayrıldı.
        let rc = unsafe { GetEffectiveRightsFromAclW(dacl, &trustee, &mut rights) };
        // SAFETY: sid ConvertStringSidToSidW'dan geldi.
        unsafe { LocalFree(sid as _) };
        if rc != ERROR_SUCCESS {
            return Err(format!("erişim hakları hesaplanamadı ({rc})"));
        }
        if rights & WRITE_RIGHTS != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// openconnect klasörü, içindeki her dosya ve kurulum klasörü yönetici dışı yazmaya kapalı mı
pub fn verify_openconnect_dir(install_dir: &Path, oc_dir: &Path) -> Result<(), String> {
    let mut targets = vec![install_dir.to_path_buf(), oc_dir.to_path_buf()];
    let entries = std::fs::read_dir(oc_dir).map_err(|e| format!("{}: {e}", oc_dir.display()))?;
    for e in entries.flatten() {
        targets.push(e.path());
    }
    for t in &targets {
        if writable_by_users(t)? {
            return Err(format!(
                "{} sıradan kullanıcılar tarafından değiştirilebiliyor; bağlantı reddedildi. VPN Hub'ı yeniden kurun.",
                t.display()
            ));
        }
    }
    Ok(())
}
