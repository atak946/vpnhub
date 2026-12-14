#!/bin/bash
# Builds ovpn/build/macos-arm64/lib/libvpnhub_ovpn.a: the OpenVPN 3 core wrapper merged with
# its static dependencies (OpenSSL, lz4), ready to link into the network extension.
# Called by the Tunnel target's build phase; also usable on its own.
set -euo pipefail
# Xcode build phases run with a minimal PATH
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ARCH=arm64
OUT="$ROOT/build/macos-$ARCH"
PREFIX="$OUT/prefix"

# Xcode exports its own SDK/arch variables; the dependency builds pick their own settings
env -u SDKROOT -u ARCHS -u CC -u CXX -u LD "$ROOT/scripts/build-deps-macos.sh"

cmake -S "$ROOT" -B "$OUT/cmake" -G "Unix Makefiles" \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_OSX_ARCHITECTURES="$ARCH" \
  -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 \
  -DDEPS_PREFIX="$PREFIX" >/dev/null
cmake --build "$OUT/cmake" -j"$(sysctl -n hw.ncpu)"

mkdir -p "$OUT/lib"
libtool -static -o "$OUT/lib/libvpnhub_ovpn.a.tmp" \
  "$OUT/cmake/libvpnhub_ovpn.a" "$PREFIX/lib/libssl.a" "$PREFIX/lib/libcrypto.a" "$PREFIX/lib/liblz4.a" 2>/dev/null
mv "$OUT/lib/libvpnhub_ovpn.a.tmp" "$OUT/lib/libvpnhub_ovpn.a"
cp "$ROOT/src/ovpnglue.h" "$OUT/lib/"
echo "ovpn: $OUT/lib/libvpnhub_ovpn.a"
