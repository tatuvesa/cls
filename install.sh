#!/usr/bin/env bash
# CLS (Coasting Larp Shell) interactive installer.
#
# Quick install:
#   curl -fsSL https://raw.githubusercontent.com/tatuvesa/cls/main/install.sh | bash
#
# Options:
#   --yes, -y         Accept defaults without prompting
#   --prefix DIR      Install prefix (default: ~/.local)
#   --repo-dir DIR    Source clone directory (default: ~/Projects/cls)
#   --dry-run         Print what would happen without making changes
#   --uninstall       Remove installed CLS binaries and starter wallpapers
#   --help, -h        Show this help message

set -euo pipefail

REPO_URL="${CLS_REPO_URL:-https://github.com/tatuvesa/cls.git}"
PREFIX="${CLS_PREFIX:-$HOME/.local}"
REPO_DIR="${CLS_REPO_DIR:-$HOME/Projects/cls}"
ASSUME_YES=0
DRY_RUN=0
UNINSTALL=0

# Colours (only when stdout is a terminal)
if [[ -t 1 ]]; then
    BOLD=$'\033[1m'
    DIM=$'\033[2m'
    GREEN=$'\033[32m'
    YELLOW=$'\033[33m'
    RED=$'\033[31m'
    CYAN=$'\033[36m'
    RESET=$'\033[0m'
else
    BOLD="" DIM="" GREEN="" YELLOW="" RED="" CYAN="" RESET=""
fi

info()  { printf '%s==>%s %s\n' "$CYAN$BOLD" "$RESET" "$*"; }
ok()    { printf '%s[ok]%s %s\n' "$GREEN$BOLD" "$RESET" "$*"; }
warn()  { printf '%s[warn]%s %s\n' "$YELLOW$BOLD" "$RESET" "$*" >&2; }
err()   { printf '%s[error]%s %s\n' "$RED$BOLD" "$RESET" "$*" >&2; }

usage() {
    sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        -y|--yes) ASSUME_YES=1; shift ;;
        --prefix) PREFIX="${2:?--prefix requires a path}"; shift 2 ;;
        --repo-dir) REPO_DIR="${2:?--repo-dir requires a path}"; shift 2 ;;
        --dry-run) DRY_RUN=1; shift ;;
        --uninstall) UNINSTALL=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) err "Unknown option: $1"; usage; exit 2 ;;
    esac
done

# Read from /dev/tty when piped through `curl ... | bash`
TTY_IN="/dev/stdin"
if [[ -z "${CLS_STDIN_PROMPTS:-}" && ! -t 0 && -r /dev/tty ]]; then
    TTY_IN="/dev/tty"
fi

ask_yes_no() {
    local prompt="$1" default="${2:-y}" reply
    if [[ $ASSUME_YES -eq 1 ]]; then
        [[ "$default" == "y" ]]
        return
    fi
    local hint="[Y/n]"
    [[ "$default" == "n" ]] && hint="[y/N]"
    while true; do
        printf '%s %s ' "$prompt" "$hint"
        if ! read -r reply < "$TTY_IN"; then
            reply=""
        fi
        reply="${reply:-$default}"
        case "${reply,,}" in
            y|yes) return 0 ;;
            n|no)  return 1 ;;
            *) printf 'Please answer y or n.\n' ;;
        esac
    done
}

ask_choice() {
    local prompt="$1" default="$2" max="$3" reply
    if [[ $ASSUME_YES -eq 1 ]]; then
        printf '%s' "$default"
        return
    fi
    while true; do
        printf '%s [%s]: ' "$prompt" "$default" >&2
        if ! read -r reply < "$TTY_IN"; then
            reply=""
        fi
        reply="${reply:-$default}"
        if [[ "$reply" =~ ^[0-9]+$ ]] && (( reply >= 1 && reply <= max )); then
            printf '%s' "$reply"
            return
        fi
        printf 'Please enter a number between 1 and %s.\n' "$max" >&2
    done
}

run_cmd() {
    if [[ $DRY_RUN -eq 1 ]]; then
        printf '%s[dry-run]%s %s\n' "$DIM" "$RESET" "$*"
    else
        "$@"
    fi
}

if [[ $UNINSTALL -eq 1 ]]; then
    info "Uninstalling CLS from $PREFIX"
    sudo_prefix=()
    [[ ! -w "$PREFIX" && ! -w "$(dirname "$PREFIX")" ]] && sudo_prefix=(sudo)
    run_cmd "${sudo_prefix[@]}" rm -f "$PREFIX/bin/cls" "$PREFIX/bin/cls-settings"
    run_cmd "${sudo_prefix[@]}" rm -rf "$PREFIX/share/cls/wallpapers"
    ok "Removed binaries and starter wallpapers from $PREFIX."
    printf '\nTo finish cleaning up:\n'
    printf '  1. Remove the CLS loader and autostart lines from ~/.config/hypr/hyprland.lua.\n'
    printf '  2. Optionally delete config and state: rm -rf ~/.config/cls ~/.local/state/cls\n'
    exit 0
fi

printf '\n%sCLS — Coasting Larp Shell Installer%s\n' "$BOLD$CYAN" "$RESET"
printf '%sA fast, low-memory Hyprland desktop shell written in Rust + GTK4.%s\n\n' "$DIM" "$RESET"

if [[ "$(uname -s)" != "Linux" ]]; then
    err "CLS targets Linux with Hyprland 0.55+."
    exit 1
fi

# Detect distro
DISTRO_ID="unknown"
DISTRO_LIKE=""
if [[ -r /etc/os-release ]]; then
    # shellcheck disable=SC1091
    source /etc/os-release
    DISTRO_ID="${ID:-unknown}"
    DISTRO_LIKE="${ID_LIKE:-}"
fi

distro_family() {
    case "$DISTRO_ID $DISTRO_LIKE" in
        *arch*|*cachyos*|*endeavouros*|*manjaro*) echo "arch" ;;
        *fedora*|*rhel*) echo "fedora" ;;
        *debian*|*ubuntu*) echo "debian" ;;
        *suse*) echo "suse" ;;
        *) echo "other" ;;
    esac
}

FAMILY="$(distro_family)"
info "Detected distribution: $DISTRO_ID ($FAMILY)"

# ---------------------------------------------------------------------------------------
# 1. Check & optionally install dependencies
# ---------------------------------------------------------------------------------------

have_cmd() { command -v "$1" >/dev/null 2>&1; }

version_ge() {
    # version_ge 1.93.0 1.93
    [[ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" == "$2" ]]
}

check_pkg_config() {
    have_cmd pkg-config && pkg-config --exists gtk4 gtk4-layer-shell-0 libadwaita-1 libpulse libpulse-mainloop-glib 2>/dev/null
}

MISSING_BUILD=0
if ! have_cmd git || ! have_cmd cargo || ! check_pkg_config; then
    MISSING_BUILD=1
fi

if [[ $MISSING_BUILD -eq 1 ]]; then
    warn "Some build dependencies appear to be missing (git, Rust >= 1.93, gtk4, gtk4-layer-shell, libadwaita, libpulse)."
    case "$FAMILY" in
        arch)
            if ask_yes_no "Install required build dependencies with pacman?" "y"; then
                run_cmd sudo pacman -S --needed base-devel git rust gtk4 gtk4-layer-shell libadwaita libpulse
            fi
            ;;
        fedora)
            if ask_yes_no "Install required build dependencies with dnf?" "y"; then
                run_cmd sudo dnf install -y git cargo pkgconf-pkg-config gtk4-devel gtk4-layer-shell-devel libadwaita-devel pulseaudio-libs-devel
            fi
            ;;
        debian)
            if ask_yes_no "Install required build dependencies with apt?" "y"; then
                run_cmd sudo apt-get update
                run_cmd sudo apt-get install -y git pkg-config build-essential libgtk-4-dev libgtk4-layer-shell-dev libadwaita-1-dev libpulse-dev
            fi
            ;;
        *)
            warn "Please install: git, rust >= 1.93, pkg-config, gtk4, gtk4-layer-shell, libadwaita, libpulse."
            ;;
    esac
fi

# Verify Rust >= 1.93
if have_cmd rustc; then
    RUST_VER="$(rustc --version 2>/dev/null | awk '{print $2}' || true)"
    if [[ -z "$RUST_VER" ]]; then
        warn "rustc is installed via rustup, but no default toolchain is configured."
        if have_cmd rustup && ask_yes_no "Configure rustup default stable toolchain now?" "y"; then
            run_cmd rustup default stable
            RUST_VER="$(rustc --version 2>/dev/null | awk '{print $2}' || true)"
        elif [[ $DRY_RUN -eq 0 ]]; then
            err "Run 'rustup default stable' and re-run this script."
            exit 1
        fi
    fi
    if [[ -n "$RUST_VER" ]] && ! version_ge "$RUST_VER" "1.93.0"; then
        warn "Rust $RUST_VER is installed, but CLS requires Rust 1.93 or newer."
        if have_cmd rustup && ask_yes_no "Update Rust toolchain via rustup?" "y"; then
            run_cmd rustup update stable
        elif [[ $DRY_RUN -eq 0 ]]; then
            err "Please install Rust >= 1.93 (https://rustup.rs) and re-run this script."
            exit 1
        fi
    elif [[ -n "$RUST_VER" ]]; then
        ok "Rust $RUST_VER"
    fi
elif [[ $DRY_RUN -eq 0 ]]; then
    warn "Rust (cargo/rustc) not found."
    if ask_yes_no "Install Rust via rustup?" "y"; then
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
        # shellcheck disable=SC1091
        [[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
    else
        err "Rust >= 1.93 is required to build CLS."
        exit 1
    fi
fi

# Check Hyprland
if have_cmd Hyprland; then
    HYPR_VER="$(Hyprland --version 2>/dev/null | head -n1 | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -n1 || true)"
    if [[ -n "$HYPR_VER" ]]; then
        if version_ge "$HYPR_VER" "0.55.0"; then
            ok "Hyprland $HYPR_VER"
        else
            warn "Hyprland $HYPR_VER detected; CLS requires Hyprland 0.55+ with Lua config (hyprland.lua)."
        fi
    fi
else
    warn "Hyprland not found on PATH yet. CLS requires Hyprland 0.55+ with hyprland.lua."
fi

# Optional runtime extras for a complete clean Hyprland desktop
if [[ "$FAMILY" == "arch" ]]; then
    OPTIONAL_PKGS=()
    have_cmd matugen || OPTIONAL_PKGS+=(matugen)
    have_cmd hyprlock || OPTIONAL_PKGS+=(hyprlock)
    have_cmd hyprpolkitagent || [[ -x /usr/lib/hyprpolkitagent/hyprpolkitagent ]] || OPTIONAL_PKGS+=(hyprpolkitagent)
    have_cmd brightnessctl || OPTIONAL_PKGS+=(brightnessctl)
    have_cmd checkupdates || OPTIONAL_PKGS+=(pacman-contrib)
    if [[ ${#OPTIONAL_PKGS[@]} -gt 0 ]]; then
        printf '\n%sRecommended desktop companions (not installed yet):%s %s\n' "$BOLD" "$RESET" "${OPTIONAL_PKGS[*]}"
        printf '%s  matugen = wallpaper colours · hyprlock = lock screen · hyprpolkitagent = auth prompts%s\n' "$DIM" "$RESET"
        if ask_yes_no "Install these recommended packages with pacman?" "n"; then
            run_cmd sudo pacman -S --needed "${OPTIONAL_PKGS[@]}" || warn "Some optional packages could not be installed from official repos; continuing."
        fi
    fi
fi

# ---------------------------------------------------------------------------------------
# 2. Interactive preferences
# ---------------------------------------------------------------------------------------

printf '\n%sInstallation options%s\n' "$BOLD" "$RESET"

# If run from inside an existing CLS repo, build directly from it
if [[ -f "./Cargo.toml" && -d "./crates/cls" && -d "./assets/wallpapers" ]]; then
    SRC_DIR="$(pwd)"
    ok "Using local CLS checkout at $SRC_DIR"
else
    SRC_DIR="$REPO_DIR"
    info "Source directory: $SRC_DIR"
fi

if [[ $ASSUME_YES -eq 0 ]]; then
    printf 'Where should CLS be installed?\n'
    printf '  1) User install: %s (default, no sudo)\n' "$PREFIX"
    printf '  2) System-wide:  /usr/local (requires sudo)\n'
    prefix_pick="$(ask_choice 'Choose install location' 1 2)"
    if [[ "$prefix_pick" == "2" ]]; then
        PREFIX="/usr/local"
    fi
fi

CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/cls"
CONFIG_FILE="$CONFIG_DIR/config.toml"
CREATE_PRESET_CONFIG=0
CHOSEN_BAR="1"
CHOSEN_DOCK="n"
CHOSEN_WALL="night-peaks.jpg"
CHOSEN_MATUGEN="n"
CHOSEN_SCHEME="1"
CHOSEN_RADIUS="14"
CHOSEN_OPACITY="0.55"

if [[ -e "$CONFIG_FILE" ]]; then
    ok "Existing config found at $CONFIG_FILE (will be kept untouched)."
else
    printf '\n%sFirst-time configuration%s\n' "$BOLD" "$RESET"
    printf 'CLS includes a graphical First-Time Setup Wizard (`cls setup`) that launches automatically\n'
    printf 'on first run with live previews, wallpaper thumbnails, bar/dock layout, and colour pickers.\n'
    if ask_yes_no "Configure starter defaults here in the terminal? (No = use the GUI wizard on first start)" "n"; then
        CREATE_PRESET_CONFIG=1
        printf '\nBar layout:\n'
        printf '  1) Floating top bar (default)\n'
        printf '  2) Pills top bar\n'
        printf '  3) Full-width top bar\n'
        printf '  4) Bottom bar\n'
        printf '  5) Vertical left bar\n'
        printf '  6) Minimal (workspaces + clock)\n'
        CHOSEN_BAR="$(ask_choice 'Choose bar layout' 1 6)"

        if ask_yes_no "Enable the bottom app dock (intellihide)?" "n"; then
            CHOSEN_DOCK="y"
        fi

        printf '\nStarter wallpaper:\n'
        printf '  1) Night Peaks (default)\n'
        printf '  2) Misty Forest\n'
        printf '  3) Alpine Clouds\n'
        printf '  4) Summer Fields\n'
        w_pick="$(ask_choice 'Choose wallpaper' 1 4)"
        case "$w_pick" in
            1) CHOSEN_WALL="night-peaks.jpg" ;;
            2) CHOSEN_WALL="misty-forest.jpg" ;;
            3) CHOSEN_WALL="alpine-clouds.jpg" ;;
            4) CHOSEN_WALL="summer-fields.jpg" ;;
        esac

        if have_cmd matugen && ask_yes_no "Use matugen to extract colours from your wallpaper?" "y"; then
            CHOSEN_MATUGEN="y"
        else
            printf '\nBuilt-in colour scheme:\n'
            printf '  1) Ocean (default dark)\n'
            printf '  2) Rose\n'
            printf '  3) Forest\n'
            printf '  4) Amber\n'
            printf '  5) Lavender\n'
            printf '  6) Amoled Noir\n'
            printf '  7) Paper (light)\n'
            CHOSEN_SCHEME="$(ask_choice 'Choose colour scheme' 1 7)"
        fi

        printf '\nCorner rounding:\n'
        printf '  1) Rounded (14 px, default)\n'
        printf '  2) Subtle (8 px)\n'
        printf '  3) Sharp (0 px)\n'
        printf '  4) Soft (20 px)\n'
        r_pick="$(ask_choice 'Choose corner rounding' 1 4)"
        case "$r_pick" in
            1) CHOSEN_RADIUS="14" ;;
            2) CHOSEN_RADIUS="8" ;;
            3) CHOSEN_RADIUS="0" ;;
            4) CHOSEN_RADIUS="20" ;;
        esac

        printf '\nBar transparency:\n'
        printf '  1) Balanced blur (55%% opacity, default)\n'
        printf '  2) Glassy (35%% opacity)\n'
        printf '  3) Nearly solid (85%% opacity)\n'
        printf '  4) Solid (100%% opacity)\n'
        o_pick="$(ask_choice 'Choose bar transparency' 1 4)"
        case "$o_pick" in
            1) CHOSEN_OPACITY="0.55" ;;
            2) CHOSEN_OPACITY="0.35" ;;
            3) CHOSEN_OPACITY="0.85" ;;
            4) CHOSEN_OPACITY="1.00" ;;
        esac
    fi
fi

# ---------------------------------------------------------------------------------------
# 3. Fetch source, build & install
# ---------------------------------------------------------------------------------------

if [[ ! -f "$SRC_DIR/Cargo.toml" ]]; then
    info "Cloning CLS into $SRC_DIR…"
    run_cmd mkdir -p "$(dirname "$SRC_DIR")"
    run_cmd git clone "$REPO_URL" "$SRC_DIR"
elif [[ "$SRC_DIR" == "$REPO_DIR" && -d "$SRC_DIR/.git" ]]; then
    if ask_yes_no "Update existing repo at $SRC_DIR (git pull --ff-only)?" "y"; then
        run_cmd git -C "$SRC_DIR" pull --ff-only || warn "git pull skipped (local changes or detached HEAD); building existing checkout."
    fi
fi

info "Building CLS release binaries (this may take a minute on the first build)…"
run_cmd cargo build --release --locked --manifest-path "$SRC_DIR/Cargo.toml"

BIN_DIR="$PREFIX/bin"
WALL_DIR="$PREFIX/share/cls/wallpapers"
SUDO_INSTALL=()
if [[ "$PREFIX" == "/usr"* && $EUID -ne 0 ]]; then
    SUDO_INSTALL=(sudo)
fi

info "Installing binaries to $BIN_DIR and starter wallpapers to $WALL_DIR…"
run_cmd "${SUDO_INSTALL[@]}" install -Dm755 -t "$BIN_DIR" "$SRC_DIR/target/release/cls" "$SRC_DIR/target/release/cls-settings"
run_cmd "${SUDO_INSTALL[@]}" install -Dm644 -t "$WALL_DIR" "$SRC_DIR"/assets/wallpapers/*
ok "Installed cls and cls-settings."

if [[ ":$PATH:" != *":$BIN_DIR:"* ]]; then
    warn "$BIN_DIR is not currently in your PATH. Add this to your shell profile (~/.bashrc, ~/.zshrc, etc.):"
    printf '    export PATH="%s:$PATH"\n' "$BIN_DIR"
fi

# ---------------------------------------------------------------------------------------
# 4. Write starter config (if user opted into terminal defaults) & generate cls.lua
# ---------------------------------------------------------------------------------------

write_starter_config() {
    local surface="#12131a" on_surface="#e4e2ec" muted="#8f8d9c" primary="#a6c8ff" on_primary="#0b1d33" urgent="#ffb4ab" outline="#ffffff" mode="system"
    case "$CHOSEN_SCHEME" in
        2) surface="#1a1215"; on_surface="#f0dee3"; muted="#a08a90"; primary="#ffb1c8"; on_primary="#3d0f20" ;;
        3) surface="#111611"; on_surface="#dfe5d9"; muted="#8b9586"; primary="#a6d394"; on_primary="#11380a" ;;
        4) surface="#17130e"; on_surface="#ede1d5"; muted="#9d9185"; primary="#ffb870"; on_primary="#3b2000" ;;
        5) surface="#14121a"; on_surface="#e6e0ee"; muted="#948d9f"; primary="#cfbcff"; on_primary="#2a1660" ;;
        6) surface="#000000"; on_surface="#f2f2f2"; muted="#8a8a8a"; primary="#ffffff"; on_primary="#000000"; urgent="#ff6b6b" ;;
        7) surface="#f7f5fb"; on_surface="#1b1b21"; muted="#6d6a78"; primary="#3d5ba9"; on_primary="#ffffff"; urgent="#ba1a1a"; outline="#000000"; mode="light" ;;
    esac

    local bar_edge="top" bar_style="floating" widget_style="plain" no_bg="false" bar_size="38" square="false"
    [[ "$CHOSEN_RADIUS" == "0" ]] && square="true"
    local bar_widgets=""
    case "$CHOSEN_BAR" in
        2) widget_style="pills" ;;
        3) bar_style="full" ;;
        4) bar_edge="bottom" ;;
        5) bar_edge="left"; bar_style="full"; bar_size="44"
           bar_widgets=$'start = ["launcher_button", "workspaces"]\ncenter = []\nend = ["tray", "network", "audio", "battery", "clock", "control_center"]' ;;
        6) no_bg="true"
           bar_widgets=$'start = ["workspaces"]\ncenter = []\nend = ["clock", "control_center"]' ;;
    esac

    local dock_block=""
    if [[ "$CHOSEN_DOCK" == "y" ]]; then
        dock_block=$'\n[[docks]]\nname = "dock"\nedge = "bottom"\nhide = "intellihide"\n'
    fi

    local matugen_enabled="false"
    [[ "$CHOSEN_MATUGEN" == "y" ]] && matugen_enabled="true"

    if [[ $DRY_RUN -eq 1 ]]; then
        info "[dry-run] Would write starter config to $CONFIG_FILE"
        return
    fi
    mkdir -p "$CONFIG_DIR"
    cat > "$CONFIG_FILE" <<EOF
# Generated by CLS installer. Edit anytime with \`cls settings\` or \`cls setup\`.
[theme]
mode = "$mode"
surface = "$surface"
on_surface = "$on_surface"
muted = "$muted"
primary = "$primary"
on_primary = "$on_primary"
urgent = "$urgent"
outline = "$outline"
radius = $CHOSEN_RADIUS

[matugen]
enabled = $matugen_enabled

[wallpaper]
default = "$WALL_DIR/$CHOSEN_WALL"

[[bars]]
name = "main"
edge = "$bar_edge"
style = "$bar_style"
size = $bar_size
opacity = $CHOSEN_OPACITY
no_background = $no_bg
square_corners = $square
widget_style = "$widget_style"
$bar_widgets
$dock_block
EOF
    ok "Wrote starter config to $CONFIG_FILE"
}

if [[ $CREATE_PRESET_CONFIG -eq 1 ]]; then
    write_starter_config
fi

info "Generating Hyprland Lua snippet (~/.config/cls/hypr/cls.lua)…"
run_cmd "$BIN_DIR/cls" gen >/dev/null
ok "Generated $CONFIG_DIR/hypr/cls.lua"

# ---------------------------------------------------------------------------------------
# 5. Optional Hyprland config hookup (with backup, strictly opt-in)
# ---------------------------------------------------------------------------------------

HYPR_LUA="${XDG_CONFIG_HOME:-$HOME/.config}/hypr/hyprland.lua"
LOADER_BLOCK=$(cat <<EOF

-- CLS (Coasting Larp Shell)
local cls_dir = os.getenv("XDG_CONFIG_HOME")
if not cls_dir or cls_dir == "" then cls_dir = os.getenv("HOME") .. "/.config" end
local cls_ok, cls_err = pcall(dofile, cls_dir .. "/cls/hypr/cls.lua")
if not cls_ok then
	hl.notification.create({ text = "CLS: " .. tostring(cls_err) .. " (run \`cls gen\`)", timeout = 8000 })
end

hl.on("hyprland.start", function()
	hl.exec_cmd("$BIN_DIR/cls run")
end)
EOF
)

printf '\n%sHyprland integration%s\n' "$BOLD" "$RESET"
if [[ -f "$HYPR_LUA" ]]; then
    if grep -q 'cls/hypr/cls\.lua' "$HYPR_LUA"; then
        ok "$HYPR_LUA already loads cls.lua."
    else
        printf 'To enable CLS keybinds, blur, per-monitor workspaces, and autostart, append the\n'
        printf 'loader snippet to the end of %s.\n' "$HYPR_LUA"
        if ask_yes_no "Back up $HYPR_LUA and append the CLS loader + autostart now?" "n"; then
            backup="$HYPR_LUA.bak.$(date +%Y%m%d-%H%M%S)"
            run_cmd cp "$HYPR_LUA" "$backup"
            if [[ $DRY_RUN -eq 1 ]]; then
                printf '%s[dry-run]%s Would append CLS loader to %s\n' "$DIM" "$RESET" "$HYPR_LUA"
            else
                printf '%s\n' "$LOADER_BLOCK" >> "$HYPR_LUA"
            fi
            ok "Backed up to $backup and updated $HYPR_LUA."
        else
            printf '\nPaste these lines at the END of %s:\n%s\n' "$HYPR_LUA" "$LOADER_BLOCK"
        fi
    fi
else
    warn "$HYPR_LUA was not found."
    printf 'CLS requires Hyprland 0.55+ configured via hyprland.lua.\n'
    printf 'Once you have %s, paste these lines at the end of it:\n%s\n' "$HYPR_LUA" "$LOADER_BLOCK"
fi

# ---------------------------------------------------------------------------------------
# 6. Summary & optional launch
# ---------------------------------------------------------------------------------------

printf '\n%sCLS is installed!%s\n' "$GREEN$BOLD" "$RESET"
printf '  Start the shell:      %s/cls run\n' "$BIN_DIR"
printf '  Guided setup wizard:  %s/cls setup\n' "$BIN_DIR"
printf '  Full settings app:    %s/cls settings   (or SUPER + ,)\n' "$BIN_DIR"
printf '  App launcher:         SUPER + Space\n\n'

if [[ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" && $DRY_RUN -eq 0 ]]; then
    if ask_yes_no "Reload Hyprland and start CLS now?" "n"; then
        hyprctl reload >/dev/null 2>&1 || true
        setsid -f "$BIN_DIR/cls" run >/dev/null 2>&1
        if [[ $CREATE_PRESET_CONFIG -eq 1 ]]; then
            ok "CLS started! Run \`cls setup\` anytime to tweak your setup."
        else
            ok "CLS started! The First-Time Setup Wizard will open shortly."
        fi
    fi
fi
