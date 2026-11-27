#!/bin/sh
# Build equinox and install it for the current user: the app and `eqx` in
# ~/.local/bin, plus a launcher entry and icon. Run `install.sh --uninstall` to remove.
set -eu
cd "$(dirname "$0")/../.."

bin="$HOME/.local/bin"
apps="$HOME/.local/share/applications"
icons="$HOME/.local/share/icons/hicolor/256x256/apps"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$bin/equinox" "$bin/eqx" "$apps/equinox.desktop" "$icons/equinox.png"
    echo "equinox removed (your settings in ~/.config/equinox are kept)"
    exit 0
fi

cargo build --release
install -Dm755 target/release/equinox "$bin/equinox"
install -Dm755 target/release/eqx "$bin/eqx"
install -Dm644 packaging/linux/equinox.png "$icons/equinox.png"
install -Dm644 packaging/linux/equinox.desktop "$apps/equinox.desktop"
# Absolute path, so the launcher works even when ~/.local/bin isn't on the session PATH.
sed -i "s|^Exec=.*|Exec=$bin/equinox|" "$apps/equinox.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$apps" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$HOME/.local/share/icons/hicolor" || true
echo "installed: open equinox from the app launcher, or run 'equinox' / 'eqx'"
echo "needs Easy Effects (flatpak: com.github.wwmm.easyeffects) and parec for the spectrum"
