#!/bin/bash
# Faz 0b testi: kimlik doğrulamayı terminalde (kullanıcı yetkisiyle) yapar, cookie'yi
# stdin üzerinden ağ uzantısına verip tüneli açar. Cookie ekrana ve argümanlara düşmez.
#   macos-ne/scripts/test-connect.sh <sunucu> <protokol> <kullanıcı>
#   örn: macos-ne/scripts/test-connect.sh vpn.example.com nc kullanici
set -euo pipefail
[ $# -eq 3 ] || { echo "kullanım: $0 <sunucu> <protokol> <kullanıcı>" >&2; exit 2; }
server="$1"; proto="$2"; user="$3"
host_app=/Applications/VPNHubNE.app/Contents/MacOS/VPNHubNE
args=(--authenticate "--protocol=$proto" "--user=$user")
if [ "$proto" = nc ]; then
  args+=("--csd-wrapper=/opt/homebrew/opt/openconnect/libexec/openconnect/tncc-emulate.py")
fi

echo "== kimlik doğrulama (şifre/kod soruları aşağıda) =="
openconnect "${args[@]}" "https://$server" \
  | /usr/bin/python3 -I -c '
import json, shlex, sys
env = {}
for line in sys.stdin:
    k, sep, v = line.strip().partition("=")
    if sep:
        env[k] = shlex.split(v)[0] if v else ""
if not env.get("COOKIE") or not env.get("FINGERPRINT"):
    sys.exit("kimlik doğrulama cookie/parmak izi döndürmedi")
print(json.dumps({
    "url": env.get("CONNECT_URL") or "https://" + sys.argv[1],
    "cookie": env["COOKIE"],
    "protocol": sys.argv[2],
    "servercert": env["FINGERPRINT"],
}))' "$server" "$proto" \
  | "$host_app" connect

echo "== durum =="
ifconfig | grep -A2 "^utun" | grep -B1 "inet " | grep -v "^--" || true
echo "Kapatmak için: $host_app stop"
