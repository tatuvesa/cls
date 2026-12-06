#!/usr/bin/env bash
# Run from a Wayland desktop. Keep preview preferences between runs.
set -euo pipefail
cd "$(dirname "$0")/.."
parent=${WAYLAND_DISPLAY:?Run this inside your Wayland session}
[[ $parent == /* ]] || parent="$XDG_RUNTIME_DIR/$parent"
[[ -S $parent ]] || { echo "No parent Wayland socket at $parent" >&2; exit 1; }
cargo build --release --locked
export PATH="$PWD/target/release:$PATH"
preview="$PWD/target/preview"
umask 077
mkdir -p "$preview"
export HOME="$preview/home" XDG_CONFIG_HOME="$preview/config" XDG_STATE_HOME="$preview/state"
export XDG_CACHE_HOME="$preview/cache" XDG_DATA_HOME="$preview/data"
export XDG_RUNTIME_DIR="$(mktemp -d /tmp/cls-preview.XXXXXXXX)"
export HYPRLAND_NO_SD_VARS=1 WAYLAND_DISPLAY="$parent" GDK_BACKEND=wayland GSK_RENDERER=cairo
unset HYPRLAND_INSTANCE_SIGNATURE WAYLAND_SOCKET DISPLAY SESSION_MANAGER DBUS_SESSION_BUS_ADDRESS
mkdir -p "$HOME" "$XDG_CONFIG_HOME/cls" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME"
cd "$HOME"
config="$XDG_CONFIG_HOME/cls/config.toml"
if [[ ! -e $config ]]; then
    cat > "$config" <<'TOML'
# Preview only. No zone shortcuts are assigned.
[zones]
enabled = true
layout = "grid"

[[bars]]
edge = "left"
size = 64
start = ["launcher_button", "workspaces"]
center = ["clock"]
end = []

[[docks]]
hide = "never"
exclusive = true
center_on_screen = true
pinned = ["Alacritty.desktop"]
TOML
fi
cls config check
cls gen >/dev/null
lua="$XDG_RUNTIME_DIR/preview.lua"
cls gen --loader > "$lua"
cat >> "$lua" <<'LUA'

hl.monitor({output="", mode="preferred", position="auto", scale=1.5})
hl.config({xwayland={enabled=false}})
hl.on("hyprland.start", function()
    hl.exec_cmd("cls run")
    hl.exec_cmd("cls settings")
    hl.exec_cmd("if command -v alacritty >/dev/null; then alacritty --title 'CLS preview terminal'; elif command -v kitty >/dev/null; then kitty; fi")
end)
LUA
echo "Preview config: $config"
echo "Private runtime: $XDG_RUNTIME_DIR"
exec dbus-run-session -- Hyprland -c "$lua"
