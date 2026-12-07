#!/bin/bash
# Xcode build adımı (Tunnel hedefi): Homebrew openconnect kütüphanelerini uzantının
# Frameworks klasörüne kopyalar, yolları @rpath'e çevirir, gömülü Homebrew yollarını
# (p11-kit modülleri, locale, gnutls config) etkisizleştirir ve takım kimliğiyle imzalar.
# Hardened runtime, sadece aynı takımın imzaladığı kütüphaneleri yükler.
set -euo pipefail

BIN="$TARGET_BUILD_DIR/$EXECUTABLE_PATH"
FW="$TARGET_BUILD_DIR/$FRAMEWORKS_FOLDER_PATH"
PREFIX="/opt/homebrew/"
mkdir -p "$FW"

realpath_py() { /usr/bin/python3 -I -c 'import os,sys;print(os.path.realpath(sys.argv[1]))' "$1"; }
brew_deps() { /usr/bin/otool -L "$1" | awk 'NR>1{print $1}' | grep "^$PREFIX" || true; }

seen=" "
changes=()
queue=("$BIN")
libs=()
while [ ${#queue[@]} -gt 0 ]; do
  f="${queue[0]}"; queue=("${queue[@]:1}")
  for dep in $(brew_deps "$f"); do
    case "$seen" in *" $dep "*) continue ;; esac
    seen="$seen$dep "
    real="$(realpath_py "$dep")"
    name="$(basename "$real")"
    changes+=(-change "$dep" "@rpath/$name")
    if [ ! -f "$FW/$name" ] || ! printf '%s\n' "${libs[@]:-}" | grep -qx "$name"; then
      cp -f "$real" "$FW/$name"
      chmod u+w "$FW/$name"
      libs+=("$name")
      queue+=("$real")
    fi
  done
done

# Artımlı derleme: binary yeniden linklenmediyse yollar zaten @rpath
if [ ${#changes[@]} -eq 0 ]; then
  echo "embed-openconnect: zaten gömülü"
  exit 0
fi

install_name_tool "${changes[@]}" "$BIN" 2>/dev/null
for name in "${libs[@]}"; do
  install_name_tool "${changes[@]}" -id "@rpath/$name" "$FW/$name" 2>/dev/null
done

# Gömülü Homebrew yollarını var olmayan root yoluna çevir (aynı uzunluk, NUL dolgu)
/usr/bin/python3 -I - "$PREFIX" "$FW" <<'PY'
import glob, os, sys
prefix, fw = sys.argv[1].encode(), sys.argv[2]
neutral = b"/var/empty/x"
for path in glob.glob(os.path.join(fw, "*.dylib")):
    data = bytearray(open(path, "rb").read())
    i = 0
    while (p := data.find(prefix, i)) >= 0:
        e = data.find(b"\0", p)
        e = len(data) if e < 0 else e
        if e - p >= len(neutral):
            data[p:p + len(neutral)] = neutral
            data[p + len(neutral):e] = b"\0" * (e - p - len(neutral))
        i = max(e, p + 1)
    if prefix in data:
        sys.exit(f"{path}: çevrilemeyen Homebrew yolu kaldı")
    open(path, "wb").write(data)
PY

for name in "${libs[@]}"; do
  codesign --force --sign "$EXPANDED_CODE_SIGN_IDENTITY" --options runtime --timestamp=none "$FW/$name"
done
echo "embed-openconnect: ${#libs[@]} kütüphane gömüldü"
