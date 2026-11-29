#!/usr/bin/env bash
# #276: baut den Integrationstest und führt den Tray-Test im Sway-Container aus (lokal und in CI gleich).
# Aufruf aus desktop/: tests/compositor/tray-container.sh [weitere cargo-Optionen, z. B. --release --locked]
set -euo pipefail
cd "$(dirname "$0")/../.."
TEST=$(cargo test "$@" --test integration --no-run --message-format=json | sed -n 's/.*"executable":"\([^"]*integration[^"]*\)".*/\1/p' | tail -1)
[ -x "$TEST" ] || { echo "Testbinärdatei nicht gefunden"; exit 1; }
docker build -q -t tippkraft-sway-test -f tests/compositor/Dockerfile.sway tests/compositor > /dev/null
# Der Test kennt den Pfad zu tippkraft und sein Temp-Verzeichnis absolut: target unter demselben Pfad einbinden.
# Die Testtastatur entsteht über /dev/uinput, ihr event-Gerät erscheint in /dev/input (Major 13).
target=$(dirname "$(dirname "$(dirname "$TEST")")")
docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp --group-add "$(stat -c %g /dev/uinput)" \
  --device /dev/uinput -v /dev/input:/dev/input --device-cgroup-rule='c 13:* rmw' \
  -v "$target:$target" -v "$PWD/tests/compositor/tray.sh:/test/tray.sh:ro" \
  --entrypoint /test/tray.sh tippkraft-sway-test "$TEST"
