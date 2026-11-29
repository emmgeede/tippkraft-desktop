#!/usr/bin/env bash
# F13/#276: Tray-Test in eigener Sway- und D-Bus-Sitzung, damit nie ein Tray-Symbol in der echten Sitzung erscheint.
# Aufruf im Container über tray-container.sh (siehe README), Argument: die gebaute Integrationstest-Binärdatei.
set -euo pipefail
TEST=$(realpath "${1:?Pfad zur Integrationstest-Binärdatei (cargo test --test integration --no-run)}")

export XDG_RUNTIME_DIR=$(mktemp -d)
chmod 700 "$XDG_RUNTIME_DIR"
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
unset NIRI_SOCKET HYPRLAND_INSTANCE_SIGNATURE WAYLAND_DISPLAY SWAYSOCK DBUS_SESSION_BUS_ADDRESS
printf 'output HEADLESS-1 resolution 1024x768\n' > "$XDG_RUNTIME_DIR/config"

sway -c "$XDG_RUNTIME_DIR/config" > "$XDG_RUNTIME_DIR/sway.log" 2>&1 &
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
for _ in $(seq 100); do compgen -G "$XDG_RUNTIME_DIR/wayland-[0-9]" > /dev/null && break; sleep 0.1; done
sock=$(compgen -G "$XDG_RUNTIME_DIR/wayland-[0-9]") || { cat "$XDG_RUNTIME_DIR/sway.log"; exit 1; }
export WAYLAND_DISPLAY=$(basename "$sock")

# Ohne Eingabegerät hat der Sitz keine Tastatur, tippkraft liest die Tastaturbelegung aber darüber.
# Eine virtuelle Wayland-Tastatur (wtype) bleibt bis zum Ende stehen; sie tippt erst danach ein Umschalt.
wtype -s 600000 -k Shift_L &
sleep 0.5

# Kennzeichen für den Test: nur hier, in eigener Sway- und D-Bus-Sitzung, darf er ein Tray-Symbol anmelden
TIPPKRAFT_TRAY_TEST_BUS=1 dbus-run-session -- "$TEST" --ignored --exact tray_meldet_sich_an_und_linksklick_pausiert_f13_ac1_ac4
