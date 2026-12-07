#!/bin/bash
# Geliştirme: uzantıyı derler, sürümünü artırır, /Applications/VPNHubNE.app'e kopyalar ve
# etkinleştirir. sysextd aynı CFBundleVersion'ı değiştirmediği için her kurulumda yeni sürüm.
# Not: çalışan uzantı değiştirilir, açık VPN tüneli düşer.
set -euo pipefail
cd "$(dirname "$0")/.."

APP_SRC="build/Build/Products/Debug/VPNHubNE.app"
APP_DST="/Applications/VPNHubNE.app"
# 3.<yılaygüngünsaatdakikasaniye>: her zaman öncekinden büyük
BUILD_VERSION="3.$(date +%Y%m%d%H%M%S)"

xcodegen generate
xcodebuild -project VPNHubNE.xcodeproj -scheme Host -configuration Debug -derivedDataPath build \
  -allowProvisioningUpdates CURRENT_PROJECT_VERSION="$BUILD_VERSION" build \
  | grep -E "error:|embed-openconnect|BUILD (SUCCEEDED|FAILED)"

ditto "$APP_SRC" "$APP_DST"
echo "kopyalandı: $APP_DST (uzantı sürümü $BUILD_VERSION)"
"$APP_DST/Contents/MacOS/VPNHubNE" activate
