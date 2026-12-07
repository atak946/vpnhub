//! VPN tünel arayüzünün (utunN) IPv4 adresi ve trafik sayaçları.
//! Root gerektirmez: getifaddrs + sysctl(NET_RT_IFLIST2) ile okunur.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct TunnelStats {
    pub iface: String,
    pub ip: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

#[cfg(target_os = "macos")]
pub fn tunnel_stats() -> Option<TunnelStats> {
    let (iface, ip) = find_tunnel()?;
    let (rx_bytes, tx_bytes) = counters(&iface).unwrap_or((0, 0));
    Some(TunnelStats { iface, ip, rx_bytes, tx_bytes })
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn tunnel_stats() -> Option<TunnelStats> {
    None
}

/// Windows: VPN Hub hizmetinin açtığı wintun arayüzü bu adla oluşturulur
#[cfg(windows)]
const WINDOWS_TUNNEL_ALIAS: &str = "VPNHub";

/// Windows: arayüz tablosunda adı "VPNHub" olan satır (64 bit sayaçlar) + IPv4 adresi
#[cfg(windows)]
pub fn tunnel_stats() -> Option<TunnelStats> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIfTable2, GetUnicastIpAddressTable, MIB_IF_TABLE2, MIB_UNICASTIPADDRESS_TABLE,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: GetIfTable2 tabloyu ayırır; aşağıda FreeMibTable ile serbest bırakılır.
    if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
        return None;
    }
    // SAFETY: tablo NumEntries satır içerir (değişken uzunluklu dizi).
    let rows = unsafe { std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize) };
    let found = rows.iter().find_map(|row| {
        let len = row.Alias.iter().position(|&c| c == 0).unwrap_or(row.Alias.len());
        let alias = String::from_utf16_lossy(&row.Alias[..len]);
        // SAFETY: NET_LUID_LH birleşiminin Value alanı her zaman geçerli bir u64'tür.
        (alias == WINDOWS_TUNNEL_ALIAS).then(|| (unsafe { row.InterfaceLuid.Value }, row.InOctets, row.OutOctets))
    });
    // SAFETY: GetIfTable2'den gelen tablo, bir kez serbest bırakılıyor.
    unsafe { FreeMibTable(table.cast()) };
    let (luid, rx_bytes, tx_bytes) = found?;

    let mut addrs: *mut MIB_UNICASTIPADDRESS_TABLE = std::ptr::null_mut();
    // SAFETY: aynı ayırma/serbest bırakma sözleşmesi.
    let ip = if unsafe { GetUnicastIpAddressTable(AF_INET, &mut addrs) } == 0 && !addrs.is_null() {
        // SAFETY: tablo NumEntries satır içerir.
        let rows = unsafe { std::slice::from_raw_parts((*addrs).Table.as_ptr(), (*addrs).NumEntries as usize) };
        let ip = rows.iter().find_map(|r| {
            // SAFETY: AF_INET tablosunda adresler SOCKADDR_IN; LUID Value her zaman geçerli.
            unsafe {
                (r.InterfaceLuid.Value == luid).then(|| {
                    std::net::Ipv4Addr::from(u32::from_be(r.Address.Ipv4.sin_addr.S_un.S_addr)).to_string()
                })
            }
        });
        // SAFETY: GetUnicastIpAddressTable'dan gelen tablo.
        unsafe { FreeMibTable(addrs.cast()) };
        ip
    } else {
        None
    };
    Some(TunnelStats { iface: WINDOWS_TUNNEL_ALIAS.into(), ip: ip.unwrap_or_default(), rx_bytes, tx_bytes })
}

/// IPv4 adresi olan ilk utun arayüzü. Sistemin kendi utun'ları sadece IPv6 link-local taşır.
#[cfg(target_os = "macos")]
fn find_tunnel() -> Option<(String, String)> {
    use std::ffi::CStr;
    use std::net::Ipv4Addr;

    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs listeyi head'e yazar; aşağıda freeifaddrs ile serbest bırakılır.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return None;
    }
    let mut found = None;
    let mut cur = head;
    while !cur.is_null() {
        // SAFETY: cur, getifaddrs'in döndürdüğü geçerli bir liste düğümü.
        let ifa = unsafe { &*cur };
        cur = ifa.ifa_next;
        if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
            continue;
        }
        // SAFETY: ifa_name NUL ile biten bir C dizgesi.
        let name = unsafe { CStr::from_ptr(ifa.ifa_name) }.to_string_lossy().into_owned();
        // SAFETY: ifa_addr null değil, sa_family her sockaddr'da var.
        let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
        if !name.starts_with("utun") || family != libc::AF_INET {
            continue;
        }
        // SAFETY: AF_INET olduğu için adres sockaddr_in.
        let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
        let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
        found = Some((name, ip.to_string()));
        break;
    }
    // SAFETY: head getifaddrs'ten geldi ve bir kez serbest bırakılıyor.
    unsafe { libc::freeifaddrs(head) };
    found
}

/// 64 bit gelen/giden byte sayaçları (getifaddrs'teki if_data 32 bit ve 4 GB'ta taşar).
#[cfg(target_os = "macos")]
fn counters(iface: &str) -> Option<(u64, u64)> {
    use std::ffi::CString;

    let cname = CString::new(iface).ok()?;
    // SAFETY: cname geçerli bir C dizgesi.
    let index = unsafe { libc::if_nametoindex(cname.as_ptr()) };
    if index == 0 {
        return None;
    }

    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    let mut len: libc::size_t = 0;
    // SAFETY: önce boyut sorgulanıyor (oldp = null).
    let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 6, std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0) };
    if rc != 0 || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len];
    // SAFETY: buf en az len bayt; sysctl len'i gerçek boyuta günceller.
    let rc = unsafe {
        libc::sysctl(mib.as_mut_ptr(), 6, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0)
    };
    if rc != 0 {
        return None;
    }

    let header = std::mem::size_of::<libc::if_msghdr>();
    let mut off = 0usize;
    while off + header <= len {
        // SAFETY: off + header <= len; read_unaligned hizalama varsaymaz.
        let hdr: libc::if_msghdr = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off).cast()) };
        let msglen = hdr.ifm_msglen as usize;
        if msglen == 0 {
            break;
        }
        if hdr.ifm_type as i32 == libc::RTM_IFINFO2
            && off + std::mem::size_of::<libc::if_msghdr2>() <= len
        {
            // SAFETY: RTM_IFINFO2 mesajı if_msghdr2'dir ve sınır yukarıda kontrol edildi.
            let m: libc::if_msghdr2 = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off).cast()) };
            if m.ifm_index as u32 == index {
                return Some((m.ifm_data.ifi_ibytes, m.ifm_data.ifi_obytes));
            }
        }
        off += msglen;
    }
    None
}
