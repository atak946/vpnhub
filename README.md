# VPN Hub

Farklı firmaların VPN'lerine (Ivanti/Pulse, FortiGate, GlobalProtect, AnyConnect, F5, OpenVPN…) her biri için
ayrı resmi istemci kurmadan, menü çubuğundaki tek bir uygulamadan bağlanmak için. Aynı anda tek
bağlantı açıktır: "A'ya bağlan → kopar → B'ye bağlan" ya da tek tıkla geçiş.

Tünel [OpenConnect](https://www.infradead.org/openconnect/) ya da (OpenVPN profillerinde)
[OpenVPN 3](https://github.com/OpenVPN/openvpn3) çekirdeğiyle kurulur ve macOS'un yönettiği,
App Sandbox'lı bir **Network Extension** sistem uzantısında çalışır. Uygulamanın kurduğu ayrı bir
root servis (daemon) yok; `sudo` istemez, sistem dosyalarını değiştiren betik çalıştırmaz.

> **macOS (Apple Silicon)** ve **Windows (x64, deneysel)**. Windows sürümü yeni; sorun görürsen issue aç.

## Özellikler

- **Profiller:** sunucu, VPN türü, kullanıcı adı. Şifre macOS Keychain'de durur.
- **OpenVPN:** sağlayıcının `.ovpn` profilini seç. Kullanıcı adı/şifre, `static-challenge` ve sunucunun
  sorduğu ek kod (CRV1) desteklenir; TOTP anahtarı kayıtlıysa kod otomatik girilir.
- **Adım adım bağlantı:** realm seçimi, doğrulama kodu (OTP) ve sertifika onayı aynı pencerede sorulur. Seçilen realm profile kaydedilir.
- **TOTP (isteğe bağlı):** Authenticator anahtarını Keychain'e kaydedersen kod otomatik üretilir.
  Bu, ikinci faktörü bu Mac'e taşır; kurumunun politikasına uygun olduğundan emin ol.
- **Menü çubuğu paneli:** sol tık; bağlan/kopar, VPN IP'si, süre, indirme/yükleme. Global kısayol: varsayılan ⌥⌘V.
- **Split tunnel:** profil başına "sadece şu ağlar VPN'den geçsin".
- **Alan adı bazlı DNS:** sadece belirttiğin alan adları VPN DNS'ine sorulur.
- **SSH tünelleri:** sunucudaki bir veritabanına ya da servise bu bilgisayardaki bir porttan ulaş. VPN'den bağımsızdır,
  birden fazlası aynı anda açık olabilir; parola Keychain'de durur, kopan tünel yeniden bağlanır.
- **Sağlık kontrolü:** bağlıyken iç bir adrese düzenli ping atılır; tünel açık ama trafik geçmiyorsa uyarır.
- **Bildirimler** ve kopunca **otomatik yeniden bağlanma**.
- **Juniper/Pulse Host Checker:** openconnect'in `tncc-emulate.py` betiğiyle taklit edilir (`nc` türü; sadece macOS).
- **Otomatik güncelleme:** GitHub Releases'ten imzalı güncelleme paketi.

## Kurulum (macOS)

1. **openconnect** gerekli (kimlik doğrulama için):
   ```sh
   brew install openconnect
   ```
   Juniper/Pulse sunucusu Host Checker istiyorsa ayrıca:
   ```sh
   /usr/bin/python3 -m pip install --user mechanize netifaces asn1crypto
   ```
2. [Releases](https://github.com/atak946/vpnhub/releases) sayfasından `VPN-Hub-<sürüm>-arm64.dmg` dosyasını indir,
   **VPN Hub**'ı `/Applications` klasörüne sürükle ve aç.
   Uygulama `/Applications` dışından çalışırsa ağ uzantısı etkinleşmez.
3. **Ağ uzantısını etkinleştir** de. Sistem Ayarları → Genel → Giriş Öğeleri ve Uzantılar →
   **Ağ Uzantıları**'ndan VPN Hub'a izin ver. İlk bağlantıda macOS VPN yapılandırması eklemek için de
   izin isteyebilir.

> Paketteki kütüphaneler derlendiği macOS sürümü için hazırlanır. Uygulama açılmıyorsa ya da
> uzantı yüklenmiyorsa macOS'u güncellemeyi dene ve bir issue aç.

## Kurulum (Windows, deneysel)

1. [Releases](https://github.com/atak946/vpnhub/releases) sayfasından `VPN-Hub-<sürüm>-x64-setup.exe` dosyasını indir ve çalıştır.
   - Kurucu **imzasız**. Windows SmartScreen "Windows bilgisayarınızı korudu" uyarısı gösterirse
     **Ek bilgi → Yine de çalıştır**.
   - Kurulum yönetici izni ister: tünel hizmeti kurulur.
2. openconnect ve tünel sürücüsü (Wintun) kurulumla gelir; ayrıca bir şey kurman gerekmez.
3. VPN Hub sistem tepsisinde çalışır. Panel kısayolu varsayılan olarak **Ctrl+Alt+V**.

Windows'ta bilinen kısıtlar:
- Juniper/Pulse Host Checker taklidi yok (`tncc-emulate.py` macOS'ta). Sunucu Host Checker istiyorsa bağlanılamaz.
- TOTP anahtarı ve şifreler Windows Kimlik Bilgisi Yöneticisi'nde durur.
- OpenVPN profillerinde sadece IPv4 adres ve rotaları uygulanır (openconnect'teki gibi).

## Kullanım

- **+ Profil:** ad, VPN türü, sunucu (`vpn.firma.com`, `vpn.firma.com/yol` ya da `203.0.113.10:10443`),
  kullanıcı adı ve isteğe bağlı şifre.
- **Bağlan:** gerekirse realm, doğrulama kodu ya da sertifika onayı sorulur.
  - IP adresiyle bağlanılan sunucularda (örn. FortiGate) ilk bağlantıda sunucu sertifikasının parmak izi gösterilir.
    Onaylarsan profile kaydedilir; sertifika değişirse bağlantı reddedilir.
- **Ivanti/Pulse "Host Checker not supported" hatası:** profilde türü **Juniper Network Connect** (`nc`) yap.
- **OpenVPN:** türü **OpenVPN** seç ve `.ovpn` dosyasını göster.
  - Sertifika ve anahtarlar profile gömülü olmalı (`<ca>…</ca>`); ayrı dosyalara başvuran profiller reddedilir.
  - Bu bilgisayarda betik çalıştıran ya da dosya yazan satırlar (`up`, `down`, `script-security`, `log` …) içe aktarırken çıkarılır.
  - Profil metni uygulama verilerinde sadece kullanıcının okuyabileceği bir dosyada durur (`ovpn/<profil>.ovpn`); şifre Keychain'de.
  - Sadece `dev tun` (katman 3). Harici PKI / akıllı kart desteklenmiyor.
- **SSH tüneli:** **+ Tünel** ile sunucu (`ssh.example.com`), kullanıcı adı, parola ve port yönlendirmelerini gir. Örneğin
  yerel port `15432`, hedef `10.0.0.5:5432` ise veritabanına `127.0.0.1:15432` adresinden bağlanırsın.
  - Hedef adres, SSH sunucusunun gördüğü adrestir. Yerel port 1024-65535 arasında olmalı.
  - Parolayı boş bırakırsan bağlanırken sorulur. Kaydedilmeyen parolayla açılan tünel kopunca kendiliğinden bağlanamaz.
  - Sadece parolayla giriş (ve sunucunun sorduğu ek kod) desteklenir; SSH anahtarı ve `~/.ssh/config` kullanılmaz.
  - Windows'ta henüz denenmedi.
- **Gelişmiş (profil):** split tunnel ağları (CIDR), VPN DNS alan adları, sağlık kontrolü adresi, TOTP anahtarı.

## Güvenlik modeli

### macOS

- **Kimlik doğrulama:** Kullanıcı yetkisinde `openconnect --authenticate` ile yapılır.
  - Şifre ve TOTP anahtarı sadece Keychain'de durur, uygulama dışına çıkmaz.
- **Tünel:** Uygulama, kimlik doğrulamadan dönen oturum cookie'sini ve sunucu sertifikasının parmak izini ağ uzantısına verir.
- **Ağ uzantısı** (`com.vpnhub.app.tunnel`):
  - macOS'un App Sandbox'ı içinde çalışır; dosya sistemine yazamaz, başka program çalıştıramaz.
  - Sadece kendi imzalı kütüphanelerini yükler.
  - Rota ve DNS ayarları Apple'ın API'siyle yapılır.
  - Sunucuyu sistemin CA deposuyla değil, kimlik doğrulamada görülen parmak iziyle doğrular.
- **Cookie:** Komut satırı argümanlarına ve loglara yazılmaz; loglarda maskelenir.
- **OpenVPN:** Profil, şifre ve OTP cevabı uzantıya tünel başlatma seçenekleriyle gider; OpenVPN 3 çekirdeği
  uzantının içinde çalışır, sistem ayarlarına kendisi dokunmaz (adres, rota ve DNS'i uzantı Apple'ın API'siyle uygular).

### SSH tünelleri

- SSH istemcisi uygulamanın içindedir ([russh](https://github.com/Eugeny/russh)); kullanıcı yetkisinde çalışır, `~/.ssh`'a dokunmaz.
- Parola Keychain'de durur ve sadece girildiği sunucuya gönderilir: adres, port ya da kullanıcı değişince silinir.
- Sunucunun parmak izi ilk bağlantıda onaylatılır, parola onaydan önce gönderilmez. Kimlik sonradan değişirse bağlantı reddedilir.
- Yerel portlar sadece `127.0.0.1`'i dinler; ağdaki başka cihazlar erişemez, bu bilgisayardaki programlar erişebilir.
- Tünel tanımları (sunucu, kullanıcı, portlar) uygulama verilerindeki `tunnels.json` dosyasında durur; parola orada yoktur.

### Windows

- **Kimlik doğrulama:** macOS'taki gibi kullanıcı yetkisinde yapılır; paketteki `openconnect.exe --authenticate` kullanılır.
- **Tünel hizmeti:** `VPNHubTunnel`, `LocalSystem` olarak çalışan bir Windows hizmeti (`vpnhub-service.exe`).
  - openconnect'i Wintun sürücüsüyle çalıştırır; rota ve DNS ayarlarını `vpnc-script-win.js` yapar.
  - Çalıştırdığı her şey yönetici yetkisi isteyen kurulum klasöründedir (`Program Files`).
- **Uygulama ↔ hizmet bağlantısı:** Named pipe üzerinden.
  - Pipe'a sadece oturum açmış kullanıcılar bağlanabilir.
  - Hizmet, bağlanan sürecin kurulum klasöründeki `vpnhub.exe` olduğunu doğrular.
  - Hizmet keyfi komut ya da betik almaz; sadece doğrulanmış bağlantı bilgisi (cookie, sunucu, parmak izi, rotalar) alır.
  - OpenVPN profilleri `vpnhub-ovpn.exe` (OpenVPN 3 çekirdeği + Wintun) ile kurulur. Hizmet profili yeniden denetler:
    betik/dosya satırı ya da dışarıdaki dosyaya başvuru varsa reddeder. Sunucunun gönderdiği adres, rota ve DNS
    doğrulanıp openconnect'teki gibi `vpnc-script-win.js` ile uygulanır.
- **Sınır:** Windows'ta aynı kullanıcıda çalışan zararlı bir program, kullanıcının kendi süreçlerine kod enjekte edebilir.
  Bu yüzden istemci doğrulaması macOS'taki imza denetimi kadar güçlü değildir.

## Mimari

```
VPN Hub.app
├── Contents/MacOS/vpnhub                 Tauri (Rust + Vue): arayüz, profiller, kimlik doğrulama
└── Contents/Helpers/VPNHubNE.app         ağ uzantısını yöneten araç (Swift, JSON sözleşmesi)
    └── Contents/Library/SystemExtensions/
        └── com.vpnhub.app.tunnel.systemextension
            ├── PacketTunnelProvider (Swift) + ocglue.c   NEPacketTunnelProvider ↔ libopenconnect
            └── Frameworks/                                 libopenconnect, gnutls, nettle, …
```

| Dizin | İçerik |
|---|---|
| `src/` | Vue 3 arayüzü: ana pencere, menü çubuğu paneli, bağlantı akışı |
| `src-tauri/` | Rust: kimlik doğrulama (`auth.rs`), TOTP, profiller ve Keychain, SSH tünelleri (`ssh_*.rs`), uzantı istemcisi (`tunnel_client.rs`), güncelleme |
| `proto/` | Ortak tipler ve doğrulama (CIDR, alan adı, `.ovpn` profili) |
| `ovpn/` | OpenVPN 3 çekirdeği sarmalayıcısı (C API `ovpnglue.h`), Windows'ta `vpnhub-ovpn.exe`; bağımlılık betikleri |
| `macos-ne/` | Xcode projesi (`xcodegen`): ağ uzantısı (`Tunnel/`) ve kontrol aracı (`Host/`) |
| `winsvc/` | Windows tünel hizmeti (`vpnhub-service.exe`): named pipe sunucusu, openconnect + Wintun yönetimi |
| `src-tauri/windows/`, `tauri.windows.conf.json` | Windows kurucusu (NSIS): hizmet kurulum kancaları, openconnect kaynakları |
| `.github/workflows/release-windows.yml` | Release yayınlanınca Windows kurucusunu derleyip yükler, `latest.json`'a ekler |

## Geliştirme

Gerekenler: Xcode, `xcodegen`, `cmake`, Rust, Node.js, Homebrew `openconnect`.
OpenVPN 3 çekirdeği ve bağımlılıkları (OpenSSL, lz4 …) ilk derlemede `ovpn/scripts/build-macos.sh` ile
kaynaktan derlenir (birkaç dakika; sonuç `ovpn/build/` altında saklanır). İmzalama için Apple Developer hesabı gerekir:
ağ uzantısı yetkisi profil ister.

```sh
npm install

# Arayüz. VPN Hub kuruluysa onun ağ uzantısını kullanır, sistemdeki uzantıyı ve izinleri değiştirmez
npm run dev

# Sadece uzantı geliştirirken ya da VPN Hub kurulu değilken: uzantı + kontrol aracını derler,
# /Applications/VPNHubNE.app'e kurar ve etkinleştirir (DEVELOPMENT_TEAM: macos-ne/project.yml; açık
# tünel düşer). Kurulu VPN Hub'ın uzantısını ezer; bu yüzden o varken --force ister
macos-ne/scripts/dev-install.sh
```

Kontrol aracının yolu `VPNHUB_TUNNELCTL` ortam değişkeniyle değiştirilebilir.

### Sürüm çıkarmak

macOS paketi yerelde, Windows paketi GitHub Actions'ta derlenir. Release yayınlanınca
`release-windows` iş akışı Windows kurucusunu ekler ve `latest.json`'a Windows girdisini yazar.
GitHub secret'ı gerekir: `TAURI_SIGNING_PRIVATE_KEY` (güncelleme imza anahtarının içeriği).

```sh
# Bir kez: güncelleme imza anahtarı. Açık anahtar src-tauri/tauri.conf.json > plugins.updater.pubkey'e yazılır
npx tauri signer generate -w ~/.tauri/vpnhub.key

# Sürüm: src-tauri/tauri.conf.json, package.json, Cargo.toml
NOTARIZE=1 scripts/release-mac.sh   # NOTARY_PROFILE: xcrun notarytool store-credentials ile
gh release create v<sürüm> target/release/vpnhub-release/{VPN-Hub-*.dmg,VPN-Hub-*.app.tar.gz,latest.json}
```

## Lisans

MIT (`LICENSE`). Pakete dahil üçüncü taraf kütüphaneler ve lisansları: `THIRD_PARTY_NOTICES.md`.
