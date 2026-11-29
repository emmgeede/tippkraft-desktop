#!/usr/bin/env bash
# #276: baut den Integrationstest und führt den Tray-Test im Sway-Container aus (lokal und in CI gleich).
# Aufruf aus desktop/: tests/compositor/tray-container.sh [weitere cargo-Optionen, z. B. --release --locked]
set -euo pipefail
cd "$(dirname "$0")/../.."
TEST=$(cargo test "$@" --test integration --no-run --message-format=json | sed -n 's/.*"executable":"\([^"]*integration[^"]*\)".*/\1/p' | tail -1)
[ -x "$TEST" ] || { echo "Testbinärdatei nicht gefunden"; exit 1; }
docker build -q -t tippkraft-sway-test -f tests/compositor/Dockerfile.sway tests/compositor > /dev/null
# Der Test kennt den Pfad zu tippkraft und sein Temp-Verzeichnis absolut: target unter demselben Pfad einbinden.
# Die Testtastatur entsteht über /dev/uinput, ihr event-Gerät erscheint in /dev/input (Major 13). Die Nummer ist vorher
# unbekannt, deshalb ganz /dev/input; im Container öffnet nur der Test sein eigenes Gerät (siehe README).
# Ganzes target-Verzeichnis: neuere Cargo-Versionen legen die Testbinärdatei unter target/<profil>/build/… ab
target=$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
# dbus-daemon braucht einen passwd-Eintrag für die Nutzer-ID des Hosts (in CI 1001, im Image nur 1000)
pw=$(mktemp)
trap 'rm -f "$pw"' EXIT
printf 'root:x:0:0::/root:/bin/sh\ntester:x:%s:%s::/tmp:/bin/sh\n' "$(id -u)" "$(id -g)" > "$pw"
chmod 644 "$pw"
docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp --group-add "$(stat -c %g /dev/uinput)" \
  --device /dev/uinput -v /dev/input:/dev/input --device-cgroup-rule='c 13:* rmw' \
  -v "$pw:/etc/passwd:ro" -v "$target:$target" -v "$PWD/tests/compositor/tray.sh:/test/tray.sh:ro" \
  --entrypoint /test/tray.sh tippkraft-sway-test "$TEST"
