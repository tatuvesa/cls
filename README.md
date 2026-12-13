# CLS — Coasting Larp Shell

A Hyprland shell written in Rust + GTK4. It tries to feel like
[DankMaterialShell](https://github.com/AvengeMedia/DankMaterialShell) while using a
fraction of the memory.

> **Honesty corner.** "Coasting Larp Shell" is accurate. The project coasts along while
> larping as hand-crafted software. Most of the code was written by a machine, with a
> human pointing at things and saying "no, *that* one". Read it, borrow from it, laugh at
> it. Just don't put it in a pacemaker.

It's a fun project for me, my friends and anyone who stumbles onto it. Take whatever is
useful.

**→ [Installation guide](INSTALL.md)**

Quick install (interactive installer with starter defaults):

```sh
curl -fsSL https://raw.githubusercontent.com/tatuvesa/cls/main/install.sh | bash
```

To try CLS inside your existing Wayland desktop without touching your session, run `./scripts/preview.sh` from
the repository. It builds CLS and opens a nested Hyprland with separate settings.
See [preview instructions](INSTALL.md#trying-it-without-touching-your-session).

## What works

- **Bars on any edge.** Top, bottom, left or right, as many as you like, on every monitor
  or on chosen ones.
  - Full-width or floating style.
  - Auto-hide, exclusive zone and layer.
  - Per-bar opacity, border, padding, and font and icon scale.
  - Widget styles: plain or pills.
- **Widgets:**
  - launcher button
  - workspaces (numbers or dots, scroll to switch)
  - clock (strftime formats, separate vertical format; click for theme-matched Calendar & live analog clock flyout)
  - window title (width-capped with smooth rotating marquee)
  - CPU, RAM and optional VRAM (`vram`, disabled by default) — click for a live 3-tab System Monitor flyout (`CPU | RAM | VRAM`) with theme-matched sparklines, per-core bars, APU GTT/VRAM separation, top processes, and Process Monitor shortcut (never wakes runtime-suspended dGPUs)
  - notifications bell (how many are waiting; shows when Do Not Disturb is on)
  - control center button (opens the Control Center)
  - media player: what's playing in any MPRIS app with rotating title marquee, animated theme-matched equalizer bars in the bar and flyout, play / pause, previous and next (click title for anchored flyout)
  - system tray, with the apps' own menus
  - volume (click for animated acoustic wave slider, output devices, and **Audio settings…** shortcut; scroll to change it, middle-click to mute), plus volume keys, microphone mute (`XF86AudioMicMute`), and OSD
  - network (wired, Wi-Fi with signal and name, VPN, "no internet"; click for a flyout with animated signal radar, Wi-Fi switch, nearby networks, and **Network settings…** shortcut)
  - bluetooth (BlueZ adapter with automatic `rfkill` unblocking; click for power toggle, live scanning, one-click pair & connect, and connected device battery badges)
  - battery & laptop power (hidden on desktops; click for an animated battery flyout — liquid wave on battery, rising energy bubbles & pulsing bolt while charging, sad face when low — plus live wattage, battery health & cycle count, power profile switcher, conservation / charge-limit mode, and keyboard backlight control)
  - clipboard button (opens the history)
  - notepad button (opens the notepad)
  - updates (how many package updates wait, from pacman/AUR/Flatpak, dnf, apt or zypper;
    click for the list and "Update all" in your terminal; hidden while you're up to date)
  - separator and spacer
- **Per-monitor workspaces & workspace animations**, niri style. Every monitor has its own 1–9.
  `SUPER + 2` means "workspace 2 *of the monitor I'm on*", so it never yanks you onto
  another screen, out of a fullscreen game for example. Includes 7 Hyprland 0.57 spring & bezier workspace switching presets (`Slide fade spring`, `Overshoot slide`, `Fluid slide`, `Depth slide`, `Vertical slide`, `Fade`, `None`) under **Settings → Workspaces**.
- **Workspace Overview (`SUPER + Tab`).** Centered workspace grid with three preview modes (**Live** via Wayland `ext-foreign-toplevel-list-v1` + `ext-image-copy-capture-v1`, **Simplified** mini-maps, or **Icons**), drag-and-drop window moving between workspaces, click-to-focus, and keyboard navigation (`1–9`, arrows, `Enter`, `Esc`), configurable under **Settings → Overview**.
- **Alt-Tab that reaches every window.** Hold Alt and tap Tab for your windows in
  most-recently-used order, then let go to switch. Picking a window brings it forward
  wherever it hides:
  - behind other floating windows (it's raised to the top);
  - in an inactive group tab (the tab switches);
  - under a fullscreen window (that window leaves fullscreen);
  - on another workspace or monitor.

  The one exception: a tiled window under a floating one gets focus but stays underneath,
  because Hyprland always draws floating windows on top.

  More keys:
  - A quick tap flips to the previous window without drawing anything.
  - Alt + the key above Tab cycles the windows of the current app.
  - Escape cancels.

  Hyprland handles the keys and CLS only draws the list, so keyboard focus never leaves
  your window, even a fullscreen game. List or grid view, and scope set to all windows,
  this monitor or this workspace.
- **Window zones** (optional). Pick a numbered rectangle with the mouse or keyboard, or enable **Drag-to-snap** (**Settings → Zones**) to snap windows by holding a modifier while dragging.
  CLS floats just the window you snap. Hyprland keeps tiling everything else.
  Choose from six layouts per monitor or draw your own, adjust the gap and assign your own
  shortcuts. Start under **Settings → Zones**. Zones are off by default and ship without shortcuts.
- **Displays & Night light** (optional). Arrange outputs by dragging, save **Display profiles** that auto-switch on hotplug, and set resolution, refresh rate,
  scale, rotation, mirroring, adaptive sync, 10-bit colour and HDR. A change takes effect
  at once and reverts after 15 seconds unless you press **Keep**. Off by default; your Hyprland
  config stays in charge until you turn on **Settings → Displays → Manage displays with CLS**. Built-in **Night light** uses `wlr-gamma-control` directly (manual, scheduled, or local sunrise/sunset, with fullscreen/app pause rules).
- **Notifications.** CLS is the notification daemon: popups with pictures, progress bars
  and action buttons, a history behind the bell (`SUPER + N`), per-app rules (mute, hide from history, allow in Do Not Disturb, urgency override — also via right-click on any notification), and Do Not Disturb.
  - Popups pause while the pointer is on them. Click one to open its app, middle-click
    to dismiss. Repeats of a message only restart its popup.
  - Six positions, the focused monitor or a fixed one, per-urgency timeouts, an optional
    countdown bar, popups over fullscreen windows, and a privacy mode that hides message
    text in popups.
  - The history survives restarts; buttons on old notifications still work while their app
    runs. Critical notifications can still pop up during Do Not Disturb.
  - If another notification daemon (`mako`, `dunst`, `swaync`) is running, stop it so CLS can own `org.freedesktop.Notifications` (CLS waits and takes over once it exits).
- **Docks.** As many as you like, on any edge and any monitors.
  - **Placement → Center on the whole screen** keeps the dock at the monitor midpoint
    even with a bar on one side. Leave it off to center within the available space.
  - Pinned apps first, then running ones, one icon per app (or per window) with dots, a
    line or a number for open windows.
  - Click starts an app or focuses it; clicking a focused app cycles its windows, and so
    does scrolling. Focusing reaches hidden windows the same way Alt-Tab does.
  - Middle click opens a new window (or closes one). Right click lists the app's windows
    and offers new window, pin / unpin and close.
  - Drag pinned icons to reorder them, or drop a running app among them to pin it.
  - Hiding: never, auto-hide, or intellihide (only while a window is under the dock),
    plus a keybind that shows it on demand.
  - Magnify on hover, icon size, spacing, padding, opacity, border, launcher button and
    separator.
- **App launcher** (`SUPER + space`):
  - icons, list or grid view, `micro` / `small` / `medium` / `large` sizes, 9 positions;
  - **Relative trigger positioning & slide-out animations**: clicking the bar or dock launcher button opens the launcher from that button's edge/corner with 8 animation styles (`Standard`, `Directional`, `Slide`, `Depth`, `Fluid`, `Elastic`, `Zoom`, `Fade`) and smooth slide-out exit transitions across the launcher, OSD, flyouts, Control Center, and Process Monitor;
  - **Spotlight extras**: inline math calculator (`2+2`, `= sqrt(144)`), shell command runner (`> cmd`), and quick CLS actions (`? query`);
  - fuzzy search, most-used apps first, terminal apps open in your terminal.

  It keeps the keyboard while open, even with focus-follows-mouse; a click anywhere else
  closes it. It can run as its own short-lived process, so it uses no memory while closed.
- **Power menu** (`SUPER + X`) & **Process monitor** (`SUPER + M`). Standalone overlays: configurable grid/list session power menu with confirmation and keyboard `1–N` / arrow selection, plus a live searchable/sortable **CPU, System RAM & GPU VRAM** process manager (separating regular `Pss` system RAM from per-process DRM `vram + gtt` and APU GTT) with two-click Terminate.
- **Clipboard history** (`SUPER + V`). Text and images, newest first, with search. Enter
  copies an entry again, Ctrl+P pins it, Shift+Delete removes it.
  - Copies a password manager marks as secret are never stored.
  - Kept across restarts in `~/.local/state/cls/clipboard`, readable only by you. Pinned
    entries always stay; turn off **Keep after restarts** to keep only those.
  - Keeps the clipboard alive when the app you copied from closes.
- **Notepad** (`SUPER + SHIFT + N`). Scratch notes in tabs that slide in from the side
  (or a normal window), saved as you type, plus text files opened from disk.
  - Ctrl+T new note, Ctrl+O open a file, Ctrl+S / Ctrl+Shift+S save a file, Ctrl+F find,
    Ctrl+W close the tab (click × twice for a tab with text). Double-click a tab to rename it.
  - Files changed on disk reload by themselves; if you have unsaved edits, you choose.
  - Notes live in `~/.local/state/cls/notepad`, readable only by you. Settings → Notepad
    (or `cls ipc notepad import-dms`) copies your DankMaterialShell notepad tabs over.
- **Dash** (`SUPER + Y`). A popup with two pages:
  - **Wallpapers**: a paged thumbnail grid of your wallpaper folder with search, arrow keys
    and Enter, a random pick, and a monitor menu to set one monitor or all of them.
  - **Media**: album art, title, artist and album, a seek bar, previous / play / next,
    shuffle and repeat, and chips to switch between players.
  - Ctrl+Tab or Alt+1 / Alt+2 switches pages; `cls ipc dash media` opens a page directly.
- **Applications** (Settings → Applications):
  - Default apps for the browser, mail, files, terminal, text, images, video and more.
  - Autostart: list, switch off, remove or add apps and commands
    (`~/.config/autostart`). CLS can start them itself in sessions where nothing else does.
  - Per-app launch options: name, icon, extra arguments, environment variables, a command
    prefix (`gamemoderun`, `mangohud`, …), the discrete GPU, or hiding the app.
  - Icon rules for windows whose class doesn't match their desktop file.
- **Window rules** (Settings → Window rules). Float, tile, fullscreen or maximize windows,
  set their size, position, workspace, monitor and opacity, pin them, and more, by class
  or title. Start from an open window. Rules you already have in your Hyprland config are
  listed for reference.
- **Interactive screenshots** (`SUPER + SHIFT + S` region, `Print` full screen). Captures in memory, immediately copies the image to the Wayland clipboard, and pops a compact blurred top-right preview toast with **Save** (`~/Pictures/Screenshots/`), **Save As…**, and **Discard**.
- **Native Wayland login greeter (`cls-greeter`).** Standalone Rust + GTK4 login screen for `greetd` + `start-hyprland` with silent VT1 handoff, live authentication spinner, fade-to-dark login transition, automatic CLS palette/wallpaper sync, and configurable corner rounding under **Settings → Appearance → Lockscreen and greeter** (including one-click **Preview** and **Apply to boot greeter** via polkit).
- **Wallpaper manager.**
  - Four bundled starter wallpapers (`assets/wallpapers/`, defaulting to `night-peaks.jpg`),
    folder browser with thumbnails, per-monitor wallpapers, automatic cycling (`cycle_minutes`,
    `cycle_random`), and next / previous / random from the CLI or a keybind.
  - Draws the wallpaper itself by default with **content-aware GPU transitions** (`Focus bloom`, `Focus morph`, `Focus wipe`, `Crossfade`, `None`) that detect each image's visual focal point off-thread, run Matugen syncing lazily after transitions without triggering Hyprland reload banners, and automatically suppress Hyprland's default mascot wallpaper. It can also hand off to hyprpaper, swww or any command, at your own risk.
- **Control Center.** Quick toggles (Wi-Fi, Bluetooth, Do Not Disturb, Power Profile, Keep
  Awake, Theme Mode, Night Light, Keyboard Backlight on laptops, **Low Power mode**, and **Gaming mode**), volume and brightness sliders, mini media card, clickable
  system status pills, and an inline two-click power menu (Lock, Suspend, Reboot, Power off).
- **Modes (Low Power & Gaming)** (`Settings → Modes`, `cls ipc mode low-power|gaming|normal`). Instant, non-destructive runtime switches that change the power profile (`power-saver` / `performance`), drop high-refresh displays (`120 Hz → 60 Hz`), cap brightness, turn off keyboard backlight & optional Bluetooth, enable Hyprland `render:direct_scanout` / fullscreen VRR / `misc:render_unfocused_fps = 1`, unload the wallpaper & docks (and optionally bars), pause background bar polling & animations (which also auto-pause whenever any window is fullscreen), disable blur/shadows/shaders/translucency, and restore your exact baseline cleanly on exit with zero Hyprland reload banner.
- **On-screen display (OSD).** Configurable slide-in / slide-out pill for volume, microphone mute, brightness, keyboard backlight (`UPower` + `POLLPRI`), power profile, camera privacy switch (V4L2 E-shutter, ACPI `camera_power`, USB kill-switch), airplane mode (`/dev/rfkill`), laptop touchpad toggle (`XF86TouchpadToggle/On/Off` via Hyprland `hl.device`), Caps Lock, and Fn Lock (`POLLPRI`) under **Settings → On-screen display**.
- **Theme mode, Matugen, per-element custom colours & background-only app translucency** (`Settings → Appearance`, `Settings → Colors`, `Settings → Hyprland`). `System / Auto / Dark / Light`
  mode switch (`System` follows desktop portal/`gsettings`; `Auto` picks dark or light from the
  current wallpaper via `matugen -m smart`), live dark/light sync for `cls-settings`,
  optional Material You palette extraction applied live to CLS and Hyprland window/group borders,
  **per-surface and per-widget custom colour overrides** (`[theme.colors]` — override any bar, dock, individual bar widget, flyout, Control Center, launcher, overview, OSD, notification, overlay, Hyprland border, or lockscreen colour independently while keeping Matugen on for Auto slots, preserving blur/translucency and Low Power opaque mode),
  background-only window translucency (`hyprland.window_opacity`, keeping text 100% opaque unless `affect_text_opacity` is enabled),
  and automatic theme exports for **GTK4** (`Nautilus`, `Loupe`, `GNOME Text Editor`), **GTK3**
  (`polkit-gnome`, `Thunar`), **terminals** (`Ghostty`, `Kitty`, `Foot`), **`fastfetch`** (custom CLS block logo + live truecolor palette), **`btop`** (live Matugen `cls.theme` with blur-friendly transparent background + `SIGUSR2` live reload), and **`hyprlock`**
  (wired up in one step with `cls theme link`, `install.sh`, or `cls setup`).
- **Input & Power settings** (`Settings → Input`, `Settings → Power`). Opt-in Hyprland keyboard/mouse/touchpad configuration written to `cls.lua`, plus power profiles, smart non-spamming low-battery alerts (every 5% at/below 20% with longer duration and a persistent stern warning at ≤ 5%), and `ext-idle-notify-v1` lock/DPMS/suspend timers.
- **Settings app** (`SUPER + comma`):
  - The sidebar groups pages the DMS way, each with a coloured icon and a short summary:
    - **Look:** Appearance (live desktop preview over your wallpaper, colour swatches,
      surfaces, borders, fonts) and Wallpaper.
    - **Shell:** Bars (with a Starter layouts popover), Bar widgets, Dock, Launcher, Dash and Notepad.
    - **Alerts:** Notifications and On-screen display.
    - **Windows:** Workspaces (including 7 switch animation presets), Overview, Alt-Tab, Zones and Window rules.
    - **Devices:** Displays, Audio (output/mic volume, port switcher, per-app mixer/routing, card profiles), Network (Wi-Fi, 802.1X Enterprise, hidden networks, saved profiles, VPN import, hotspot), Input, Keybinds and Power.
    - **System:** Applications, Clipboard, Hyprland (opt-in window look and layout) and Performance.
    - **About.**
  - **Search settings** at the top of the sidebar (or Ctrl+F) finds any option by its
    name, description, page or section, and also matches words like "monitor" (Displays),
    "taskbar" (Bars, Dock) or "color" (for "colour"). Results show where each option lives;
    Enter or a click opens the page, unfolds the section around the option, scrolls to it
    and lights it up for a moment. Esc clears the search.
  - There is no Apply button. Every change takes effect as you make it. When a change ends
    up in Hyprland (keybinds, blur, window rules, input, window look, displays, zone
    shortcuts), the shell rewrites `cls.lua` and reloads Hyprland, as long as your
    `hyprland.lua` loads it.
  - An option you changed gets a reset button (↶) that puts its default back. The button
    only shows while the value differs from the default. **Keybinds → Reset all keybinds**
    restores the whole set.
  - The window wears the CLS theme: your palette (or Matugen's), panel opacity, corner
    radius and font, and Hyprland blurs it like the rest of the shell.
- **First-time setup wizard** (`cls setup`). Launches automatically on a clean install (when no `config.toml` exists yet) and can be re-opened anytime with `cls setup` or **Settings → About → Run setup…**:
  - tours CLS's features and runs a live environment check (Hyprland Lua IPC, `matugen`, audio/network/bluetooth services, polkit agent, screen locker);
  - live desktop preview while picking from the 4 bundled wallpapers (or a custom image), toggling Matugen dynamic colours or built-in colour schemes, adjusting corner rounding and transparency, setting up a starting bar and optional dock, and configuring default apps & Hyprland integration.
- **Keybinds.**
  - Sensible defaults (inspired by DMS), rebindable in settings: record a key combination, enable or disable a
    bind, or bind any command. Volume and media keys work out of the box, also on the
    lock screen.
  - A combination is only saved once it's complete and Hyprland knows the key; while you
    type, a field Hyprland couldn't use turns red.
  - CLS takes over the keys it uses from earlier binds in your Hyprland config, so nothing fires
    twice. Your other binds aren't touched.
- **Blur** behind every translucent CLS surface (bars, dock, launcher, Alt-Tab, popups and flyouts,
  notepad, dash, process list, power menu, screenshot toast, OSD, greeter) and translucent GTK4/terminal windows, using both Hyprland layer/compositor rules and GTK 4.24 `backdrop-filter: blur(12px)` (never drawn behind opaque windows or hidden docks/bars).
- **Bad keys don't break your config.** A keybind Hyprland doesn't know is skipped, and
  one notification lists every skipped key.
- **Live reload** of `config.toml` and `style.css`, plus monitor hotplug. Hotplugging never
  renumbers existing monitors' workspaces.

### Not yet

This is the rest of [the plan](docs/PLAN.md), roughly in order:

- a built-in polkit agent (for now `install.sh`, `cls setup`, and `cls.lua` auto-start `polkit-gnome`, which
  automatically inherits CLS's GTK3 `cls-colors.css` theme)
- post-update "What's new" sheet (first-time setup wizard is now implemented via `cls setup`)
- built-in session lock screen (`cls-greeter` handles boot login via `greetd`; in-session locking currently invokes `hyprlock` / `swaylock` / `gtklock`)
- file search in the launcher
- the rest of DMS's dash (weather, calendar events), a colour picker and a
  keybind cheatsheet
- plugins

[`docs/DMS-PARITY.md`](docs/DMS-PARITY.md) tracks which DMS settings exist so far, and
ends with a list of smaller DMS features still to port.

## Memory

Measured live on Hyprland 0.57.2 (2880×1800 @ 1.5× HiDPI, hybrid AMD Radeon 780M iGPU + NVIDIA dGPU) via `/proc/<pid>/smaps_rollup`:

- **Private (USS)** (`Private_Clean + Private_Dirty`) is memory exclusively owned by CLS.
- **PSS** adds a proportional share of shared GTK4/system libraries.
- **RSS** (`ps`) counts all shared libraries in full.

| What's running | Private Dirty | PSS | RSS |
|---|---:|---:|---:|
| Full shell idle on **Vulkan** (top bar + intellihide dock + native 2880×1800 GPU wallpaper + notifications, lazy disk-backed clipboard, tray, audio, Wi-Fi, Bluetooth, battery, camera/rfkill/LED watchers) | **~33 MB** | **~64 MB** | **~117 MB** |
| + after opening Clipboard (with 14 MB screenshots) & Live Overview (`SUPER + Tab`) | ~53 MB | ~85 MB | ~141 MB |
| Minimal bar-only session (`cairo`, no built-in wallpaper, no dock) | ~12–18 MB | ~21–30 MB | ~50–60 MB |
| Launcher (`unload_on_close = true`), closed | 0 MB | 0 MB | 0 MB |
| Settings app (`cls-settings`), while open (separate process) | ~86 MB | ~103 MB | ~157 MB |
| Settings app, closed | 0 MB | 0 MB | 0 MB |
| Boot greeter (`cls-greeter`), during login (exits once session starts) | ~73 MB | ~101 MB | ~153 MB |

How CLS stays this light even with **Vulkan** enabled:
- **Hybrid-GPU Vulkan ICD filtering**: automatically restricts `VK_DRIVER_FILES` to the boot AMD/Intel iGPU on hybrid laptops, avoiding ~23 MB PSS (~43 MB RSS) of unused NVIDIA Vulkan libraries and preventing dGPU wakeups.
- **Exact physical wallpaper decoding**: decodes at exact monitor resolution (e.g. `2880×1800` 3-byte RGB instead of GTK's integer-rounded `3840×2400`) and drops `glycin`'s `/memfd:glycin-frame` immediately.
- **Lazy disk-backed clipboard**: persisted clipboard images stay on disk until copied or previewed, and thumbnails evict when the panel closes.
- **Allocator tuning**: pins glibc `M_ARENA_MAX = 2`, `M_MMAP_THRESHOLD = 256 KB`, and `M_TRIM_THRESHOLD = 256 KB`, returning transient allocations to the OS immediately.

Renderer choice (`performance.renderer`), bars without built-in wallpaper:

| Renderer | Private (USS) | PSS |
|---|---|---|
| `cairo` (default) | ~12 MB | ~20 MB |
| `gl` | ~37 MB | ~52 MB |
| `vulkan` / `auto` | ~33–45 MB | ~55–64 MB |

Animated flyout graphics (clock, sparklines, battery wave, audio waveform, media equalizer, network radar) only tick while their popup is mapped and stop immediately on close. All background services are event-driven (D-Bus, PipeWire, `/dev/rfkill`, V4L2/LED `POLLPRI`), keeping idle CPU near 0%.

## Quick start

The full version, with dependencies, clean-install notes and troubleshooting, is in
[INSTALL.md](INSTALL.md).

One-line interactive installer:

```sh
curl -fsSL https://raw.githubusercontent.com/tatuvesa/cls/main/install.sh | bash
```

Or build and install manually:

```sh
cargo build --release --locked
install -Dm755 -t ~/.local/bin target/release/cls target/release/cls-settings target/release/cls-greeter
install -Dm644 -t ~/.local/share/cls/wallpapers assets/wallpapers/*
cls theme link       # links GTK4, GTK3, Ghostty/Kitty/Foot themes
cls gen              # ~/.config/cls/hypr/cls.lua: blur rule, workspaces, keybinds
cls gen --loader     # the lines to paste at the END of ~/.config/hypr/hyprland.lua
cls run              # opens the First-Time Setup Wizard automatically (or run `cls setup`)
```

**CLS never edits your Hyprland config on its own.** The installer asks before touching it
(and backs it up first), or you can paste the loader yourself. It wraps the `dofile` in a
`pcall`, so a missing or broken `cls.lua` shows a notification instead of breaking Hyprland.

## Using it

### CLI

```text
cls [run] [--no-setup]                     start the shell (opens setup on first run)
cls setup                                  launch the guided setup wizard
cls settings                               open the settings app
cls ipc launcher [toggle|open|close]       show or hide the launcher
cls ipc launcher search TEXT               open the launcher with TEXT typed in
cls ipc overview [toggle|open|close]       show or hide the workspace overview (SUPER + Tab)
cls ipc switcher next|prev|app|confirm|cancel   drive Alt-Tab (normally the keys do this)
cls ipc dock [toggle|show|hide]            show auto-hiding docks, or let them hide again
cls ipc zones pick                       show the numbered picker for the focused window
cls ipc zones 1|2|3|4                    snap directly to a zone in the current layout
cls ipc zones 1-2                        span zones 1 to 2 (any N-M)
cls ipc zones next|prev|unsnap|cancel    cycle, return to tiling or dismiss the picker
cls ipc displays identify                show each output's name on it for 4 seconds
cls ipc displays profile NAME            apply a saved display profile
cls ipc notifications [toggle|open|close]  show or hide the notification history
cls ipc notifications dnd|dnd-on|dnd-off   switch Do Not Disturb
cls ipc notifications clear | dismiss      dismiss everything / the newest popup
cls ipc clipboard [toggle|open|close]      show or hide the clipboard history
cls ipc clipboard clear                    forget the history (pinned entries stay)
cls ipc notepad [toggle|open|close]        show or hide the notepad
cls ipc notepad import-dms                 copy DankMaterialShell's notepad tabs into CLS
cls ipc dash [toggle|open|close] [wallpapers|media]  show or hide the dash, or switch page
cls ipc control-center [toggle|open|close] show or hide the control center
cls ipc power-menu [toggle|open|close]     show or hide the standalone power menu (SUPER + X)
cls ipc processes [toggle|open|close]      show or hide the process monitor (SUPER + M)
cls ipc night-light [toggle|on|off|status] control built-in Wayland night light
cls ipc audio up|down|mute|mic-mute|PERCENT  change volume or toggle mic mute with OSD
cls ipc brightness up|down|PERCENT         change screen brightness
cls ipc touchpad [toggle|on|off]           toggle or set laptop touchpad enabled state with OSD
cls ipc power-profile <profile|cycle>      switch power profile
cls ipc osd test | camera|airplane|touchpad|caps-lock|fn-lock on|off | kbd-backlight N
                                           show a sample or hardware OSD pill
cls screenshot [region|full]               capture to clipboard + Save/Discard preview toast
cls greeter sync | preview | config        sync theme to greetd, preview, or print configs
cls ipc theme matugen                      re-generate wallpaper colours with matugen
cls ipc theme mode system|auto|dark|light|toggle  switch theme mode
cls theme link [--terminal NAME]           export CLS colours & link GTK4/GTK3/terminal themes
cls ipc media play-pause|next|previous     control the current player (play, pause, stop too)
cls ipc reload | quit                      re-read the config / stop the shell
cls gen [--stdout | --loader]              write cls.lua / print it / print the loader
cls wallpaper set IMAGE [--monitor NAME]
cls wallpaper next | prev | random [--monitor NAME]
cls wallpaper list | get
cls config init | show | check
cls ws focus | move | move-silent N        workspace N of the focused monitor
```

### Per-monitor workspaces

Hyprland has one global list of workspaces, so CLS gives each monitor a block of ids.
With the defaults, the first monitor owns 1–9, the second 11–19, the third 21–29. Bars
show the local numbers 1–9.

Monitors are numbered by `workspaces.monitor_order` first, then in the order they were
connected. Plugging in a monitor never renumbers the others. To pin the order:

```toml
[workspaces]
monitor_order = ["DP-1", "HDMI-A-1"]
```

The generated Lua has helpers you can bind yourself or call from a script:

```lua
cls.focus(3)        -- workspace 3 of the focused monitor
cls.move(3)         -- move the focused window there (follows, see workspaces.move_follows)
cls.move_silent(3)  -- move it without following
```

```sh
hyprctl eval 'cls.focus(3)'   # the same from a shell
cls ws focus 3                # or through the CLI
```

### Configuration

Everything lives in `~/.config/cls/config.toml`, and only the keys you change need to be
there. [`examples/config.toml`](examples/config.toml) lists every option with its default
and a comment. The settings app edits the same file. `cls config check` validates it and
warns about duplicate keybinds.

Add bars by repeating `[[bars]]`:

```toml
[[bars]]
name = "main"
edge = "top"
start = ["launcher_button", "workspaces"]
center = ["clock"]
end = ["window_title", "separator", "media", "tray", "cpu", "memory",
       "network", "audio", "battery", "notifications"]

[[bars]]
name = "side"
edge = "left"
monitors = ["HDMI-A-1"]   # empty = every monitor
style = "full"            # or "floating"
size = 44
start = ["workspaces"]
end = ["tray", "network", "audio", "battery", "clock"]
```

Alt-Tab has its own section; the keys follow `modifier`:

```toml
[switcher]
modifier = "ALT"          # or "SUPER", "CTRL"
scope = "monitor"         # only windows on the focused monitor
view = "grid"
```

### Window zones

In **Settings → Zones**, enable zones and choose a layout. Assign just the picker
shortcut if you want to keep global bindings sparse. Shortcuts reach Hyprland as soon as
you finish typing them. Layout and gap changes apply to your next snap.

Click a zone or press its number. To span zones, drag from one zone to another, or
hold **Shift** while clicking zones or pressing their numbers and then let go of Shift
(**Enter** works too). The window fills the rectangle around the chosen zones, gaps
included, so zones 1 and 4 of a 2 × 2 grid give the whole screen. **Esc** cancels.
**Backspace** returns a snapped window to tiling. These keys work only while the picker
is open. The settings page shows each layout to scale on your monitors. The picker uses the
window's monitor and leaves room for reserved bars and docks. Ungroup grouped windows
first. Apps can enforce minimum sizes. Moving a snapped window manually leaves it floating.

**Custom layouts.** Under **Custom layouts**, **New…** opens an editor that starts from the
default layout. Click a zone to split it where you click, or hold **Shift** to split it the
other way. Drag a line between zones to resize. Drag across zones or **Ctrl**+click them,
then **Merge selected** joins them into the smallest rectangle that covers them. **Ctrl+Z**
undoes. A saved layout shows up in every layout list on the page, and renaming it keeps
the monitors that use it. Zones are numbered left to right, starting with the top row.

```toml
[zones]
enabled = true
layout = "columns"        # columns, thirds, rows, grid, priority, focus or a custom name
gap = 8                   # logical pixels around and between zones
drag_snap = true          # hold drag_modifier while dragging to snap into a zone
drag_modifier = "SHIFT"   # SHIFT, CTRL, ALT
drag_bind = "SUPER + mouse:272"
unsnap_on_drag = true

[zones.monitors]
DP-1 = "priority"         # wider middle column on this output
HDMI-A-1 = "Coding"       # a custom layout

[zones.keys]              # optional, each value is a Hyprland key combination
# Available actions are pick, next, prev, unsnap, 1, 2, 3 and 4.
# Spans have no shortcut actions. Use the picker or `cls ipc zones 1-2` in your own binds.

[[zones.layouts]]         # written by the layout editor
name = "Coding"
columns = [1, 1, 1, 1]    # relative widths
rows = [1, 2]             # relative heights
cells = [[1, 2, 3, 4], [1, 2, 3, 5]]  # zone number per cell, 0 = no zone
```

### Displays

**Settings → Displays** shows your outputs to scale. Drag one to move it: it snaps to the
edges of the others and never overlaps them. Click one to change its resolution, refresh
rate, scale, rotation, position, mirroring, adaptive sync, bit depth and colour gamut. Scales
are limited to values that give whole logical pixels, as Hyprland requires. **Identify**
shows each output's name on it.

The page is read-only until you turn on **Manage displays with CLS**. That copies what
Hyprland runs now into `config.toml`, so nothing changes yet, and from then on cls.lua
carries one `hl.monitor` line per output. Each change goes to Hyprland straight away, and
a bar at the top of the window asks whether to keep it. If you don't answer within 15 seconds (say the
screen went black), the previous settings come back. **Revert** under the arrangement does
that at once, and so does closing the settings window before you keep the change. Settings for an unplugged output are
kept for when it returns.

If your own Hyprland config also has monitor lines, the page
lists them. cls.lua wins for the outputs it covers when it loads after them. Turn the switch
off to hand displays back to your config at the next Hyprland reload.

```toml
[displays]
managed = true
auto_switch_profiles = true

[[displays.profiles]]
name = "Desk"
monitors = ["DP-1", "DP-2"]

[displays.outputs.DP-1]
mode = "3840x2160@240.00"   # or preferred, highrr, highres
position = "2560x0"         # logical pixels, or auto
scale = 1.5                 # 0 = automatic
transform = 0               # 0–3 rotate by 90° steps, 4–7 also flip
vrr = 2                     # 0 off, 1 on, 2 fullscreen only; leave out for misc:vrr
bitdepth = 10
cm = "hdr"                  # auto, srgb, wide, dcip3, dp3, adobe, edid, hdr, hdredid
sdr_brightness = 1.2        # SDR content while HDR is on
sdr_saturation = 1.0
mirror = ""                 # another output's name to mirror it

[displays.outputs.DP-2]
enabled = false

[night_light]
enabled = true
mode = "location"           # manual, schedule, location
night_temp = 3800
day_temp = 6500
pause_fullscreen = true
```

### Notifications

CLS shows the notifications apps send (it owns `org.freedesktop.Notifications` on the
session bus). Popups appear in the top-right corner of the focused monitor by default and
go to the history when they time out. Click the bell, press `SUPER + N` or run
`cls ipc notifications` to see the history. Right-click the bell for Do Not Disturb.

Only one program can be the notification daemon. If another daemon (`mako`, `dunst`,
`swaync`, …) already has the job, CLS waits in line, the bell is greyed out, and CLS takes
over as soon as the other one exits. It never pushes another daemon out.

Everything is under **Settings → Notifications**. **Try it** sends a test notification.

```toml
[notifications]
enabled = true
position = "top_right"       # top_center, top_left, bottom_right, bottom_center, bottom_left
monitor = ""                 # an output name; empty follows the focused monitor
width = 380
max_popups = 4               # older popups go to the history early
timeout_low = 5000           # milliseconds per urgency; 0 keeps a popup until dismissed
timeout_normal = 5000
timeout_critical = 0
ignore_app_timeout = false   # use the timeouts above even when an app asks for its own
over_fullscreen = false
privacy = false              # popups show only the title
timeout_bar = false
dnd_allow_critical = true
history_max = 50
history_days = 7             # 0 keeps them

[[notifications.rules]]
app = "*discord*"
mute = true
hide_from_history = false
allow_in_dnd = false

[widgets.notifications]
show_count = true
```

The history and the Do Not Disturb state are kept in `~/.local/state/cls/notifications.toml`.
Pictures that apps send as raw pixels are not saved, so old entries show the app icon
instead.

### Clipboard

`SUPER + V`, the clipboard button or `cls ipc clipboard` shows what you copied. Type to
search; Enter copies the selected entry again (paste it with Ctrl+V as usual), Ctrl+P pins
it, Shift+Delete (or Delete with an empty search) removes it.

CLS watches the clipboard through Hyprland's data-control protocol, so it needs no
`wl-paste` running. Entries a password manager marks as secret
(`x-kde-passwordManagerHint`) are skipped. Turning the history off stops CLS from watching
the clipboard at all.

```toml
[clipboard]
enabled = true
max_entries = 100        # pinned entries come on top of these
max_entry_kb = 5120      # bigger copies are skipped
images = true
persist = true           # false keeps only pinned entries over a restart
keep_on_close = true     # keep what you copied when the app you copied from closes
width = 560
height = 600
```

### Notepad

`SUPER + SHIFT + N`, the notepad bar button or `cls ipc notepad` opens it. Every tab is
either a note, kept in `~/.local/state/cls/notepad` as you type, or a file you opened with
Ctrl+O. Files are only written when you press Ctrl+S, unless you turn on
`autosave_files`; until then CLS keeps a recovery copy of your edits, so closing the
notepad or the shell loses nothing.

| Keys | Does |
|---|---|
| Ctrl+T / Ctrl+N | new note |
| Ctrl+O | open a file |
| Ctrl+S / Ctrl+Shift+S | save the file / save as |
| Ctrl+F, Enter, Shift+Enter | find, next, previous |
| Ctrl+W | close the tab |
| Ctrl+Tab, Ctrl+PageUp / PageDown | next / previous tab |
| Esc | stop renaming, close find, then close the notepad |

Double-click or right-click a tab to rename it, middle-click to close it. Closing a tab
with text in it asks for a second click.

```toml
[notepad]
mode = "panel"           # or "window" for a normal window
edge = "right"           # the side the panel slides in from
width = 560
monospace = false
font_size = 0.0          # points; 0 follows the theme
wrap = true
autosave_files = false   # write opened files as you type
```

Coming from DMS? Settings → Notepad → **Import notes from DMS** (or
`cls ipc notepad import-dms`) copies the tabs DMS keeps in `~/.local/state/dms` and
leaves DMS's own copy alone.

### Dash

`SUPER + Y` or `cls ipc dash` opens the dash on the page set by `tab`;
`cls ipc dash media` opens (or switches to) the media page, and calling it again on the
page that's showing closes it.

- **Wallpapers**: arrow keys, Page Up / Down and Home / End move around, Enter applies,
  typing searches by file name. The menu next to the search box picks all monitors or one;
  it starts on the focused monitor when you already use per-monitor wallpapers.
- **Media**: Space plays or pauses, N / P next and previous, Left / Right seek 5 seconds.
  Click the seek bar to jump. With two or more players, chips at the bottom switch between
  them.

```toml
[dash]
tab = "wallpapers"   # or "media"
width = 920
height = 600
columns = 4          # wallpapers per row
```

### Updates widget

Add `updates` to a bar to see waiting package updates. CLS asks `checkupdates` (from
`pacman-contrib`, which never touches the system's package database), `dnf`, `apt` or
`zypper`, plus `paru -Qua` / `yay -Qua` for the AUR and `flatpak remote-ls --updates`.
Checks only run while a bar shows the widget. **Update all** opens your terminal with
`command`, or a fitting one for the package manager CLS found, and checks again when the
terminal closes.

```toml
[updates]
interval_minutes = 360
aur = true
flatpak = true
notify = true             # a notification when more updates show up
hide_when_current = true
command = ""              # e.g. "paru -Syu"; empty picks one
ignore = ["linux"]        # never counted
```

### Applications and window rules

**Settings → Applications** sets default apps (written to `~/.config/mimeapps.list`, the
terminal also to `xdg-terminals.list`), manages autostart entries in
`~/.config/autostart`, and holds per-app launch options. Launch options apply wherever CLS
starts the app: the launcher, the dock and autostart.

```toml
[apps."steam.desktop"]
args = "-silent"
prefix = "gamemoderun"       # goes in front of the app's command
env = { MANGOHUD = "1" }
discrete_gpu = true          # switcheroo-control's choice, or DRI_PRIME=1

[apps."org.gnome.Nautilus.desktop"]
name = "Files"
icon = "system-file-manager"
hidden = false               # true hides it from the launcher

[[icon_rules]]               # windows whose class doesn't match a desktop file
class = "steam_app_*"        # * and ? globs, case-insensitive
icon = "steam"
```

CLS only starts autostart apps when `[autostart] run = true`. Leave it off in a uwsm or
systemd session: those start `~/.config/autostart` already. CLS runs them once per
Hyprland session, so restarting the shell doesn't start them again.

**Settings → Window rules** writes Hyprland window rules into cls.lua, and the shell
reloads Hyprland as you edit. Rules apply to windows opened afterwards. Class and title are
regular expressions. A rule Hyprland rejects shows a notification instead of breaking the
config.

```toml
[[window_rules]]
name = "Picture in picture"
title = "^Picture-in-Picture$"
mode = "float"               # tile, fullscreen, maximize, or leave it out
size = "640 360"             # or "50% 50%", or expressions like "monitor_w*0.3 monitor_h*0.3"
position = "monitor_w-window_w-20 monitor_h-window_h-20"   # 20 px from the bottom-right
pin = true
opacity = 0.95
extra = { rounding = 0, border_size = 0 }   # any other Hyprland rule effect
```

### Bar widgets

- **Media** follows the player that most recently started playing. Click the title to
  play or pause, middle-click to bring the player up, right-click to switch to another
  player. On vertical bars it's a single play / pause button.
- **Tray** icons: click for the app, middle-click for its second action, right-click for
  its menu (apps without a click action open the menu on a left click too). CLS acts as the
  `StatusNotifierWatcher` on the session bus (or attaches to an existing watcher if one is
  already running).
- **Volume** talks to PulseAudio or PipeWire's pulse server. Scroll to change it, click to
  mute, right-click for a mixer. The volume keys use the same step and limit.
- **Network** shows NetworkManager's main connection. Its flyout lists nearby Wi-Fi
  networks, best first (connected, then saved, then by signal), and looks again every 15 s
  while it's open (only then). Click a network to join it: a secured one asks for its
  password right in the list, and a join that fails isn't kept as a saved network, the
  same as `nmcli device wifi connect`. **⋯** on a saved network connects, disconnects or
  forgets it (**Forget** asks for a second click). NetworkManager keeps the password in
  its own profile, as `nmcli` does. CLS isn't a NetworkManager secret agent, so a network
  whose password another app kept in a keyring asks for it once.
- **Battery** reads UPower and hides itself on computers without a battery.

```toml
[widgets.media]
max_chars = 40
show_controls = true          # previous / next buttons
show_paused = true            # false: hide when nothing plays

[widgets.tray]
hide_passive = true           # icons the app marks as unimportant
hidden = ["steam"]            # ids or titles never to show

[widgets.audio]
show_percentage = true
step = 5                      # percent per scroll notch or key press
max_volume = 100              # up to 150
right_click_command = "pavucontrol"

[widgets.network]
show_name = false             # the Wi-Fi name next to the icon
click_command = "nm-connection-editor"

[widgets.battery]
show_percentage = true
warning = 20
critical = 10
```

### Docks and shortcuts

Docks repeat `[[docks]]`. Pins are desktop file ids; the dock itself rewrites this list
when you drag or pin icons:

```toml
[[docks]]
name = "dock"
edge = "bottom"
center_on_screen = true   # default false, center within the available space
hide = "intellihide"      # or "never", "auto"
icon_size = 44
indicator = "dots"        # or "line", "count", "none"
pinned = ["firefox.desktop", "org.gnome.Nautilus.desktop", "kitty.desktop"]
```

Keybind actions are `launcher`, `settings`, `reload`, `wallpaper-next`, `dock`,
`notifications`, `dnd`, `clipboard`, `notepad`, `dash`, `power-menu`, `processes`, `control-center`, `night-light`, `volume-up`,
`volume-down`, `volume-mute`, `brightness-up`, `brightness-down`, `media-play-pause`,
`media-next`, `media-previous`, or `exec:<any command>`:

```toml
[[keybinds]]
keys = "SUPER + SHIFT + w"
action = "wallpaper-next"
```

For anything the config doesn't cover, `~/.config/cls/style.css` is loaded on top of the
generated theme. Useful selectors:

- bars: `window.cls-bar`, `#bar-<name>`, `.cls-bar.top`, `.cls-bar.vertical`, `.bar-body`
- widgets: `.workspaces button.focused`, `.clock`, `.window-title`, `.media`
  (`.paused`), `.tray .tray-item` (`.attention`), `.audio` (`.muted`), `.network-widget`
  (`.offline`), `.battery` (`.charging`, `.warning`, `.critical`), `popover.cls-tray-menu`
- launcher: `.cls-launcher`
- clipboard: `.cls-clipboard`, `.clipboard-list`, `.clipboard-image`, `.clipboard-pin`
  (`.pinned`), `.clipboard-remove`, and `.clipboard-button` in bars
- notepad: `.cls-notepad` (`.windowed` as a window), `.notepad-tab` (`.active`),
  `.notepad-tab-close` (`.confirm`), `.notepad-editor`, `.notepad-find`,
  `.notepad-conflict`, `.notepad-footer`
- dash: `.cls-dash`, `.dash`, `.dash-tab`, `.dash-wall` (`.selected`, `.current`),
  `.dash-art`, `.dash-seek`, `.dash-play`, `.dash-player-chip` (`.active`)
- updates: `.updates-button` (`.has-updates`), `.updates-count`, `.updates-row`,
  `.updates-source`
- Alt-Tab: `.cls-switcher`, `.switcher-row`, `flowboxchild` (grid), `.selected`
- docks: `window.cls-dock`, `#dock-<name>`, `.cls-dock.bottom`, `.dock` (the background),
  `.dock-item.running`, `.dock-item.active`, `.dock-icon`, `.dock-dot`, `.dock-line`,
  `.dock-count`, `.dock-separator`, `popover.cls-dock-menu`; a hidden dock's window has
  `.hidden`

## Layout

```
crates/
  cls-config/     config schema, defaults, validation, presets (the single source of truth)
  cls-hypr/       Hyprland IPC and events, per-monitor workspace mapping, Lua generator
  cls/            the shell binary: CLI, bars, widgets, launcher, Alt-Tab, docks,
                  notifications, clipboard, autostart, wallpaper, CSS
  cls-settings/   the settings app (libadwaita), a separate process
```

## Testing without breaking your desktop

Everything here was developed inside a **nested Hyprland**: a Hyprland running as a window
in your normal session, with its own config. Your real session is never touched.
[INSTALL.md](INSTALL.md#trying-it-without-touching-your-session) has the recipe.
`Hyprland --verify-config -c <file>` checks a config without starting anything.

`cargo test` includes tests that run the generated Lua under a plain `lua` interpreter with
a fake `hl` API. They check that the Lua and Rust workspace mappings agree, and that the
loader never fails.

## Credits

- [DankMaterialShell](https://github.com/AvengeMedia/DankMaterialShell) (MIT) for the
  design, the keybinds, the settings and the bar this is shamelessly larping as.
- [ironbar](https://github.com/JakeStanger/ironbar) for showing that Rust + GTK4 bars work.

## License

MIT, see [LICENSE](LICENSE).
