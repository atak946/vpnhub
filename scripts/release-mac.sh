#!/usr/bin/env bash
# Tek parça, Developer ID imzalı VPN Hub.app + DMG üretir:
#   - Tauri uygulaması (arayüz, kimlik doğrulama)
#   - Contents/MacOS/vpnhub-tunnelctl: ağ uzantısını yöneten araç (macos-ne/Host)
#   - Contents/Library/SystemExtensions/com.vpnhub.app.tunnel.systemextension (openconnect gömülü)
#   - Contents/embedded.provisionprofile: Developer ID profili (ağ uzantısı yetkileri)
#
#   NOTARIZE=1       Apple notary servisine gönder ve staple et (NOTARY_PROFILE, varsayılan NotchHub)
#   SIGN_IDENTITY    varsayılan: anahtar zincirindeki ilk "Developer ID Application"
#   TAURI_SIGNING_PRIVATE_KEY_PATH  güncelleme imza anahtarı (varsayılan ~/.tauri/vpnhub.key);
#                    TAURI_SIGNING_PRIVATE_KEY_PASSWORD gerekiyorsa ortamdan okunur
#   RELEASE_NOTES    latest.json'daki not (varsayılan: "VPN Hub <sürüm>")
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$PWD"
VERSION="$(node -p 'require("./src-tauri/tauri.conf.json").version')"
REPO="atak946/vpnhub"
UPDATER_KEY="${TAURI_SIGNING_PRIVATE_KEY_PATH:-$HOME/.tauri/vpnhub.key}"
[[ -f "$UPDATER_KEY" ]] || { echo "Güncelleme imza anahtarı yok: $UPDATER_KEY (npx tauri signer generate -w $UPDATER_KEY)" >&2; exit 1; }

NOTARY_PROFILE="${NOTARY_PROFILE:-NotchHub}"
SIGN_IDENTITY="${SIGN_IDENTITY:-$(security find-identity -v -p codesigning \
  | grep -o '"Developer ID Application[^"]*"' | head -1 | tr -d '"' || true)}"
[[ -n "$SIGN_IDENTITY" ]] || { echo "Developer ID Application sertifikası bulunamadı" >&2; exit 1; }

NE_DIR="$ROOT/macos-ne"
NE_ARCHIVE="$NE_DIR/build/VPNHubNE.xcarchive"
NE_EXPORT="$NE_DIR/build/export"
NE_APP="$NE_EXPORT/VPNHubNE.app"
EXT_NAME="com.vpnhub.app.tunnel.systemextension"
WORK="$ROOT/target/release/vpnhub-release"
# sysextd aynı CFBundleVersion'ı değiştirmez: her sürümde artan değer
EXT_VERSION="1.$(date +%Y%m%d%H%M%S)"

step() { printf '\n== %s\n' "$*"; }

step "Ağ uzantısı ve kontrol aracı (Developer ID export, sürüm $EXT_VERSION)"
(
  cd "$NE_DIR"
  xcodegen generate >/dev/null
  rm -rf "$NE_ARCHIVE" "$NE_EXPORT"
  xcodebuild -project VPNHubNE.xcodeproj -scheme Host -configuration Release \
    -archivePath "$NE_ARCHIVE" -allowProvisioningUpdates CURRENT_PROJECT_VERSION="$EXT_VERSION" archive \
    | grep -E "error:|embed-openconnect|ARCHIVE (SUCCEEDED|FAILED)"
  xcodebuild -exportArchive -archivePath "$NE_ARCHIVE" -exportPath "$NE_EXPORT" \
    -exportOptionsPlist exportOptions.plist -allowProvisioningUpdates \
    | grep -E "error|EXPORT (SUCCEEDED|FAILED)"
)
[[ -d "$NE_APP/Contents/Library/SystemExtensions/$EXT_NAME" ]] || { echo "export başarısız" >&2; exit 1; }

step "Tauri uygulaması"
npx tauri build --bundles app
APP_SRC="$(ls -d "$ROOT"/target/release/bundle/macos/*.app | head -1)"
APP_NAME="$(basename "$APP_SRC")"

step "Birleştirme"
rm -rf "$WORK"
mkdir -p "$WORK"
APP="$WORK/$APP_NAME"
ditto "$APP_SRC" "$APP"
mkdir -p "$APP/Contents/Library/SystemExtensions"
ditto "$NE_APP/Contents/Library/SystemExtensions/$EXT_NAME" "$APP/Contents/Library/SystemExtensions/$EXT_NAME"
ditto "$NE_APP/Contents/MacOS/VPNHubNE" "$APP/Contents/MacOS/vpnhub-tunnelctl"
cp "$NE_APP/Contents/embedded.provisionprofile" "$APP/Contents/embedded.provisionprofile"

step "İmzalama (içten dışa; uzantı export'tan imzalı geliyor)"
# Kontrol aracı, Xcode'un Developer ID için ürettiği yetkileri (ağ uzantısı kurma/yönetme) taşır
codesign -d --entitlements - --xml "$NE_APP" > "$WORK/tunnelctl.entitlements"
codesign --force --sign "$SIGN_IDENTITY" --options runtime --timestamp \
  --identifier com.vpnhub.app --entitlements "$WORK/tunnelctl.entitlements" \
  "$APP/Contents/MacOS/vpnhub-tunnelctl"
codesign --force --sign "$SIGN_IDENTITY" --options runtime --timestamp "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

step "DMG"
# Dosya adlarında boşluk yok: GitHub boşlukları noktaya çevirip indirme adresini bozar
DMG="$WORK/VPN-Hub-$VERSION-arm64.dmg"
hdiutil create -volname "${APP_NAME%.app}" -srcfolder "$APP" -ov -format UDZO "$DMG" >/dev/null
codesign --force --sign "$SIGN_IDENTITY" --timestamp "$DMG"

if [[ "${NOTARIZE:-0}" == "1" ]]; then
  step "Notarize ($NOTARY_PROFILE)"
  xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$DMG"
  xcrun stapler staple "$APP"
  spctl -a -vv "$APP"
else
  echo "Notarize atlandı (NOTARIZE=1 ile açılır). Bu Mac'te kurmak için gerekmez."
fi

step "Güncelleme paketi (latest.json)"
UPDATE_TAR="$WORK/VPN-Hub-$VERSION-arm64.app.tar.gz"
tar -czf "$UPDATE_TAR" -C "$WORK" "$APP_NAME"
npx tauri signer sign --private-key-path "$UPDATER_KEY" "$UPDATE_TAR" >/dev/null
SIGNATURE="$(cat "$UPDATE_TAR.sig")"
node -e '
const [version, notes, url, signature, out] = process.argv.slice(1);
const manifest = {
  version, notes, pub_date: new Date().toISOString(),
  platforms: { "darwin-aarch64": { signature, url } },
};
require("fs").writeFileSync(out, JSON.stringify(manifest, null, 2) + "\n");
' "$VERSION" "${RELEASE_NOTES:-VPN Hub $VERSION}" \
  "https://github.com/$REPO/releases/download/v$VERSION/$(basename "$UPDATE_TAR")" \
  "$SIGNATURE" "$WORK/latest.json"

step "Hazır"
echo "Uygulama: $APP"
echo "DMG:      $DMG"
echo "Güncelleme: $UPDATE_TAR (+ .sig), $WORK/latest.json"
echo "Yayın:    gh release create v$VERSION --repo $REPO <dmg> <tar.gz> latest.json"
echo "Kurulum: uygulamayı /Applications'a kopyala, aç, 'Ağ uzantısını etkinleştir' ve Sistem Ayarları'nda izin ver."
