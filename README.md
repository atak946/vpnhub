# VPN Hub

Farklı firmaların VPN'lerine (Ivanti/Pulse, FortiGate, GlobalProtect, AnyConnect, F5…) her biri için
ayrı resmi istemci kurmadan, menü çubuğundaki tek bir uygulamadan bağlanmak için. Aynı anda tek
bağlantı açıktır: "A'ya bağlan → kopar → B'ye bağlan" ya da tek tıkla geçiş.

Tünel [OpenConnect](https://www.infradead.org/openconnect/) ile kurulur ve macOS'un yönettiği,
App Sandbox'lı bir **Network Extension** sistem uzantısında çalışır. Uygulamanın kurduğu ayrı bir
root servis (daemon) yok; `sudo` istemez, sistem dosyalarını değiştiren betik çalıştırmaz.

> Şimdilik sadece **macOS (Apple Silicon)**. Windows desteği yok.

## Özellikler

- **Profiller:** sunucu, VPN türü, kullanıcı adı. Şifre macOS Keychain'de durur.
- **Adım adım bağlantı:** realm seçimi, doğrulama kodu (OTP) ve sertifika onayı aynı pencerede sorulur. Seçilen realm profile kaydedilir.
- **TOTP (isteğe bağlı):** Authenticator anahtarını Keychain'e kaydedersen kod otomatik üretilir.
  Bu, ikinci faktörü bu Mac'e taşır; kurumunun politikasına uygun olduğundan emin ol.
- **Menü çubuğu paneli:** sol tık; bağlan/kopar, VPN IP'si, süre, indirme/yükleme. Global kısayol: varsayılan ⌥⌘V.
- **Split tunnel:** profil başına "sadece şu ağlar VPN'den geçsin".
- **Alan adı bazlı DNS:** sadece belirttiğin alan adları VPN DNS'ine sorulur.
- **Sağlık kontrolü:** bağlıyken iç bir adrese düzenli ping atılır; tünel açık ama trafik geçmiyorsa uyarır.
- **Bildirimler** ve kopunca **otomatik yeniden bağlanma**.
- **Juniper/Pulse Host Checker:** openconnect'in `tncc-emulate.py` betiğiyle taklit edilir (`nc` türü).
- **Otomatik güncelleme:** GitHub Releases'ten imzalı güncelleme paketi.

## Kurulum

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

## Kullanım

- **+ Profil:** ad, VPN türü, sunucu (`vpn.firma.com`, `vpn.firma.com/yol` ya da `203.0.113.10:10443`),
  kullanıcı adı ve isteğe bağlı şifre.
- **Bağlan:** gerekirse realm, doğrulama kodu ya da sertifika onayı sorulur.
  - IP adresiyle bağlanılan sunucularda (örn. FortiGate) ilk bağlantıda sunucu sertifikasının parmak izi gösterilir.
    Onaylarsan profile kaydedilir; sertifika değişirse bağlantı reddedilir.
- **Ivanti/Pulse "Host Checker not supported" hatası:** profilde türü **Juniper Network Connect** (`nc`) yap.
- **Gelişmiş (profil):** split tunnel ağları (CIDR), VPN DNS alan adları, sağlık kontrolü adresi, TOTP anahtarı.

## Güvenlik modeli

- **Kimlik doğrulama:** Kullanıcı yetkisinde `openconnect --authenticate` ile yapılır.
  - Şifre ve TOTP anahtarı sadece Keychain'de durur, uygulama dışına çıkmaz.
- **Tünel:** Uygulama, kimlik doğrulamadan dönen oturum cookie'sini ve sunucu sertifikasının parmak izini ağ uzantısına verir.
- **Ağ uzantısı** (`com.vpnhub.app.tunnel`):
  - macOS'un App Sandbox'ı içinde çalışır; dosya sistemine yazamaz, başka program çalıştıramaz.
  - Sadece kendi imzalı kütüphanelerini yükler.
  - Rota ve DNS ayarları Apple'ın API'siyle yapılır.
  - Sunucuyu sistemin CA deposuyla değil, kimlik doğrulamada görülen parmak iziyle doğrular.
- **Cookie:** Komut satırı argümanlarına ve loglara yazılmaz; loglarda maskelenir.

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
| `src-tauri/` | Rust: kimlik doğrulama (`auth.rs`), TOTP, profiller ve Keychain, uzantı istemcisi (`tunnel_client.rs`), güncelleme |
| `proto/` | Ortak tipler ve doğrulama (CIDR, alan adı) |
| `macos-ne/` | Xcode projesi (`xcodegen`): ağ uzantısı (`Tunnel/`) ve kontrol aracı (`Host/`) |

## Geliştirme

Gerekenler: Xcode, `xcodegen`, Rust, Node.js, Homebrew `openconnect`. İmzalama için Apple Developer hesabı gerekir:
ağ uzantısı yetkisi profil ister.

```sh
npm install

# Ağ uzantısı + kontrol aracı: derler, /Applications/VPNHubNE.app'e kurar ve etkinleştirir
# (DEVELOPMENT_TEAM: macos-ne/project.yml; açık tünel düşer)
macos-ne/scripts/dev-install.sh

# Arayüz (geliştirme modunda uzantıyı /Applications/VPNHubNE.app üzerinden kullanır)
npm run dev
```

Kontrol aracının yolu `VPNHUB_TUNNELCTL` ortam değişkeniyle değiştirilebilir.

### Sürüm çıkarmak

```sh
# Bir kez: güncelleme imza anahtarı. Açık anahtar src-tauri/tauri.conf.json > plugins.updater.pubkey'e yazılır
npx tauri signer generate -w ~/.tauri/vpnhub.key

# Sürüm: src-tauri/tauri.conf.json, package.json, Cargo.toml
NOTARIZE=1 scripts/release-mac.sh   # NOTARY_PROFILE: xcrun notarytool store-credentials ile
gh release create v<sürüm> target/release/vpnhub-release/{VPN-Hub-*.dmg,VPN-Hub-*.app.tar.gz,latest.json}
```

## Lisans

MIT (`LICENSE`). Pakete dahil üçüncü taraf kütüphaneler ve lisansları: `THIRD_PARTY_NOTICES.md`.
