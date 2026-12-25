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

### OpenVPN (uzantıya statik olarak bağlı)

OpenVPN profilleri için ağ uzantısı OpenVPN 3 çekirdeğini ve bağımlılıklarını **statik** olarak
içerir. Kaynaklar `ovpn/scripts/deps.env`'deki sabit sürümlerden, değiştirilmeden derlenir
(asio'ya OpenVPN 3'ün kendi deposundaki yamalar uygulanır).

| Bileşen | Lisans | Kaynak |
|---|---|---|
| OpenVPN 3 core | MPL-2.0 (AGPL-3.0 ile çift lisanslı; VPN Hub MPL-2.0 koşullarını kullanır) | https://github.com/OpenVPN/openvpn3 |
| OpenSSL 3.5 | Apache-2.0 | https://github.com/openssl/openssl |
| asio (yamalı) | BSL-1.0 | https://github.com/chriskohlhoff/asio |
| lz4 | BSD-2-Clause | https://github.com/lz4/lz4 |
| fmt | MIT | https://github.com/fmtlib/fmt |
| xxHash | BSD-2-Clause | https://github.com/Cyan4973/xxHash |

MPL-2.0 dosya düzeyinde geçerlidir: OpenVPN 3 kaynak dosyaları değiştirilmemiştir ve
yukarıdaki adresten (sabit commit: `ovpn/scripts/deps.env`) alınabilir.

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
| `vpnhub-ovpn.exe`: OpenVPN 3 core (MPL-2.0), asio (BSL-1.0, yamalı), fmt (MIT), xxHash (BSD-2-Clause), `tap-windows.h` (MIT) ile derlenir; OpenSSL (Apache-2.0) ve lz4 (BSD-2-Clause) DLL'leri MSYS2'den | Yukarıdaki lisanslar | `ovpn/` ve https://github.com/OpenVPN/openvpn3 |

LGPL kapsamındaki DLL'ler ayrı dosyalardır ve değiştirilmiş sürümleriyle yer değiştirilebilir.

## Arayüz (tüm platformlar)

| Kütüphane | Lisans | Kaynak |
|---|---|---|
| jsQR | Apache-2.0 | https://github.com/cozmo/jsQR |

## SSH tünelleri (tüm platformlar)

SSH istemcisi [russh](https://github.com/Eugeny/russh) ve bağımlılıkları uygulamaya statik olarak bağlıdır.

| Kütüphane | Lisans | Kaynak |
|---|---|---|
| `russh`, `russh-cryptovec`, `russh-util` | Apache-2.0 | https://crates.io |
| `ring` | Apache-2.0 AND ISC | https://crates.io |
| `aes`, `base16ct`, `base64ct`, `cipher`, `cmov`, `cpubits`, `crypto-bigint`, `crypto-primes`, `ctr`, `ctutils`, `delegate`, `der`, `ecdsa`, `ed25519`, `elliptic-curve`, `enum_dispatch`, `ff`, `futures`, `group`, `hex-literal`, `hkdf`, `inout`, `num-bigint`, `num-integer`, `p256`, `p384`, `p521`, `pem-rfc7468`, `pkcs1`, `pkcs8`, `primefield`, `primeorder`, `rfc6979`, `rsa`, `sec1`, `signature`, `spki`, `ssh-cipher`, `ssh-derive`, `ssh-encoding`, `ssh-key`, `wnaf` | Apache-2.0 OR MIT | https://crates.io |
| `curve25519-dalek`, `ed25519-dalek` | BSD-3-Clause | https://crates.io |
| `untrusted` | ISC | https://crates.io |
| `data-encoding`, `tokio-macros` | MIT | https://crates.io |
