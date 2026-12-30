#!/bin/bash
# Installs solocast-led for the current user, or removes it with --uninstall.
# Only the udev rule (permission to use the microphone's lighting) needs sudo.
set -euo pipefail
cd "$(dirname "$0")"

if [ "$EUID" -eq 0 ]; then
    echo "Run this without sudo; it asks for your password when needed." >&2
    exit 1
fi

APP_ID=io.github.solocast_led
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
BIN="$HOME/.local/bin/solocast-led"
UNIT="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/solocast-led.service"
DESKTOP="$DATA/applications/$APP_ID.desktop"
ICON="$DATA/icons/hicolor/scalable/apps/$APP_ID.svg"
RULE=/etc/udev/rules.d/70-solocast-led.rules

reload_udev() {
    sudo udevadm control --reload
    sudo udevadm trigger --action=change --subsystem-match=hidraw
}

if [ "${1:-}" = "--uninstall" ]; then
    systemctl --user disable --now solocast-led.service 2>/dev/null || true
    rm -f "$BIN" "$UNIT" "$DESKTOP" "$ICON"
    systemctl --user daemon-reload
    sudo rm -f "$RULE"
    reload_udev
    echo "Removed. Your settings are still in ~/.config/solocast-led."
    exit 0
elif [ $# -gt 0 ]; then
    echo "Usage: $0 [--uninstall]" >&2
    exit 1
fi

cargo build --release --locked

install -Dm755 target/release/solocast-led "$BIN"
install -Dm644 packaging/solocast-led.service "$UNIT"
install -Dm644 "assets/$APP_ID.svg" "$ICON"
install -d "$(dirname "$DESKTOP")"
sed "s|@BIN@|$BIN|" "packaging/$APP_ID.desktop" > "$DESKTOP"

systemctl --user daemon-reload
# Use the new version right away if the service was already running.
systemctl --user try-restart solocast-led.service

sudo install -Dm644 packaging/70-solocast-led.rules "$RULE"
reload_udev

echo
echo "Installed. Open 'SoloCast LED' from your app menu, or run: solocast-led gui"
echo "To keep the lighting on without the window:"
echo "  systemctl --user enable --now solocast-led.service"
