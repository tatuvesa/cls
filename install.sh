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
    cat <<'EOF'
CLS (Coasting Larp Shell) interactive installer.

Quick install:
  curl -fsSL https://raw.githubusercontent.com/tatuvesa/cls/main/install.sh | bash

Options:
  --yes, -y         Accept defaults without prompting
  --prefix DIR      Install prefix (default: ~/.local)
  --repo-dir DIR    Source clone directory (default: ~/Projects/cls)
  --dry-run         Print what would happen without making changes
  --uninstall       Remove installed CLS binaries and starter wallpapers
  --help, -h        Show this help message
EOF
}

have_cmd() { command -v "$1" >/dev/null 2>&1; }

version_ge() {
    [[ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" == "$2" ]]
}

check_pkg_config() {
    have_cmd pkg-config && pkg-config --exists gtk4 gtk4-layer-shell-0 libadwaita-1 libpulse libpulse-mainloop-glib 2>/dev/null
}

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

# Run a command that may prompt on stdin (pacman, sudo, rustup, git, ...).
# When invoked via `curl ... | bash`, attach /dev/tty so interactive prompts
# read from the user's terminal instead of the script pipe / EOF.
run_interactive() {
    if [[ $DRY_RUN -eq 1 ]]; then
        printf '%s[dry-run]%s %s\n' "$DIM" "$RESET" "$*"
    elif [[ "$TTY_IN" == "/dev/tty" ]]; then
        "$@" < /dev/tty
    else
        "$@"
    fi
}

sudo_cmd() {
    if [[ $EUID -eq 0 ]]; then
        run_interactive "$@"
    elif have_cmd sudo; then
        run_interactive sudo "$@"
    else
        err "sudo is required to run: $*"
        return 1
    fi
}

install_pkgs() {
    [[ $# -eq 0 ]] && return 0
    case "$FAMILY" in
        arch)
            local flags=(--needed)
            [[ $ASSUME_YES -eq 1 ]] && flags+=(--noconfirm)
            sudo_cmd pacman -S "${flags[@]}" "$@"
            ;;
        fedora) sudo_cmd dnf install -y "$@" ;;
        debian) sudo_cmd apt-get install -y "$@" ;;
        *)      warn "Install manually for your distro: $*" ;;
    esac
}

distro_family() {
    case "$DISTRO_ID $DISTRO_LIKE" in
        *arch*|*cachyos*|*endeavouros*|*manjaro*) echo "arch" ;;
        *fedora*|*rhel*) echo "fedora" ;;
        *debian*|*ubuntu*) echo "debian" ;;
        *suse*) echo "suse" ;;
        *) echo "other" ;;
    esac
}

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

    local bar_edge="top" bar_style="floating" widget_style="plain" no_bg="false" bar_size="38" square="false" pill_radius="999"
    if [[ "$CHOSEN_RADIUS" == "0" ]]; then
        square="true"
        pill_radius="0"
    fi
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

    local term_prefix=""
    case "$CHOSEN_TERM" in
        ghostty)   term_prefix="ghostty -e" ;;
        kitty)     term_prefix="kitty" ;;
        foot)      term_prefix="foot" ;;
        alacritty) term_prefix="alacritty -e" ;;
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
pill_radius = $pill_radius
sync_gtk_color_scheme = true

[greeter]
match_theme_radius = true
square_corners = $square

[matugen]
enabled = $matugen_enabled
gtk_colors = true

[launcher]
terminal = "$term_prefix"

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

main() {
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
if [[ -z "${CLS_STDIN_PROMPTS:-}" && ! -t 0 ]] && (: < /dev/tty) 2>/dev/null; then
    TTY_IN="/dev/tty"
fi

if [[ $UNINSTALL -eq 1 ]]; then
    info "Uninstalling CLS from $PREFIX"
    if [[ ! -w "$PREFIX" && ! -w "$(dirname "$PREFIX")" ]]; then
        sudo_cmd rm -f "$PREFIX/bin/cls" "$PREFIX/bin/cls-settings" "$PREFIX/bin/cls-greeter"
        sudo_cmd rm -rf "$PREFIX/share/cls/wallpapers"
    else
        run_cmd rm -f "$PREFIX/bin/cls" "$PREFIX/bin/cls-settings" "$PREFIX/bin/cls-greeter"
        run_cmd rm -rf "$PREFIX/share/cls/wallpapers"
    fi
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

FAMILY="$(distro_family)"
info "Detected distribution: $DISTRO_ID ($FAMILY)"

# ---------------------------------------------------------------------------------------
# 1. Check & optionally install build dependencies
# ---------------------------------------------------------------------------------------

# Pick up an existing rustup installation even in non-login shells
if ! have_cmd cargo && [[ -f "$HOME/.cargo/env" ]]; then
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi

MISSING_BUILD=0
if ! have_cmd git || ! have_cmd cargo || ! check_pkg_config; then
    MISSING_BUILD=1
fi

if [[ $MISSING_BUILD -eq 1 ]]; then
    warn "Some build dependencies appear to be missing (git, Rust >= 1.93, gtk4, gtk4-layer-shell, libadwaita, libpulse)."
    case "$FAMILY" in
        arch)
            if ask_yes_no "Install required build dependencies with pacman?" "y"; then
                local arch_build_pkgs=(base-devel git gtk4 gtk4-layer-shell libadwaita libpulse)
                if ! have_cmd cargo && ! have_cmd rustup; then
                    arch_build_pkgs+=(rust)
                fi
                install_pkgs "${arch_build_pkgs[@]}"
            fi
            ;;
        fedora)
            if ask_yes_no "Install required build dependencies with dnf?" "y"; then
                local fedora_build_pkgs=(git pkgconf-pkg-config gtk4-devel gtk4-layer-shell-devel libadwaita-devel pulseaudio-libs-devel)
                if ! have_cmd cargo && ! have_cmd rustup; then
                    fedora_build_pkgs+=(cargo)
                fi
                install_pkgs "${fedora_build_pkgs[@]}"
            fi
            ;;
        debian)
            if ask_yes_no "Install required build dependencies with apt?" "y"; then
                sudo_cmd apt-get update
                install_pkgs git pkg-config build-essential libgtk-4-dev libgtk4-layer-shell-dev libadwaita-1-dev libpulse-dev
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
            run_interactive rustup default stable
            RUST_VER="$(rustc --version 2>/dev/null | awk '{print $2}' || true)"
        elif [[ $DRY_RUN -eq 0 ]]; then
            err "Run 'rustup default stable' and re-run this script."
            exit 1
        fi
    fi
    if [[ -n "$RUST_VER" ]] && ! version_ge "$RUST_VER" "1.93.0"; then
        warn "Rust $RUST_VER is installed, but CLS requires Rust 1.93 or newer."
        if have_cmd rustup && ask_yes_no "Update Rust toolchain via rustup?" "y"; then
            run_interactive rustup update stable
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

# ---------------------------------------------------------------------------------------
# 2. Choose default apps, polkit agent & companions
# ---------------------------------------------------------------------------------------

printf '\n%sDefault desktop apps & polkit agent%s\n' "$BOLD" "$RESET"
printf '%sCLS auto-themes GTK4/GTK3 apps (Nautilus, polkit-gnome, Loupe, …) and terminals (Ghostty, Kitty, Foot).%s\n' "$DIM" "$RESET"

CHOSEN_FM="nautilus"
CHOSEN_TERM="ghostty"
CHOSEN_POLKIT="polkit-gnome"
INSTALL_APPS=()

if [[ $ASSUME_YES -eq 0 ]]; then
    printf '\nFile manager:\n'
    printf '  1) Nautilus (default — GTK4/Libadwaita, auto-themed)\n'
    printf '  2) Thunar (lightweight GTK3, auto-themed)\n'
    printf '  3) Dolphin (Qt6)\n'
    printf '  4) Yazi (fast Rust terminal file manager)\n'
    printf '  5) Keep current / skip\n'
    fm_pick="$(ask_choice 'Choose default file manager' 1 5)"
    case "$fm_pick" in
        1) CHOSEN_FM="nautilus" ;;
        2) CHOSEN_FM="thunar" ;;
        3) CHOSEN_FM="dolphin" ;;
        4) CHOSEN_FM="yazi" ;;
        5) CHOSEN_FM="" ;;
    esac

    printf '\nTerminal emulator:\n'
    printf '  1) Ghostty (default — GTK4 chrome, auto-themed)\n'
    printf '  2) Kitty (GPU-accelerated, auto-themed)\n'
    printf '  3) Foot (ultra-light Wayland, auto-themed)\n'
    printf '  4) Alacritty\n'
    printf '  5) Keep current / skip\n'
    term_pick="$(ask_choice 'Choose default terminal' 1 5)"
    case "$term_pick" in
        1) CHOSEN_TERM="ghostty" ;;
        2) CHOSEN_TERM="kitty" ;;
        3) CHOSEN_TERM="foot" ;;
        4) CHOSEN_TERM="alacritty" ;;
        5) CHOSEN_TERM="" ;;
    esac

    printf '\nPolkit authentication agent (password prompts for system actions):\n'
    printf '  1) GNOME Polkit Agent (default — GTK3, auto-themed with CLS colours)\n'
    printf '  2) hyprpolkitagent (Hyprland native Qt6)\n'
    printf '  3) Keep current / skip\n'
    pk_pick="$(ask_choice 'Choose polkit agent' 1 3)"
    case "$pk_pick" in
        1) CHOSEN_POLKIT="polkit-gnome" ;;
        2) CHOSEN_POLKIT="hyprpolkitagent" ;;
        3) CHOSEN_POLKIT="" ;;
    esac
fi

# Collect missing packages for chosen apps
if [[ -n "$CHOSEN_FM" ]] && ! have_cmd "$CHOSEN_FM"; then
    INSTALL_APPS+=("$CHOSEN_FM")
    [[ "$CHOSEN_FM" == "nautilus" ]] && INSTALL_APPS+=(gvfs)
fi
if [[ -n "$CHOSEN_TERM" ]] && ! have_cmd "$CHOSEN_TERM"; then
    INSTALL_APPS+=("$CHOSEN_TERM")
fi
if [[ "$CHOSEN_POLKIT" == "polkit-gnome" ]]; then
    if [[ ! -x /usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1 \
       && ! -x /usr/libexec/polkit-gnome-authentication-agent-1 \
       && ! -x /usr/lib/policykit-1-gnome/polkit-gnome-authentication-agent-1 ]]; then
        case "$FAMILY" in
            arch)   INSTALL_APPS+=(polkit-gnome) ;;
            fedora) INSTALL_APPS+=(polkit-gnome) ;;
            debian) INSTALL_APPS+=(policykit-1-gnome) ;;
        esac
    fi
elif [[ "$CHOSEN_POLKIT" == "hyprpolkitagent" ]]; then
    if ! have_cmd hyprpolkitagent && [[ ! -x /usr/lib/hyprpolkitagent/hyprpolkitagent ]]; then
        INSTALL_APPS+=(hyprpolkitagent)
    fi
fi

if [[ ${#INSTALL_APPS[@]} -gt 0 && "$FAMILY" != "other" ]]; then
    printf '\nSelected apps not yet installed: %s\n' "${INSTALL_APPS[*]}"
    if ask_yes_no "Install these selected apps now?" "y"; then
        install_pkgs "${INSTALL_APPS[@]}" || warn "Some packages were not found in your configured repos; continuing."
    fi
fi

# Optional clean-desktop companions (GTK4 apps + screenshot/clipboard utilities)
OPTIONAL_PKGS=()
case "$FAMILY" in
    arch)
        have_cmd fastfetch || OPTIONAL_PKGS+=(fastfetch)
        have_cmd btop || OPTIONAL_PKGS+=(btop)
        have_cmd matugen || OPTIONAL_PKGS+=(matugen)
        have_cmd hyprlock || OPTIONAL_PKGS+=(hyprlock)
        have_cmd brightnessctl || OPTIONAL_PKGS+=(brightnessctl)
        have_cmd grim || OPTIONAL_PKGS+=(grim)
        have_cmd slurp || OPTIONAL_PKGS+=(slurp)
        have_cmd wl-copy || OPTIONAL_PKGS+=(wl-clipboard)
        have_cmd notify-send || OPTIONAL_PKGS+=(libnotify)
        have_cmd xdg-open || OPTIONAL_PKGS+=(xdg-utils)
        have_cmd loupe || OPTIONAL_PKGS+=(loupe)
        have_cmd gnome-text-editor || OPTIONAL_PKGS+=(gnome-text-editor)
        have_cmd checkupdates || OPTIONAL_PKGS+=(pacman-contrib)
        ;;
    fedora)
        have_cmd fastfetch || OPTIONAL_PKGS+=(fastfetch)
        have_cmd btop || OPTIONAL_PKGS+=(btop)
        have_cmd brightnessctl || OPTIONAL_PKGS+=(brightnessctl)
        have_cmd grim || OPTIONAL_PKGS+=(grim)
        have_cmd slurp || OPTIONAL_PKGS+=(slurp)
        have_cmd wl-copy || OPTIONAL_PKGS+=(wl-clipboard)
        have_cmd notify-send || OPTIONAL_PKGS+=(libnotify)
        have_cmd xdg-open || OPTIONAL_PKGS+=(xdg-utils)
        ;;
    debian)
        have_cmd fastfetch || OPTIONAL_PKGS+=(fastfetch)
        have_cmd btop || OPTIONAL_PKGS+=(btop)
        have_cmd brightnessctl || OPTIONAL_PKGS+=(brightnessctl)
        have_cmd grim || OPTIONAL_PKGS+=(grim)
        have_cmd slurp || OPTIONAL_PKGS+=(slurp)
        have_cmd wl-copy || OPTIONAL_PKGS+=(wl-clipboard)
        have_cmd notify-send || OPTIONAL_PKGS+=(libnotify-bin)
        have_cmd xdg-open || OPTIONAL_PKGS+=(xdg-utils)
        ;;
esac
if [[ ${#OPTIONAL_PKGS[@]} -gt 0 ]]; then
    printf '\n%sRecommended clean-desktop companions (not installed yet):%s %s\n' "$BOLD" "$RESET" "${OPTIONAL_PKGS[*]}"
    printf '%s  fastfetch/btop = themed terminal tools · matugen = wallpaper colours · grim/slurp/wl-clipboard = screenshots · hyprlock = lock%s\n' "$DIM" "$RESET"
    if ask_yes_no "Install these recommended companions now?" "y"; then
        install_pkgs "${OPTIONAL_PKGS[@]}" || warn "Some optional packages could not be installed; continuing."
    fi
fi

# ---------------------------------------------------------------------------------------
# 3. Install location & optional starter defaults
# ---------------------------------------------------------------------------------------

printf '\n%sInstallation options%s\n' "$BOLD" "$RESET"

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
# 4. Fetch source, build & install
# ---------------------------------------------------------------------------------------

if [[ ! -f "$SRC_DIR/Cargo.toml" ]]; then
    info "Cloning CLS into $SRC_DIR…"
    run_cmd mkdir -p "$(dirname "$SRC_DIR")"
    run_interactive git clone "$REPO_URL" "$SRC_DIR"
elif [[ "$SRC_DIR" == "$REPO_DIR" && -d "$SRC_DIR/.git" ]]; then
    if ask_yes_no "Update existing repo at $SRC_DIR (git pull --ff-only)?" "y"; then
        run_interactive git -C "$SRC_DIR" pull --ff-only || warn "git pull skipped (local changes or detached HEAD); building existing checkout."
    fi
fi

info "Building CLS release binaries (this may take a minute on the first build)…"
run_cmd cargo build --release --locked --manifest-path "$SRC_DIR/Cargo.toml"

BIN_DIR="$PREFIX/bin"
WALL_DIR="$PREFIX/share/cls/wallpapers"

info "Installing binaries to $BIN_DIR and starter wallpapers to $WALL_DIR…"
if [[ "$PREFIX" == "/usr"* && $EUID -ne 0 ]]; then
    sudo_cmd install -Dm755 -t "$BIN_DIR" "$SRC_DIR/target/release/cls" "$SRC_DIR/target/release/cls-settings" "$SRC_DIR/target/release/cls-greeter"
    sudo_cmd install -Dm644 -t "$WALL_DIR" "$SRC_DIR"/assets/wallpapers/*
else
    run_cmd install -Dm755 -t "$BIN_DIR" "$SRC_DIR/target/release/cls" "$SRC_DIR/target/release/cls-settings" "$SRC_DIR/target/release/cls-greeter"
    run_cmd install -Dm644 -t "$WALL_DIR" "$SRC_DIR"/assets/wallpapers/*
fi
ok "Installed cls, cls-settings, and cls-greeter."

if [[ ":$PATH:" != *":$BIN_DIR:"* ]]; then
    warn "$BIN_DIR is not currently in your PATH. Add this to your shell profile (~/.bashrc, ~/.zshrc, etc.):"
    printf '    export PATH="%s:$PATH"\n' "$BIN_DIR"
fi

# ---------------------------------------------------------------------------------------
# 5. Write starter config, set default apps, link themes & generate cls.lua
# ---------------------------------------------------------------------------------------

if [[ $CREATE_PRESET_CONFIG -eq 1 ]]; then
    write_starter_config
elif [[ ! -e "$CONFIG_FILE" && $DRY_RUN -eq 0 ]]; then
    # Clear any stale setup-done marker when starting fresh without a config.toml so the
    # graphical First-Time Setup Wizard is guaranteed to open automatically on first `cls run`.
    rm -f "${XDG_STATE_HOME:-$HOME/.local/state}/cls/setup-done"
fi

# Configure XDG default terminal & file manager when chosen and installed
XDG_CFG="${XDG_CONFIG_HOME:-$HOME/.config}"
if [[ -n "$CHOSEN_TERM" && $DRY_RUN -eq 0 ]]; then
    term_desktop=""
    case "$CHOSEN_TERM" in
        ghostty)   term_desktop="com.mitchellh.ghostty.desktop" ;;
        kitty)     term_desktop="kitty.desktop" ;;
        foot)      term_desktop="foot.desktop" ;;
        alacritty) term_desktop="Alacritty.desktop" ;;
    esac
    if [[ -n "$term_desktop" ]]; then
        mkdir -p "$XDG_CFG"
        term_list="$XDG_CFG/xdg-terminals.list"
        if [[ ! -f "$term_list" ]] || ! grep -qxF "$term_desktop" "$term_list"; then
            { printf '%s\n' "$term_desktop"; [[ -f "$term_list" ]] && cat "$term_list"; } > "$term_list.tmp"
            mv "$term_list.tmp" "$term_list"
        fi
    fi
fi

if [[ -n "$CHOSEN_FM" && $DRY_RUN -eq 0 ]] && have_cmd xdg-mime && have_cmd "$CHOSEN_FM"; then
    fm_desktop=""
    case "$CHOSEN_FM" in
        nautilus) fm_desktop="org.gnome.Nautilus.desktop" ;;
        thunar)   fm_desktop="thunar.desktop" ;;
        dolphin)  fm_desktop="org.kde.dolphin.desktop" ;;
        yazi)     fm_desktop="yazi.desktop" ;;
    esac
    if [[ -n "$fm_desktop" ]]; then
        xdg-mime default "$fm_desktop" inode/directory >/dev/null 2>&1 || true
    fi
fi

# Automatically hook up GTK4, GTK3 (polkit-gnome, Thunar), Fastfetch, btop, and terminal theming
printf '\n%sApp theming%s\n' "$BOLD" "$RESET"
if ask_yes_no "Automatically link GTK4 (Nautilus, Loupe), GTK3 (polkit-gnome), Fastfetch, btop, and terminal themes to CLS?" "y"; then
    if [[ "$CHOSEN_TERM" == "ghostty" || "$CHOSEN_TERM" == "kitty" || "$CHOSEN_TERM" == "foot" ]]; then
        run_cmd "$BIN_DIR/cls" theme link --terminal "$CHOSEN_TERM"
    else
        run_cmd "$BIN_DIR/cls" theme link
    fi
    ok "Linked app themes (GTK4, GTK3, Fastfetch, btop, and terminal configs)."
fi

# Optionally run CLS-themed fastfetch when opening an interactive terminal (skipped if already present)
if have_cmd fastfetch && [[ $DRY_RUN -eq 0 ]]; then
    user_shell="$(basename "${SHELL:-}")"
    shell_rc=""
    ff_snippet=""
    case "$user_shell" in
        fish)
            shell_rc="$XDG_CFG/fish/config.fish"
            ff_snippet=$'\n# CLS fastfetch\nif status is-interactive; and command -q fastfetch\n    fastfetch\nend\n'
            ;;
        zsh)
            shell_rc="$HOME/.zshrc"
            ff_snippet=$'\n# CLS fastfetch\n[[ -o interactive ]] && command -v fastfetch >/dev/null 2>&1 && fastfetch\n'
            ;;
        bash)
            shell_rc="$HOME/.bashrc"
            ff_snippet=$'\n# CLS fastfetch\n[[ $- == *i* ]] && command -v fastfetch >/dev/null 2>&1 && fastfetch\n'
            ;;
    esac
    if [[ -n "$shell_rc" ]]; then
        already_ff=0
        if [[ -f "$shell_rc" ]] && grep -qE 'fastfetch|cachyos-config\.(fish|zsh)' "$shell_rc"; then
            already_ff=1
        fi
        if [[ $already_ff -eq 0 ]]; then
            if ask_yes_no "Show CLS fastfetch automatically when opening a terminal ($user_shell)?" "y"; then
                mkdir -p "$(dirname "$shell_rc")"
                printf '%s' "$ff_snippet" >> "$shell_rc"
                ok "Added CLS fastfetch startup to $shell_rc"
            fi
        fi
    fi
fi

info "Generating Hyprland Lua snippet (~/.config/cls/hypr/cls.lua)…"
if [[ $DRY_RUN -eq 1 ]]; then
    run_cmd "$BIN_DIR/cls" gen
else
    "$BIN_DIR/cls" gen >/dev/null
fi
ok "Generated $CONFIG_DIR/hypr/cls.lua"

# ---------------------------------------------------------------------------------------
# 6. Optional Hyprland config hookup (with backup, strictly opt-in)
# ---------------------------------------------------------------------------------------

HYPR_LUA="$XDG_CFG/hypr/hyprland.lua"
POLKIT_START_LINE=""
POLKIT_GUARD="pgrep -u \"\$USER\" -f '^(/usr/|/lib|[^ ]*/)?(polkit.*agent|hyprpolkitagent|lxqt-policykit-agent|xfce-polkit|mate-polkit)' >/dev/null 2>&1"
if [[ "$CHOSEN_POLKIT" == "polkit-gnome" ]]; then
    POLKIT_START_LINE=$'\thl.exec_cmd("pgrep -u \\"$USER\\" -f \x27^(/usr/|/lib|[^ ]*/)?(polkit.*agent|hyprpolkitagent|lxqt-policykit-agent|xfce-polkit|mate-polkit)\x27 >/dev/null 2>&1 || for a in /usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1 /usr/libexec/polkit-gnome-authentication-agent-1 /usr/lib/policykit-1-gnome/polkit-gnome-authentication-agent-1; do [ -x \\"$a\\" ] && exec \\"$a\\"; done")\n'
elif [[ "$CHOSEN_POLKIT" == "hyprpolkitagent" ]]; then
    POLKIT_START_LINE=$'\thl.exec_cmd("pgrep -u \\"$USER\\" -f \x27^(/usr/|/lib|[^ ]*/)?(polkit.*agent|hyprpolkitagent|lxqt-policykit-agent|xfce-polkit|mate-polkit)\x27 >/dev/null 2>&1 || systemctl --user start hyprpolkitagent || /usr/lib/hyprpolkitagent/hyprpolkitagent")\n'
fi

LOADER_BLOCK=$(cat <<EOF

-- CLS (Coasting Larp Shell)
local cls_dir = os.getenv("XDG_CONFIG_HOME")
if not cls_dir or cls_dir == "" then cls_dir = os.getenv("HOME") .. "/.config" end
local cls_ok, cls_err = pcall(dofile, cls_dir .. "/cls/hypr/cls.lua")
if not cls_ok then
	hl.notification.create({ text = "CLS: " .. tostring(cls_err) .. " (run \`cls gen\`)", timeout = 8000 })
end

hl.on("hyprland.start", function()
${POLKIT_START_LINE}	hl.exec_cmd("$BIN_DIR/cls run")
end)
EOF
)

printf '\n%sHyprland integration%s\n' "$BOLD" "$RESET"
if [[ -f "$HYPR_LUA" ]]; then
    if grep -q 'cls/hypr/cls\.lua' "$HYPR_LUA"; then
        ok "$HYPR_LUA already loads cls.lua."
    else
        printf 'To enable CLS keybinds, blur, per-monitor workspaces, polkit agent, and autostart,\n'
        printf 'append the loader snippet to the end of %s.\n' "$HYPR_LUA"
        if ask_yes_no "Back up $HYPR_LUA and append the CLS loader + autostart now?" "y"; then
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
# 6b. Optional graphical login greeter (greetd + cls-greeter)
# ---------------------------------------------------------------------------------------

printf '\n%sGraphical login screen (greetd + cls-greeter)%s\n' "$BOLD" "$RESET"
printf '%sBoot directly into a CLS-themed Wayland login screen instead of logging in via TTY1.%s\n' "$DIM" "$RESET"
if ask_yes_no "Install and enable cls-greeter with greetd? (requires sudo)" "y"; then
    if ! have_cmd greetd; then
        install_pkgs greetd || warn "Could not install greetd automatically; install greetd and re-run."
    fi
    if have_cmd greetd || [[ $DRY_RUN -eq 1 ]]; then
        GREETER_USER="greeter"
        if [[ $DRY_RUN -eq 0 ]]; then
            if id -u greeter >/dev/null 2>&1; then
                GREETER_USER="greeter"
            elif id -u _greetd >/dev/null 2>&1; then
                GREETER_USER="_greetd"
            fi
        fi
        sudo_cmd install -Dm755 "$SRC_DIR/target/release/cls-greeter" /usr/local/bin/cls-greeter
        sudo_cmd install -dm755 /etc/cls /etc/greetd
        if [[ -f /etc/greetd/config.toml ]]; then
            sudo_cmd cp /etc/greetd/config.toml "/etc/greetd/config.toml.bak.$(date +%Y%m%d-%H%M%S)"
        fi
        if [[ $DRY_RUN -eq 1 ]]; then
            printf '%s[dry-run]%s Would write /etc/cls/greeter-hyprland.lua and /etc/greetd/config.toml (user=%s)\n' "$DIM" "$RESET" "$GREETER_USER"
            printf '%s[dry-run]%s Would prepare /var/cache/cls-greeter and sync CLS theme\n' "$DIM" "$RESET"
        else
            tmp_dir="$(mktemp -d)"
            cat > "$tmp_dir/greeter-hyprland.lua" <<'EOF'
-- Minimal Hyprland config for cls-greeter (launched by greetd).
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = "auto" })

hl.config({
	general = {
		gaps_in = 0,
		gaps_out = 0,
		border_size = 0,
	},
	decoration = {
		blur = {
			enabled = true,
			ignore_opacity = true,
			popups = true,
			size = 10,
			passes = 3,
			vibrancy = 0.2,
		},
	},
	animations = {
		enabled = false,
	},
	misc = {
		disable_hyprland_logo = true,
		disable_splash_rendering = true,
		force_default_wallpaper = 0,
	},
	ecosystem = {
		no_update_news = true,
		no_donation_nag = true,
	},
})

hl.layer_rule({
	name = "cls-greeter-blur",
	match = { namespace = "^cls-greeter$" },
	blur = true,
	ignore_alpha = 0.2,
})

hl.on("hyprland.start", function()
	hl.exec_cmd("PATH=/usr/local/bin:/usr/bin:$PATH GSK_RENDERER=cairo GTK_A11Y=none GIO_USE_VFS=local GTK_USE_PORTAL=0 cls-greeter >/dev/null 2>&1; hyprctl dispatch 'hl.dsp.exit()' >/dev/null 2>&1")
end)
EOF
            cat > "$tmp_dir/greetd-config.toml" <<EOF
[terminal]
vt = 1

[default_session]
command = "sh -c 'printf \"\\\\033[2J\\\\033[H\\\\033[?25l\"; if command -v start-hyprland >/dev/null 2>&1; then exec start-hyprland -- -c /etc/cls/greeter-hyprland.lua >/dev/null 2>&1; else exec Hyprland -c /etc/cls/greeter-hyprland.lua >/dev/null 2>&1; fi'"
user = "$GREETER_USER"
EOF
            sudo_cmd install -Dm644 "$tmp_dir/greeter-hyprland.lua" /etc/cls/greeter-hyprland.lua
            sudo_cmd install -Dm644 "$tmp_dir/greetd-config.toml" /etc/greetd/config.toml
            rm -rf "$tmp_dir"

            sudo_cmd install -dm775 -o "$GREETER_USER" -g "$GREETER_USER" /var/cache/cls-greeter
            sudo_cmd usermod -aG "$GREETER_USER" "$USER" 2>/dev/null || true
            sudo_cmd env HOME="$HOME" XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}" "$BIN_DIR/cls" greeter sync
            if ! compgen -G "/var/cache/cls-greeter/wallpaper.*" >/dev/null 2>&1 && [[ -f "$SRC_DIR/assets/wallpapers/night-peaks.jpg" ]]; then
                sudo_cmd install -Dm644 "$SRC_DIR/assets/wallpapers/night-peaks.jpg" /var/cache/cls-greeter/wallpaper.jpg
            fi
            sudo_cmd chown -R "$GREETER_USER:$GREETER_USER" /var/cache/cls-greeter
        fi
        if [[ $DRY_RUN -eq 1 ]]; then
            sudo_cmd systemctl enable greetd.service
        elif [[ -L /etc/systemd/system/display-manager.service ]]; then
            current_dm="$(basename "$(readlink -f /etc/systemd/system/display-manager.service)")"
            if [[ "$current_dm" == "greetd.service" ]]; then
                ok "greetd.service is already enabled."
            else
                warn "Another display manager is currently enabled: $current_dm"
                if ask_yes_no "Replace $current_dm with greetd.service now?" "y"; then
                    sudo_cmd systemctl enable --force greetd.service || warn "Could not enable greetd.service; run 'sudo systemctl enable --force greetd.service' manually."
                    ok "Replaced $current_dm with greetd.service (TTY2 remains available via Ctrl+Alt+F2)."
                fi
            fi
        else
            sudo_cmd systemctl enable greetd.service || warn "Could not enable greetd.service; run 'sudo systemctl enable greetd.service' manually."
            ok "Enabled greetd with cls-greeter (TTY2 remains available via Ctrl+Alt+F2)."
        fi
    fi
fi

# ---------------------------------------------------------------------------------------
# 7. Summary & optional launch
# ---------------------------------------------------------------------------------------

printf '\n%sCLS is installed!%s\n' "$GREEN$BOLD" "$RESET"
printf '  Start the shell:      %s/cls run\n' "$BIN_DIR"
printf '  Guided setup wizard:  %s/cls setup         (opens automatically on first run)\n' "$BIN_DIR"
printf '  Full settings app:    %s/cls settings      (or SUPER + ,)\n' "$BIN_DIR"
printf '  Workspace overview:   SUPER + Tab\n'
printf '  App launcher:         SUPER + Space\n'
printf '  Process monitor:      SUPER + M            (RAM & VRAM separated)\n'
printf '  Screenshots:          SUPER + Shift + S / Print\n'
printf '  Preview greeter:      %s/cls greeter preview\n' "$BIN_DIR"
printf '  Sync greeter theme:   %s/cls greeter sync\n' "$BIN_DIR"
printf '  Re-link app themes:   %s/cls theme link\n\n' "$BIN_DIR"

if [[ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" && $DRY_RUN -eq 0 ]]; then
    if ask_yes_no "Reload Hyprland and start CLS now?" "y"; then
        hyprctl reload >/dev/null 2>&1 || true
        if ! eval "$POLKIT_GUARD"; then
            if [[ "$CHOSEN_POLKIT" == "polkit-gnome" ]]; then
                for a in /usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1 \
                         /usr/libexec/polkit-gnome-authentication-agent-1 \
                         /usr/lib/policykit-1-gnome/polkit-gnome-authentication-agent-1; do
                    if [[ -x "$a" ]]; then
                        setsid -f "$a" >/dev/null 2>&1
                        break
                    fi
                done
            elif [[ "$CHOSEN_POLKIT" == "hyprpolkitagent" ]]; then
                systemctl --user start hyprpolkitagent >/dev/null 2>&1 \
                    || { [[ -x /usr/lib/hyprpolkitagent/hyprpolkitagent ]] && setsid -f /usr/lib/hyprpolkitagent/hyprpolkitagent >/dev/null 2>&1; } \
                    || true
            fi
        fi
        "$BIN_DIR/cls" ipc quit >/dev/null 2>&1 || true
        sleep 0.2
        setsid -f "$BIN_DIR/cls" run >/dev/null 2>&1
        if [[ $CREATE_PRESET_CONFIG -eq 1 ]]; then
            ok "CLS started! Run \`cls setup\` anytime to tweak your setup."
        else
            ok "CLS started! The First-Time Setup Wizard will open shortly."
        fi
    fi
fi
}

main "$@"
