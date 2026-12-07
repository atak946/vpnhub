#!/usr/bin/env bash
# cargo runner: uygulama binary'sini Developer ID ile imzalayıp çalıştırır.
# Keychain izni binary'nin hash'ine değil imza kimliğine (takım + com.vpnhub.app)
# bağlanır; ad-hoc imzalı her derleme macOS'a yeni bir uygulama gibi görünür.
# Diğer binary'ler (testler) dokunulmadan çalıştırılır.
set -euo pipefail

bin="$1"
shift

if [[ "$(basename "$bin")" == "vpnhub" ]]; then
  identity="${VPNHUB_SIGN_IDENTITY:-$(security find-identity -v -p codesigning \
    | grep -o '"Developer ID Application[^"]*"' | head -1 | tr -d '"' || true)}"
  if [[ -n "$identity" ]]; then
    # Hardened runtime: DYLD_INSERT_LIBRARIES / debugger ile ele geçirilmeye karşı
    codesign --force --options runtime --sign "$identity" --identifier com.vpnhub.app "$bin" 2>/dev/null \
      || echo "dev-sign-run: imzalanamadı, imzasız çalışıyor (Keychain izni tekrar sorulabilir)" >&2
  else
    echo "dev-sign-run: Developer ID sertifikası yok, imzasız çalışıyor" >&2
  fi
fi

exec "$bin" "$@"
