# Installing CLS

This guide takes you from a fresh system to CLS running independently in your Hyprland
session. CLS is a standalone Hyprland shell (inspired by DankMaterialShell, not meant to run
alongside it or other shells/bars).

> By default, CLS never edits your Hyprland config without asking. Every file CLS manages
> lives under `~/.config/cls` and `~/.local/state/cls`.

## Quick install (recommended)

The interactive installer checks dependencies, lets you choose your default file manager
(**Nautilus** by default, or Thunar/Dolphin/Yazi), terminal (**Ghostty** by default, or
Kitty/Foot/Alacritty), polkit agent (**GNOME Polkit Agent** by default — GTK3, auto-themed),
install location, and optional starter defaults, builds CLS from source, installs the binaries
and starter wallpapers, links GTK4/GTK3/terminal app themes automatically (`cls theme link`),
and optionally backs up and updates `~/.config/hypr/hyprland.lua`:

```sh
curl -fsSL https://raw.githubusercontent.com/tatuvesa/cls/main/install.sh | bash
```

Useful installer flags (download first or pass with `bash -s --`):

```sh
curl -fsSL https://raw.githubusercontent.com/tatuvesa/cls/main/install.sh | bash -s -- --dry-run
curl -fsSL https://raw.githubusercontent.com/tatuvesa/cls/main/install.sh | bash -s -- --yes
curl -fsSL https://raw.githubusercontent.com/tatuvesa/cls/main/install.sh | bash -s -- --prefix /usr/local
```

When you start `cls run` for the first time without an existing `config.toml`, the graphical
**First-Time Setup Wizard** opens automatically with a live preview of your desktop. You can
also launch it at any time with:

```sh
cls setup
```

Prefer to install everything step by step by hand? Follow the manual instructions below.

## 1. Requirements

- **Hyprland 0.55 or newer** with the Lua config (`~/.config/hypr/hyprland.lua`). Tested on
  0.57.2. Older `hyprland.conf` setups aren't supported yet.
- **Rust 1.93 or newer** (some dependencies need it). `rustup` or a current distro package both work.
- **GTK 4.12+**, **gtk4-layer-shell** and **libadwaita 1.5+**. libadwaita is only needed
  by the settings app.
- **libpulse** (the PulseAudio client library) for the volume widget. It works with
  PipeWire's pulse server, which most distros run by default.
- Optional (recommended for a complete, auto-themed clean Hyprland desktop):
  - **`polkit-gnome`** (`polkit-gnome-authentication-agent-1`, autostarted in Hyprland) for password prompts (`pkexec`, disks, system-wide Wi-Fi profiles) — GTK3, so it automatically wears CLS's `gtk-3.0/cls-colors.css` theme;
  - **`nautilus`** (default file manager, GTK4/Libadwaita — auto-themed via `gtk-4.0/cls-colors.css`) and **`ghostty`** (default terminal — auto-themed via `~/.config/cls/themes/ghostty.conf`), or your preferred alternatives (Thunar, Kitty, Foot, …);
  - GTK4 desktop companions that also auto-theme via `cls-colors.css`: `loupe` (images), `gnome-text-editor` (text), `celluloid` (video), `papers` / `evince` (PDF);
  - `hyprlock` (or `swaylock` / `gtklock`) for screen locking (can `source = ~/.config/cls/themes/hyprlock.conf` for matching colours);
  - `xdg-desktop-portal-hyprland` and `xdg-desktop-portal-gtk` for file pickers, screen sharing, and `System` dark/light mode detection;
  - an icon theme (`adwaita-icon-theme`, `papirus-icon-theme`, …) and fonts (`inter`, `noto-fonts`, `jetbrains-mono`) so the launcher and bar look crisp;
  - `matugen` for wallpaper-derived Material You colours and `Auto` wallpaper-based dark/light mode (**Settings → Appearance**);
  - `hyprpaper` or `swww` if you want them to draw the wallpaper instead of CLS;
  - NetworkManager and UPower for the network and battery widgets (the widgets hide
    without them), `pavucontrol` and `nm-connection-editor` for their click actions;
  - `power-profiles-daemon` (or `tuned-ppd`), `bluez`, and `brightnessctl` for Control Center toggles and brightness control. (Night Light uses Wayland `wlr-gamma-control` directly — no `hyprsunset` or `wlsunset` needed.)
  - for the `updates` bar widget: `pacman-contrib` on Arch (it provides `checkupdates`,
    which checks without touching the system's package database), plus `paru` or `yay`
    for AUR updates and `flatpak` for Flatpak ones. Fedora, Debian/Ubuntu and openSUSE
    need nothing extra;
  - `gvfs` so the dash's media page can show album art that players link from the web
    (local art works without it).

Build dependencies per distro:

| Distro | Command |
|---|---|
| Arch / CachyOS / EndeavourOS | `sudo pacman -S --needed base-devel rust gtk4 gtk4-layer-shell libadwaita libpulse` |
| Fedora | `sudo dnf install cargo gtk4-devel gtk4-layer-shell-devel libadwaita-devel pulseaudio-libs-devel` |
| Debian 13 / Ubuntu 24.10+ | `sudo apt install cargo pkg-config libgtk-4-dev libgtk4-layer-shell-dev libadwaita-1-dev libpulse-dev` |

Debian and Ubuntu package an older Rust than 1.93. There, drop `cargo` from the line and
install Rust with [rustup](https://rustup.rs) instead. Only the Arch line has actually been
tried. The other package names are best guesses, so please open an issue if one is wrong.

## 2. Build and install the binaries

```sh
git clone https://github.com/tatuvesa/cls.git ~/Projects/cls
cd ~/Projects/cls
cargo build --release --locked
install -Dm755 -t ~/.local/bin target/release/cls target/release/cls-settings target/release/cls-greeter
install -Dm644 -t ~/.local/share/cls/wallpapers assets/wallpapers/*
```

Installing `assets/wallpapers/*` into `~/.local/share/cls/wallpapers/` gives CLS four starter wallpapers (`night-peaks.jpg` is used by default if you haven't set one yet). Keep `cls`, `cls-settings`, and `cls-greeter` in the **same directory**: `cls settings` and `cls greeter preview` look next to `cls` first. For boot login with `greetd`, install `cls-greeter` to `/usr/local/bin` and run `cls greeter config` / `cls greeter sync` (or let `install.sh` configure it automatically).

Check it:

```sh
~/.local/bin/cls --version
```

## 3. Generate the Hyprland snippet and link app themes

```sh
cls theme link    # links GTK4, GTK3 (polkit-gnome), and installed terminal themes to CLS
cls gen           # writes ~/.config/cls/hypr/cls.lua
```

> **Tip:** Skip `cls config init` if you want the graphical **First-Time Setup Wizard** to open automatically the first time `cls run` starts. Only run `cls config init` if you prefer starting directly from a hand-edited `~/.config/cls/config.toml`.

`cls gen` stores the absolute path of the `cls` binary it was run from in the keybinds.
Run it from the **installed** binary, not `target/release/cls`, or set
`hyprland.cls_command` in the config. The shell does the same with its own path: it
rewrites `cls.lua` when it starts and whenever a change to `config.toml` would change the
file (keybinds, blur, window rules, input, window look, displays, zone shortcuts), then
reloads Hyprland if Hyprland loads `cls.lua`. So start the shell from the installed binary
too. Once the shell runs, you only need `cls gen` when it isn't running.

`cls.lua` contains:

- the blur layer rule for CLS surfaces;
- the per-monitor workspace rules and `SUPER + 1..9` / `SUPER + SHIFT + 1..9` binds;
- the CLS keybinds: `SUPER + space` for the launcher, `SUPER + comma` for settings, `SUPER + n`
  for notifications, `SUPER + v` for clipboard history, volume/brightness/media keys, and anything you add;
- any window rules you set under **Settings → Window rules**, opt-in input settings (**Settings → Input**), opt-in Hyprland window look/layout (**Settings → Hyprland**), zone drag-to-snap (**Settings → Zones**), and Matugen border colours (**Settings → Appearance**);
- the Alt-Tab keys: `ALT + Tab`, `ALT + SHIFT + Tab`, and `ALT` + the key above Tab.

## 4. Load it from hyprland.lua

Print the loader lines:

```sh
cls gen --loader
```

which gives:

```lua
-- CLS (Coasting Larp Shell)
local cls_dir = os.getenv("XDG_CONFIG_HOME")
if not cls_dir or cls_dir == "" then cls_dir = os.getenv("HOME") .. "/.config" end
local cls_ok, cls_err = pcall(dofile, cls_dir .. "/cls/hypr/cls.lua")
if not cls_ok then
	hl.notification.create({ text = "CLS: " .. tostring(cls_err) .. " (run `cls gen`)", timeout = 8000 })
end
```

Paste these lines at the **end** of `~/.config/hypr/hyprland.lua`, after your other
`require(...)` and `hl.bind(...)` calls. Three reasons:

- With `hyprland.replace_binds = true` (the default), CLS unbinds a key before binding it.
  Loading last ensures CLS owns `SUPER + space`, `SUPER + comma`, `SUPER + 1..9` and
  `ALT + Tab` without firing duplicate actions. Your other binds aren't touched.
- The `pcall` keeps a missing or broken `cls.lua` from breaking Hyprland. You get a
  notification telling you to run `cls gen` instead.
- It finds `cls.lua` where `cls gen` writes it, including when you set `$XDG_CONFIG_HOME`.

> **Why not a plain `dofile` line?** It's valid Lua, but if `cls.lua` doesn't exist yet,
> Hyprland reports a config error. The `pcall` version can't fail that way.

Reload Hyprland (`hyprctl reload`, or just save the file), then check the snippet loaded:

```sh
hyprctl binds | grep 'description: CLS'   # e.g. "CLS: workspace 1", "CLS: launcher"
```

The settings app's **Hyprland** page also shows **Loaded: Yes / No**.

## 5. Start the shell & First-time setup

Try it by hand first:

```sh
cls run
```

On a fresh install (when `~/.config/cls/config.toml` does not exist yet), `cls run` opens the
guided **First-Time Setup Wizard** automatically so you can tour CLS's features, pick a
starter wallpaper, choose Matugen or a built-in colour scheme, adjust rounding and
transparency, configure a bar and optional dock, and check Hyprland integration. Pass
`cls run --no-setup` to skip the auto-launch, or re-run the wizard anytime with:

```sh
cls setup
```

To start CLS (and `polkit-gnome` for password prompts) automatically with Hyprland, add this
below the loader in `hyprland.lua`:

```lua
hl.on("hyprland.start", function()
	hl.exec_cmd("for a in /usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1 /usr/libexec/polkit-gnome-authentication-agent-1 /usr/lib/policykit-1-gnome/polkit-gnome-authentication-agent-1; do [ -x \"$a\" ] && exec \"$a\"; done")
	hl.exec_cmd(os.getenv("HOME") .. "/.local/bin/cls run")
end)
```

The full path is there because Hyprland started from a display manager often doesn't have
`~/.local/bin` in its `PATH`.

### Switching from another shell or notification daemon

CLS is an independent desktop shell and is **not** meant to run alongside another shell,
bar, or notification daemon. Before switching over:

- Disable or remove any other shell or bar (`waybar`, `dms`, `ags`, `quickshell`, etc.) and
  its autostart / systemd user service.
- Stop standalone notification daemons (`mako`, `dunst`, `swaync`), since only one program
  can own `org.freedesktop.Notifications`. (While another daemon holds the name, the bell in
  the CLS bar is greyed out until that daemon exits.)
- Stop external wallpaper daemons (`hyprpaper`, `swww-daemon`) unless you explicitly select
  them under **Settings → Wallpaper → Backend**.
- If you previously used DankMaterialShell and want to copy over your scratchpad tabs, run
  **Settings → Notepad → Import notes from DMS** (or `cls ipc notepad import-dms`).

## 6. First run checklist

These are the things worth checking on a fresh install:

1. A bar appears on every monitor, with the launcher button, workspaces, clock, window
   title, tray, CPU, memory, network, volume, battery (laptops) and the notifications bell.
2. `SUPER + space` opens the launcher (with inline `= math`, `> command`, and `? actions`). Clicking the launcher button on a bar or dock opens it from that button's edge with your chosen DMS animation style (**Settings → Launcher** / **Appearance**). Typing filters apps, Enter starts one, Escape closes.
3. `SUPER + comma` opens the settings app. It uses the CLS theme and blur, groups its pages in a coloured sidebar, puts a reset
   button next to every option you've changed, and applies every change as you make it:
   there are no Apply buttons. Press Ctrl+F, type `rounding` and press Enter: the Hyprland
   page opens with **Window rounding** lit up.
4. `SUPER + Tab` opens the **Workspace Overview** (live window previews, simplified mini-maps, or app icons, with drag-and-drop moving between workspaces). `SUPER + X` opens the **Power menu** (`cls ipc power-menu`) and `SUPER + M` opens the **Process monitor** (`cls ipc processes`) with separated **System RAM** and **GPU VRAM** columns.
5. `SUPER + 2` on one monitor never moves you to another monitor. Each monitor has its own
   1–9, shown in its own bar, with configurable Hyprland 0.57 spring/bezier workspace animations (**Settings → Workspaces**).
6. Hold `ALT` and tap `Tab`: the window list appears, and letting go switches. A quick tap
   flips between your last two windows. Try reaching a window hidden behind another one.
7. **Settings → Wallpaper** starts with the four bundled starter wallpapers; pick a wallpaper folder, choose a **content-aware transition** (`Focus bloom`, `Focus morph`, `Focus wipe`, `Crossfade`), or enable automatic cycling (`cycle_minutes`, `cycle_random`).
8. Want a dock? **Settings → Dock → Add a dock** (or the "Dock + top bar" layout under
   **Bars**). It starts with your browser, file manager and terminal pinned. Click,
   middle-click, scroll and right-click an icon, and drag one to reorder.
   With a side bar, turn on **Dock → Placement → Center on the whole screen** to keep
   the dock at the physical midpoint of each monitor. This applies immediately.
9. Blur shows behind the bar. If it doesn't, see Troubleshooting.
10. Optional **Settings → Zones** lets you place individual windows while keeping normal
   tiling. Enable zones, choose a layout and record a picker shortcut of your choice (or turn on **Drag-to-snap** to snap windows while holding `Shift` during `SUPER + Drag`).
   The shortcut works as soon as it's recorded: the shell writes it into `cls.lua` and
   reloads Hyprland. Focus a window,
   open the picker and click a number. Open it again and drag from zone 1 to zone 2 to
   span both. Open it once more and press Backspace to return to tiling. Esc cancels.
   No shortcuts are assigned by default. You can also use `cls ipc zones pick` without
   generating any shortcuts. Under **Custom layouts**, click **New…**, split a zone by
   clicking it, save, and choose the new layout as the default. The picker now shows it.
11. Optional **Settings → Displays** shows your outputs. Click **Identify** to see which is
    which. To change them from CLS, turn on **Manage displays with CLS**, change something
    small (the refresh rate, or drag an output). It takes effect at once, and a banner at the
    top of the window asks whether to keep it. Click **Revert** under the arrangement, or
    wait 15 seconds, and the old settings come back by themselves. You can also save **Display profiles**
    that auto-switch on hotplug, and enable built-in **Night light** (manual, scheduled, or
    sunrise/sunset via `wlr-gamma-control`).
12. `notify-send "Hello" "from CLS"` shows a popup in the top-right corner; it moves to the
    history after 5 seconds. Click the bell (or press `SUPER + N`) to see it, and
    right-click the bell to turn Do Not Disturb on and off. Right-click a notification card
    to mute an app or allow it in DND, or configure **Per-app rules** under **Settings →
    Notifications**. **Settings → Notifications → Try it** sends one with a button. If
    nothing appears, another notification daemon (`mako`, `dunst`, `swaync`, …) is still
    running (see "Switching from another shell or notification daemon" above).
13. Play some music: the title shows in the bar, and clicking it pauses. Scroll on the
    volume icon, click it to mute, and try the volume and play / pause keys. Right-click a
    tray icon for its menu.
14. Copy some text or an image and press `SUPER + V` (or click the clipboard icon in the
    bar). Type to filter, press Enter to put an entry back on the clipboard, `Ctrl+P` to pin
    it, or `Shift+Delete` to remove it.
15. **Settings → Applications** sets default apps (`mimeapps.list` and `xdg-terminals.list`),
    autostart entries (`~/.config/autostart` — CLS's own runner is opt-in and automatically
    skipped when systemd/uwsm runs `xdg-desktop-autostart.target`), per-app launch options,
    and icon rules. **Settings → Window rules** lets you add Hyprland window rules (or pick
    an open window) and apply them to `cls.lua`.
16. Click bar widgets (CPU, RAM, optional `vram`, Clock/Calendar, Volume, Network, Bluetooth, Battery, Media) for pixel-locked, theme-matched live flyouts.
    The Network flyout opens nearby Wi-Fi networks and **Network settings…** (802.1X Enterprise, hidden Wi-Fi, saved profiles, VPN import, hotspot); the Volume flyout opens output devices and **Audio settings…** (per-app mixer, ports, profiles).
    Or click the Control Center button at the end of the bar for quick toggles (including
    **Theme mode**, **Night light**, **Low power**, and **Gaming** mode), sliders, and the power menu. Configure both modes under **Settings → Modes**.
17. Under **Settings → Appearance**, preview your wallpaper and shell live, switch between
    **System / Auto / Dark / Light** (`Auto` detects dark/light from your wallpaper), pick DMS
    **Animation style / speed** and **Interface density**, and
    turn on **Wallpaper colours (Matugen)** to derive your CLS palette and Hyprland border
    colours from your wallpaper. **Export app themes** is on by default and writes
    `cls-colors.css` for GTK4/GTK3 (`Nautilus`, `Loupe`, `polkit-gnome`, …) plus theme files
    under `~/.config/cls/themes/` for Ghostty, Kitty, Foot, Fastfetch, btop, and Hyprlock — run `cls theme link`
    (or click **Link now** in **Settings → Appearance**) once to wire up the imports automatically.
18. **Settings → On-screen display** (volume, mic mute, brightness, keyboard backlight, power profile, camera privacy, airplane mode, touchpad, Caps Lock, Fn Lock), **Settings → Input** (opt-in), and **Settings → Power** configure OSD pills, Hyprland input devices, power profiles, battery alerts, and idle timers.
19. `SUPER + SHIFT + N` opens the **Notepad**. Type something, close it with Esc and open
    it again: the note is still there. Ctrl+T adds a tab, Ctrl+O opens a text file.
20. `SUPER + Y` opens the **Dash**: pick a wallpaper with the arrow keys and Enter, then
    press Ctrl+Tab for the media page while something plays.
21. Add `updates` to a bar (**Settings → Bars**, options under **Settings → Bar widgets**) to see waiting package updates. The
    first check runs 20 seconds after the shell starts.

Memory use: on a live 2880×1800 HiDPI session (**Vulkan** renderer, hybrid AMD+NVIDIA laptop) with a bar, intellihide dock, built-in native wallpaper, notifications, lazy disk-backed clipboard, and all hardware watchers running, CLS uses about **33 MB Private Dirty** (**~64 MB PSS**, ~117 MB RSS; or ~12–18 MB USS / ~21–30 MB PSS bar-only on `cairo`). Check your own session anytime with:

```sh
grep -E '^(Rss|Pss|Private_Clean|Private_Dirty):' /proc/$(pgrep -n -x cls)/smaps_rollup
```

The decoded native wallpaper accounts for ~15 MB of the idle footprint. When `launcher.unload_on_close = true`, the launcher, `cls-settings`, and `cls-greeter` are all separate processes and use 0 MB when closed.

## Wallpaper backends

Set under **Settings → Wallpaper → Backend**, or `wallpaper.backend` in the config:

| Backend | What it does |
|---|---|
| `cls` (default) | CLS draws the wallpaper itself on a background layer. Nothing else is needed. |
| `hyprpaper` | Runs `hyprctl hyprpaper preload` + `wallpaper`. hyprpaper must be running. |
| `swww` | Runs `swww img <path> --outputs <monitor>`. `swww-daemon` must be running. |
| `command` | Runs `wallpaper.command` with `{path}` and `{monitor}` filled in (already shell-quoted, so don't add quotes), e.g. `waypaper --wallpaper {path}`. |
| `none` | CLS leaves the wallpaper alone. |

The external backends are **at your own risk**. CLS only hands them a path and doesn't
check what they do with it. Run only one wallpaper program at a time.

## Troubleshooting

| Symptom | Fix |
|---|---|
| Notification "CLS: … (run `cls gen`)" | `cls.lua` is missing or broken. Run `cls gen`, then `hyprctl reload`. |
| `SUPER + space` still opens another launcher | Make sure the CLS loader sits at the **end** of `hyprland.lua`, `hyprland.replace_binds = true` is set, and remove binds from old shell configs. |
| Two things happen on one key | `replace_binds` is off, or the other bind was added after CLS loaded. |
| `ALT + Tab` does nothing | Make sure `cls run` is running: it writes the switcher binds into `cls.lua` and reloads Hyprland when it starts (`cls gen` writes them without the shell). `hyprctl binds \| grep 'CLS: switch'` should list three binds. |
| Alt-Tab picked a tiled window but it stays behind a floating one | Hyprland always draws floating windows above tiled ones. The tiled window does get focus; move or float the window that covers it. |
| Alt-Tab switches the moment I press Tab | CLS can't see the modifier being held. With `switcher.modifier = "ALT"`, hold the left or right Alt, not AltGr. |
| The dock is gone | With the default intellihide it hides while a window is under it. Touch the screen edge where it sits, or bind the "Show or hide the dock" action under **Settings → Keybinds**. **Settings → Dock → Hiding → Never** keeps it on screen. |
| A zone shortcut does nothing | Enable Zones and record an unused shortcut; a red field means Hyprland doesn't know the key, so it wasn't saved. Run `cls config check` to see conflicts with CLS bindings. Focus an ungrouped window. Direct number shortcuts need a layout with that many zones. |
| A dock icon shows a generic picture, or a running app gets a second icon next to its pin | The app's window class doesn't match its desktop file. Pin the running icon instead (right-click → Pin to dock), which records the desktop file CLS found for it, or add an icon rule under **Settings → Applications → Window icons**. |
| Clicking a dock icon lands on the wrong window under a fullscreen one | The dock follows `switcher.leave_fullscreen`, same as Alt-Tab. |
| No blur | Make sure `hyprland.blur = true` and that blur is on in Hyprland's own `decoration` settings. The running shell keeps `cls.lua` current; without it, run `cls gen`. |
| No blur behind GTK apps (Files, Lookbook…) even though they're see-through | GTK 4.24 asks Hyprland for blur itself (the `ext-background-effect` protocol) and asks for none unless its CSS uses `backdrop-filter`, so Hyprland blurs nothing behind it, even with an opacity window rule. Add `window { backdrop-filter: blur(12px); }` to `~/.config/gtk-4.0/gtk.css` and restart the app (the radius is ignored; Hyprland's own blur settings apply). Apps with solid backgrounds stay solid. The CLS settings window does this itself and follows **Panel opacity**. |
| A setting doesn't reach Hyprland (keybinds, window rules, input, window look, displays) | The shell must be running, and `hyprland.lua` must load `cls.lua` (step 4). `cls run` in a terminal logs `cls.lua changed, Hyprland reloaded` after each such change. A keybind field that turns red holds a key Hyprland doesn't know, and isn't saved until you fix it. |
| Launcher icons missing | Install an icon theme, then pick it under **Settings → Appearance → Icon theme**. |
| `cls settings` says it can't find `cls-settings` | Install both binaries into the same directory (step 2). |
| A bar is missing on one monitor | Check that bar's **Monitors** list in settings: empty means all monitors. |
| Workspace numbers changed after plugging in a monitor | Set `workspaces.monitor_order = ["DP-1", "HDMI-A-1"]` to pin the order. By default, monitors are numbered in the order they were connected. |
| The volume widget is missing | No sound server answers. Check that `pactl info` works (PipeWire needs `pipewire-pulse` running). |
| The network or battery widget is missing | NetworkManager isn't running, or the computer has no battery. |
| Joining a Wi-Fi network says it isn't authorized | Your NetworkManager setup wants a password before it saves a network for the whole system, and no polkit agent is running to ask for it. Install and autostart `polkit-gnome` (auto-themed via GTK3) or another polkit agent, or join once with `nmcli --ask device wifi connect "NAME"`. |
| The Wi-Fi list is missing from the network flyout | It only shows while Wi-Fi is on and NetworkManager has a Wi-Fi device (`nmcli device`). |
| An app's tray icon is missing | **Settings → Bar widgets → System tray**: it may be inactive (hidden by default) or on the "never show" list. Apps that only support the old X11 tray (XEmbed) can't show up on Wayland. |
| Any config error | `cls config check` lists problems with line numbers. |

Logs go to stderr. Run `cls run` in a terminal to see them.

## Updating

```sh
cd ~/Projects/cls && git pull && cargo build --release --locked
install -Dm755 -t ~/.local/bin target/release/cls target/release/cls-settings target/release/cls-greeter
install -Dm644 -t ~/.local/share/cls/wallpapers assets/wallpapers/*
cls ipc quit; cls gen; hyprctl reload
setsid -f cls run
```

The settings app's **Performance → Restart shell** button does the last step for you.

## Uninstalling

With the installer script:

```sh
./install.sh --uninstall
```

Or manually:

1. Remove the loader and autostart lines from `hyprland.lua`, then reload Hyprland.
2. `cls ipc quit`
3. `rm -rf ~/.local/bin/cls ~/.local/bin/cls-settings ~/.local/share/cls/wallpapers`
4. Optionally delete your config and history: `rm -r ~/.config/cls ~/.local/state/cls`

## Trying it without touching your session

From a Wayland terminal in the repository, run

```sh
./scripts/preview.sh
```

The script builds the release binaries and starts a nested Hyprland window with
a private D-Bus session, CLS Settings and a terminal if Alacritty or Kitty is
installed. The preview starts with a left bar, a screen-centered dock and grid
zones enabled. It assigns no zone shortcuts. Try `cls ipc zones pick` **inside
the preview terminal** or record a shortcut under **Settings → Zones**. Your
outer compositor may intercept shortcuts it already uses.

Close the nested window to finish. Preview preferences persist under
`target/preview/config/cls/` until you clean the build directory. Applications
still run as your user and can access your files.

### Manual setup

Use a separate D-Bus session as well as a temporary config. Otherwise a test command
such as `cls ipc quit` can reach the shell on your regular desktop. Run these commands
in a spare terminal with the built binaries on your PATH.

```sh
dbus-run-session -- bash
```

In that new Bash shell, start the nested compositor.

```sh
testdir=$(mktemp -d)
parent=$WAYLAND_DISPLAY
case "$parent" in /*) ;; *) parent="$XDG_RUNTIME_DIR/$parent" ;; esac
unset HYPRLAND_INSTANCE_SIGNATURE WAYLAND_SOCKET DISPLAY
export XDG_RUNTIME_DIR="$testdir/run" XDG_CONFIG_HOME="$testdir/config"
export XDG_STATE_HOME="$testdir/state" HYPRLAND_NO_SD_VARS=1
mkdir -m 700 "$XDG_RUNTIME_DIR"
cls config init && cls gen
cls gen --loader > "$testdir/hyprland.lua"
WAYLAND_DISPLAY="$parent" Hyprland -c "$testdir/hyprland.lua" &
```

Once the window appears, select the sockets inside the private runtime directory.
Run test commands in this same terminal. Applications you launch still have access
to your normal files.

```sh
instances=("$XDG_RUNTIME_DIR"/hypr/*/.socket.sock)
displays=("$XDG_RUNTIME_DIR"/wayland-*)
export HYPRLAND_INSTANCE_SIGNATURE=$(basename "$(dirname "${instances[0]}")")
export WAYLAND_DISPLAY=$(basename "${displays[0]}")
hyprctl monitors
cls run &
cls settings &
# Optional second monitor
hyprctl output create headless
```

Close the nested session and exit the temporary Bash shell when finished.

The nested session sees your physical keyboard and mouse, and a modifier held while you
click into it can stay stuck. If keys act oddly, press and release SUPER once inside the
window.
