#!/bin/bash
# Fetches and builds the OpenVPN 3 core dependencies for the macOS network extension
# (arm64, static, MACOSX_DEPLOYMENT_TARGET matching macos-ne/project.yml).
#
# Output (gitignored):
#   ovpn/build/src/openvpn3            OpenVPN 3 core sources (pinned commit)
#   ovpn/build/macos-arm64/prefix      static OpenSSL, lz4, fmt; asio and xxhash headers
#
# Every download is pinned by version and SHA-256. Re-running is cheap: finished steps are skipped.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# shellcheck source=deps.env
source "$ROOT/scripts/deps.env"

ARCH=arm64
MIN_MACOS=13.0
BUILD="$ROOT/build"
DL="$BUILD/downloads"
SRC="$BUILD/src"
PREFIX="$BUILD/macos-$ARCH/prefix"
WORK="$BUILD/macos-$ARCH/work"
JOBS="$(sysctl -n hw.ncpu)"

export MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS"
CFLAGS_COMMON="-arch $ARCH -mmacosx-version-min=$MIN_MACOS -O2"

mkdir -p "$DL" "$SRC" "$PREFIX/include" "$PREFIX/lib" "$WORK"

# OpenVPN 3 sources and the header-only dependencies (asio, xxhash, fmt)
# shellcheck source=fetch-sources.sh
source "$ROOT/scripts/fetch-sources.sh"

fetch openssl "$OPENSSL_URL" "$OPENSSL_SHA256"
fetch lz4 "$LZ4_URL" "$LZ4_SHA256"

# lz4: static library
if [ "$(cat "$PREFIX/.lz4" 2>/dev/null)" != "$LZ4_SHA256" ]; then
  unpack lz4 "$WORK/lz4"
  make -C "$WORK/lz4/lib" -j"$JOBS" liblz4.a CFLAGS="$CFLAGS_COMMON" >/dev/null
  cp "$WORK/lz4/lib/liblz4.a" "$PREFIX/lib/"
  cp "$WORK/lz4/lib/lz4.h" "$WORK/lz4/lib/lz4hc.h" "$WORK/lz4/lib/lz4frame.h" "$PREFIX/include/"
  echo "$LZ4_SHA256" > "$PREFIX/.lz4"
fi

# OpenSSL: static libcrypto/libssl. No engines/modules are loaded at runtime (the extension
# is sandboxed); the default provider is built in.
if [ "$(cat "$PREFIX/.openssl" 2>/dev/null)" != "$OPENSSL_SHA256" ]; then
  unpack openssl "$WORK/openssl"
  (
    cd "$WORK/openssl"
    ./Configure "darwin64-$ARCH-cc" no-shared no-module no-engine no-tests no-docs no-apps \
      no-legacy no-dso no-ui-console --prefix="$PREFIX" --openssldir=/var/empty/ssl \
      -mmacosx-version-min="$MIN_MACOS" >/dev/null
    make -j"$JOBS" build_libs >/dev/null
    make install_dev >/dev/null
  )
  echo "$OPENSSL_SHA256" > "$PREFIX/.openssl"
fi

echo "ovpn deps ready: $PREFIX"
