# Sourced by build-deps-macos.sh and build-windows.sh. Expects: ROOT, DL, SRC, PREFIX, WORK
# and the variables of deps.env. Fetches the OpenVPN 3 core sources and installs the
# header-only dependencies (asio with OpenVPN's patches, xxhash, fmt) into $PREFIX/include.
# shellcheck shell=bash

sha256_ok() { # file sha256
  if command -v shasum >/dev/null; then
    echo "$2  $1" | shasum -a 256 -c --status
  else
    echo "$2  $1" | sha256sum -c --status
  fi
}

fetch() { # name url sha256
  local out="$DL/$1.tar.gz"
  if [ ! -f "$out" ] || ! sha256_ok "$out" "$3"; then
    echo "fetch: $1"
    curl -sSfL -o "$out.tmp" "$2"
    sha256_ok "$out.tmp" "$3" || { echo "checksum mismatch: $1" >&2; rm -f "$out.tmp"; exit 1; }
    mv "$out.tmp" "$out"
  fi
}

unpack() { # name destdir
  rm -rf "$2"
  mkdir -p "$2"
  tar -xzf "$DL/$1.tar.gz" -C "$2" --strip-components 1
}

fetch openvpn3 "$OPENVPN3_URL" "$OPENVPN3_SHA256"
fetch asio "$ASIO_URL" "$ASIO_SHA256"
fetch fmt "$FMT_URL" "$FMT_SHA256"
fetch xxhash "$XXHASH_URL" "$XXHASH_SHA256"

# OpenVPN 3 core (sources only; compiled into the extension by ovpn/CMakeLists.txt)
if [ "$(cat "$SRC/openvpn3/.stamp" 2>/dev/null)" != "$OPENVPN3_SHA256" ]; then
  unpack openvpn3 "$SRC/openvpn3"
  echo "$OPENVPN3_SHA256" > "$SRC/openvpn3/.stamp"
fi

# asio: header-only, with the patches OpenVPN 3 requires (from its vcpkg port)
if [ "$(cat "$PREFIX/.asio" 2>/dev/null)" != "$ASIO_SHA256" ]; then
  unpack asio "$WORK/asio"
  for p in "$SRC"/openvpn3/deps/vcpkg-ports/asio/*.patch; do
    patch -d "$WORK/asio" -p1 --forward --quiet < "$p"
  done
  rm -rf "$PREFIX/include/asio" "$PREFIX/include/asio.hpp"
  cp -R "$WORK/asio/asio/include/asio" "$WORK/asio/asio/include/asio.hpp" "$PREFIX/include/"
  echo "$ASIO_SHA256" > "$PREFIX/.asio"
fi

# xxhash: header-only (OpenVPN 3 defines XXH_INLINE_ALL)
if [ "$(cat "$PREFIX/.xxhash" 2>/dev/null)" != "$XXHASH_SHA256" ]; then
  unpack xxhash "$WORK/xxhash"
  cp "$WORK/xxhash/xxhash.h" "$PREFIX/include/"
  echo "$XXHASH_SHA256" > "$PREFIX/.xxhash"
fi

# fmt: header-only (FMT_HEADER_ONLY): nothing to link
if [ "$(cat "$PREFIX/.fmt" 2>/dev/null)" != "$FMT_SHA256" ]; then
  unpack fmt "$WORK/fmt"
  rm -rf "$PREFIX/include/fmt"
  cp -R "$WORK/fmt/include/fmt" "$PREFIX/include/"
  echo "$FMT_SHA256" > "$PREFIX/.fmt"
fi

