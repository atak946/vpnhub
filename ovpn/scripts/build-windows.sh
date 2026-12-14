#!/bin/bash
# Builds vpnhub-ovpn.exe (OpenVPN 3 client for the Windows service) in an MSYS2 UCRT64 shell
# and copies it, with its non-system DLLs, into the given directory (default:
# windows-deps/openconnect, next to wintun.dll which it loads).
#
# Needs (pacman): mingw-w64-ucrt-x86_64-{toolchain,cmake,openssl,lz4}
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${1:-$ROOT/../windows-deps/openconnect}"
# shellcheck source=deps.env
source "$ROOT/scripts/deps.env"

BUILD="$ROOT/build"
DL="$BUILD/downloads"
SRC="$BUILD/src"
PREFIX="$BUILD/windows-x64/prefix"
WORK="$BUILD/windows-x64/work"
mkdir -p "$DL" "$SRC" "$PREFIX/include" "$WORK" "$DEST"

# shellcheck source=fetch-sources.sh
source "$ROOT/scripts/fetch-sources.sh"

if ! sha256_ok "$PREFIX/include/tap-windows.h" "$TAP_WINDOWS_SHA256" 2>/dev/null; then
  curl -sSfL -o "$PREFIX/include/tap-windows.h" "$TAP_WINDOWS_URL"
  sha256_ok "$PREFIX/include/tap-windows.h" "$TAP_WINDOWS_SHA256" || { echo "checksum mismatch: tap-windows.h" >&2; exit 1; }
fi

cmake -S "$ROOT" -B "$WORK/cmake" -G "MSYS Makefiles" -DCMAKE_BUILD_TYPE=Release -DDEPS_PREFIX="$PREFIX"
cmake --build "$WORK/cmake" -j"$(nproc)"

EXE="$WORK/cmake/vpnhub-ovpn.exe"
cp "$EXE" "$DEST/"
# OpenSSL/lz4 DLLs from MSYS2 (Windows system DLLs excluded)
ldd "$EXE" | awk '$3 ~ /^\/ucrt64\// {print $3}' | sort -u | while read -r dll; do cp -f "$dll" "$DEST/"; done
echo "ovpn: $DEST/vpnhub-ovpn.exe"
