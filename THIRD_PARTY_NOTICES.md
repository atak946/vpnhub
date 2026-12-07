# Üçüncü taraf yazılımlar

VPN Hub'ın kendi kodu MIT lisanslıdır (bkz. `LICENSE`). macOS paketi, ağ uzantısının içinde
(`Contents/Library/SystemExtensions/com.vpnhub.app.tunnel.systemextension/Contents/Frameworks/`)
aşağıdaki kütüphaneleri **dinamik kütüphane** olarak taşır. Bu kütüphaneler değiştirilmeden,
Homebrew paketlerinden alınmıştır; sadece yükleme yolları uzantının içini gösterecek şekilde
düzenlenmiş ve paketle birlikte yeniden imzalanmıştır.

LGPL kapsamındaki kütüphaneler ayrı dosyalardır ve değiştirilmiş sürümleriyle yer değiştirilebilir
(uzantının yeniden imzalanması gerekir). Kaynak kodları aşağıdaki adreslerdedir.

| Kütüphane | Lisans | Kaynak |
|---|---|---|
| OpenConnect (libopenconnect) | LGPL-2.1 | https://gitlab.com/openconnect/openconnect |
| GnuTLS | LGPL-2.1-or-later | https://gitlab.com/gnutls/gnutls |
| Nettle / Hogweed | LGPL-3.0-or-later veya GPL-2.0-or-later | https://git.lysator.liu.se/nettle/nettle |
| GMP | LGPL-3.0-or-later veya GPL-2.0-or-later | https://gmplib.org |
| p11-kit | BSD-3-Clause | https://github.com/p11-glue/p11-kit |
| libtasn1 | LGPL-2.1-or-later | https://gitlab.com/gnutls/libtasn1 |
| libidn2 | LGPL-3.0-or-later veya GPL-2.0-or-later | https://gitlab.com/libidn/libidn2 |
| libunistring | LGPL-3.0-or-later veya GPL-2.0-or-later | https://www.gnu.org/software/libunistring/ |
| gettext (libintl) | LGPL-2.1-or-later | https://www.gnu.org/software/gettext/ |
| stoken | LGPL-2.1-or-later | https://github.com/stoken-dev/stoken |
| LibTomCrypt | Unlicense / public domain | https://github.com/libtom/libtomcrypt |
| LibTomMath | Unlicense / public domain | https://github.com/libtom/libtommath |

Uygulama arayüzü Tauri (MIT / Apache-2.0) ve Vue (MIT) ile yazılmıştır; Rust ve npm
bağımlılıklarının lisansları `Cargo.lock` ve `package-lock.json` içindeki paketlerdedir.

Kimlik doğrulama, kullanıcının bilgisayarındaki `openconnect` komutuyla yapılır (pakete dahil değildir).
Juniper/Pulse "Host Checker" için openconnect'in `tncc-emulate.py` betiği kullanılır (openconnect ile gelir).

## Windows paketi

Windows kurucusu `openconnect\` klasörüne aşağıdakileri koyar. Bunlar değiştirilmeden dağıtılır.

| Bileşen | Lisans | Kaynak |
|---|---|---|
| OpenConnect (`openconnect.exe`, `libopenconnect-5.dll`) — MSYS2 UCRT64 paketi | LGPL-2.1 | https://packages.msys2.org/base/mingw-w64-openconnect |
| MSYS2 paketinin DLL bağımlılıkları (GnuTLS, Nettle, GMP, p11-kit, libtasn1, libidn2, libunistring, gettext/libintl, libiconv, libxml2, zlib, lz4, libwinpthread vb.; tam liste kurulumdaki DLL'lerdir) | Her biri kendi lisansıyla: çoğu LGPL, bir kısmı MIT/BSD/zlib | https://packages.msys2.org |
| Wintun (`wintun.dll`, WireGuard LLC tarafından imzalı) | Wintun Prebuilt Binaries License: değiştirilmemiş DLL'in yazılımla birlikte dağıtımına izin verir | https://www.wintun.net |
| `vpnc-script-win.js` (openconnect/vpnc-scripts) | GPL-2.0-or-later (ayrı betik olarak çalıştırılır) | https://gitlab.com/openconnect/vpnc-scripts |

LGPL kapsamındaki DLL'ler ayrı dosyalardır ve değiştirilmiş sürümleriyle yer değiştirilebilir.
