# Rust Hyprland shell — plan

## Context
The goal is a Hyprland desktop shell in Rust that feels like DankMaterialShell (DMS) but uses far
less RAM and CPU. DMS runs on Quickshell (Qt/QML), and that is its resource bottleneck on low-end
machines. Requirements:
- Looks good, is easy for other Hyprland users to install and use, and gets plugins later.
- Blur from day one.
- Everything configurable through a full settings GUI, with presets.
- Bars on any of the 4 edges, with multiple bars allowed.
- A dock with extensive options.
- DMS-style default keybinds that the user can rebind in the settings menu.

DMS is MIT-licensed, so studying it and porting ideas and defaults is fine. Credit DMS in the README.
Note: the AvengeMedia/DankMaterialShell URL currently serves `duxlabs-dev/dux-shell` ("Dux Modular
Shell"). Confirm which repo is canonical before borrowing anything.

## Stack
- **UI:** GTK4 via `gtk4-rs`, `relm4` and `gtk4-layer-shell`. Theming is CSS generated from config.
- **Blur:** the shell draws translucent surfaces and Hyprland blurs them through layer rules on our
  namespaces. The shell writes those rules itself (see "Hyprland integration"). Effects inside the
  shell use GTK CSS (`filter: blur()`, shadows, transitions).
- **Async services:** `tokio`. Hyprland IPC via the `hyprland` crate or the raw socket2 event stream.
  D-Bus via `zbus` for MPRIS, UPower, NetworkManager, notifications and the tray. Audio via pipewire-pulse.
- **Theming:** Material You colors from the wallpaper via `matugen`, as an optional external
  binary, the same way DMS does it. Built-in static palettes are the fallback.

## Key architecture decisions
1. **One typed config schema is the source of truth.** Serde structs in a `config` crate, stored
   as `~/.config/<name>/config.toml` and versioned so migrations are possible. Every option lives
   in the schema with a default, a description, a range and a category. The settings UI, validation,
   presets and docs are all driven from it. That is how "change literally anything" stays maintainable.
2. **Live apply.** The shell watches the config file (`notify` crate) and diffs the old config against the new one.
   Only affected components rebuild: a bar moving edges recreates that one layer surface, while a color change only reloads CSS.
   Nothing needs a restart.
3. **The settings app is a separate process** (`<name>-settings`) that is launched on demand.
   It is a normal GTK4/libadwaita window that edits the config, and the shell picks up the changes.
   The always-running shell never holds the large settings UI in memory. This is the main RAM win over DMS,
   whose settings stay loaded in the shell.
4. **IPC and CLI like DMS:** `<name> ipc call <target> <fn> [args]` over a Unix socket.
   Keybinds call it, and so do scripts and plugins. `<name> ipc list` lists targets.

## Bars
- `bars: Vec<BarConfig>`. Any number of bars, each with:
  - **Placement:** edge (top/bottom/left/right) and a monitor filter (all, a named output, or a list).
  - **Style:** full width, floating with margins, or island segments.
  - **Look:** size/thickness, radius, opacity, border, spacing and font scale.
  - **Hiding:** auto-hide, plus a choice of whether to reserve space (exclusive zone).
- Widgets go in `start` / `center` / `end` lists, with per-widget options.
  Vertical bars rotate their layout.
- The widget set to port from DMS: workspaces, focused window, clock, media, tray, audio, network,
  bluetooth, battery, notifications, CPU/RAM, power, launcher button and control-center button.
- In settings, a drag-and-drop widget arranger per bar section.

## Dock
- `docks: Vec<DockConfig>`, each with:
  - **Placement:** edge, monitor filter and optional centering on the entire output.
  - **Hiding:** always show, auto-hide, intellihide (hides when a window overlaps), or reveal on a hotkey.
  - **Icons:** size, spacing, padding, background opacity/radius, hover magnification on/off with scale, and animation speed.
  - **Apps:** pinned apps (drag to reorder), whether to show running unpinned apps, group windows per app,
    indicator style (dot/line/count), and per-workspace or per-monitor filtering.
  - **Extras:** optional launcher/trash/separator items, middle-click and scroll actions, and right-click menus with window lists.
- Running apps come from Hyprland `clients`. Icons come from `.desktop` files via the `freedesktop-desktop-entry` and icon lookup crates.

## Settings app
- The layout mirrors DMS categories: **Appearance/Theme**, **Wallpaper & Colors** (matugen),
  **Bars**, **Dock**, **Widgets**, **Launcher**, **Notifications**, **Lock screen**, **Keybinds**,
  **Displays**, **Input**, **Power**, **Hyprland** (gaps, blur, rounding, animations, written as config fragments),
  **Applications** (default apps, autostart, per-app launch options, window rules), **Plugins**,
  **Presets**, and **About**. See [Settings to copy from DMS](#settings-to-copy-from-dms-surveyed-2026-12-07).
- A search box across every option, which the schema metadata makes cheap to build.
- **Presets** are partial config overlays, stored as TOML files:
  - Built-in presets such as "Minimal", "DMS-like", "macOS-like dock + top bar", "Vertical left bar" and "Low-end".
  - Users can save the current setup as a preset and import/export presets.
  - Applying a preset first backs up the current config.

## Keybinds
- Defaults ported from DMS, all `SUPER`-based:
  - Space: launcher
  - V: clipboard
  - M: process list
  - , (comma): settings
  - N: notifications
  - Y: wallpaper dash
  - Tab: overview
  - Alt+L: lock
  - Media keys: volume ±3 and mute, brightness ±5
  - Alt+Space: compact search
- Binds are stored in config as `combo → ipc action` and can be rebound in the Keybinds tab:
  capture a key, detect conflicts, and reset to default.
- The shell generates a Hyprland binds file (`~/.config/hypr/<name>/binds.*`, regenerated every time)
  and leaves a `binds-user.*` file untouched for the user's own binds. Then it reloads Hyprland.
- **Hyprland version caveat:** Recent Hyprland (0.55+) has moved to a Lua config (`hyprland.lua`).
  Since 0.57, Lua is the only config it reads. The binds and layer-rule generator writes Lua and keeps a
  `hyprland.conf` fallback for older versions. Check the exact syntax against current Hyprland docs when implementing.

## Hyprland integration
- A setup command (`<name> setup`) adds one include line to the user's Hyprland config and generates:
  - binds,
  - layer rules (blur and ignore-alpha for each of our namespaces),
  - exec-once for the shell.

  This makes installing easy for others.

## Per-monitor workspaces (not in DMS)
- **Goal:** each monitor has its own workspaces 1..N, like niri. If Discord sits on monitor 2,
  pressing Super+2 on the main monitor goes to the main monitor's workspace 2. Focus never jumps to
  the other monitor, which matters with a fullscreen game open.
- **Approach:** implement it in the shell through IPC, not with a compiled Hyprland plugin.
  Plugins like split-monitor-workspaces break on every Hyprland update.
  - Each monitor gets a block of global workspace IDs: monitor index × 10 + N, so the main monitor
    has 1–9 and the second has 11–19. The block size is configurable.
  - Generated workspace rules pin each ID to its monitor (`monitor:<name>, persistent` is optional).
    The rules are keyed by output name, so a hotplugged monitor keeps its block.
  - Workspace binds call `<name> ipc call workspace focus N` / `moveto N` / `movesilent N`.
    The shell resolves which monitor has focus and dispatches `workspace <offset+N>` there.
  - Bars show local numbers 1..N for their own monitor only.
  - Moving a window to another monitor keeps its local number, or uses that monitor's active workspace (configurable).
- **Settings:** a toggle (on by default), workspaces per monitor, persistent or dynamic workspaces,
  and an option for whether focus follows the mouse or the keyboard when choosing the "current monitor".
- **Edge cases:** IDs are remapped when monitors are added or removed. A fallback handles
  windows on workspaces outside any block. Special (scratchpad) workspaces are left alone.

## Alt-Tab window switcher (better than DMS)
- **The DMS problem:** switching only focuses the topmost window on a workspace. A window hidden
  under another one, whether floating, stacked, grouped or behind fullscreen, can't be reached.
- **Design:**
  - The shell tracks a most-recently-used (MRU) list of windows from Hyprland
    `activewindow`/`openwindow`/`closewindow` events.
  - Alt+Tab opens a switcher layer surface that takes the keyboard exclusively.
    Tab and Shift+Tab cycle, Alt+` cycles windows of the same app, and releasing Alt confirms.
  - On confirm:
    - If needed, switch to the window's workspace (using the per-monitor mapping).
    - `focuswindow address:<addr>`, then `alterzorder top` / `bringactivetotop` so the window
      really comes to the front.
    - For a window inside a group, `changegroupactive` to its tab.
    - If a different window on that workspace is fullscreen, leave fullscreen first (configurable).
  - Quick tap: Alt+Tab and an immediate release flips to the previous window without drawing any UI.
- **Options:**
  - Scope: current workspace, current monitor, or all.
  - Group by app or list every window.
  - Look: list vs grid, icon size.
  - Optional live thumbnails through Hyprland's toplevel-export protocol. Off by default and
    disabled in the Low-end preset, because thumbnails cost GPU and RAM.
- **Verify:** stack 3 windows on one workspace: 1 tiled under 2 floating, plus 1 in a group. Every
  window must be reachable and must end up on top. Test with a fullscreen game on the other monitor.

## Window zones, like PowerToys FancyZones (not in DMS)
First version implemented on 2026-12-07. **Settings → Zones** has
six layouts, monitor overrides, a gap control and optional shortcuts. **Keybinds**
links to that page. The picker accepts a click or number, Esc to cancel and Backspace
to tile. Direct placement, cycling and unsnapping also work via `cls ipc zones`.

The picker captures the target address and stable ID before showing a temporary GTK
keyboard overlay. Closing it releases the keyboard without a persistent Hyprland submap.
A dynamic `cls-zone-N` window tag tracks the last choice across shell restarts. The
compositor handles floating, moving, resizing and returning to tiling. Grouped windows
are refused. No polling or global shortcuts are added by enabling zones.

Spanning and the Settings preview were added on 2026-12-07.
- **Spanning:** drag across zones, or hold Shift while clicking or pressing numbers
  (release Shift or press Enter). `cls ipc zones N-M` does the same.
  - The window gets the bounding box of the chosen zones, so the gaps between them are filled.
  - The tag records the first and last covered zone (`cls-zone-1-2`).
  - Cycling continues from the end of a span.
- **Settings preview:** the default layout is drawn on the focused monitor's real usable area,
  with bars, docks and the gap to scale. Each monitor row has a small preview.
- **Focus:** placement focuses without warping the cursor, as the dock does.
  - Right after the picker closes, Hyprland queues a refocus of the window under the pointer.
    That refocus could otherwise run after the placement and hand focus to the window underneath.
  - A 1 ms `hl.timer` inside the same Lua request runs after it and gives focus back.
  - This was verified for keys, clicks, drags and Shift spans with the pointer over another window.

- **Custom layouts** (done 2026-12-07): every layout, built-in or custom, is a grid of
  weighted columns and rows plus a zone number per cell (0 = empty). Zones must be
  rectangles and are numbered in reading order.
  - The editor in Settings splits a zone where you click (Shift for the other direction),
    drags dividers with a 4 % minimum track, and merges a selection into the smallest
    rectangle that cuts no other zone. It has undo, "Even out" and "Start over".
  - Layouts are saved under `[[zones.layouts]]`. Renaming keeps references; deleting
    switches them to Columns. An invalid or missing custom layout falls back to Columns,
    and `cls config check` reports it.

- **Drag-to-snap** (done 2026-12-07): opt-in (`[zones] drag_snap = true`), modifier-assisted
  window dragging (`SUPER + Shift + Drag`, configurable modifier & bind) shows a
  click-through `DragOverlay` (`drag-move` / `drag-drop` / `drag-cancel`) and places the
  window on release; dragging without the modifier optionally clears `cls-zone-*`.

**Next slice:** automatic reflow, placement memory and per-workspace layouts.

### Constraints for future zone work

- Keep `[zones] enabled = false` as the default. Only generate explicitly recorded
  shortcuts. With zones disabled, generate no zone Lua and build no picker.
- Keep Hyprland tiling active. Only move explicitly selected windows. Investigate an
  optional tiled placement mode if the layout API can support it.
- Keep geometry in logical coordinates relative to each monitor's usable rectangle.
  Test negative origins, rotation, fractional scaling and reserved space on every edge.
- Add optional per-workspace layout overrides.
- Investigate modifier-assisted drag-to-snap and returning to tiling on drag-out.
  Avoid idle polling. Check what Hyprland exposes during a mouse move bind.
- Make reflow and remembering each app's last zone independently opt-in.
- Keep verifying changes in a separate nested Hyprland, including fullscreen,
  grouping, special workspaces and returning to tiling.

## Settings to copy from DMS (surveyed 2026-12-07)
DMS is MIT-licensed since 2025-12-11 (`LICENSE_CHANGE_12_11_2025.md`), so we can copy
option sets and behaviour. The sections below come from the DMS settings tabs (`Common/SettingsTabs.qml`
and `Modules/Settings/*Tab.qml`). Each says what CLS should do differently.

Some of these write Hyprland config: displays, input, window rules and layout. Each of
those is **opt-in per section** ("Manage displays with CLS", and so on), because the
user's own `hyprland.lua` may already set the same things. A section that is off writes nothing.
A section that is on writes its own block into the generated `cls.lua`. CLS never touches the user's files.
When turning a section on, look for existing `hl.monitor` / `hl.window_rule` / `input`
settings that would fight it, and show them read-only with a warning.

### Displays (DMS: Displays → Configuration, Gamma, Widgets)
**Done 2026-12-07:** the page itself (arrangement canvas with snapping and push-out on
overlap, identify via `cls ipc displays identify`, mode/refresh, whole-pixel scales,
rotation, position, mirror, disable, VRR, 10-bit, gamut/HDR with SDR brightness and
saturation), opt-in `[displays] managed`, apply live with a 15 s keep/revert banner, kept
settings for unplugged outputs, display profiles that auto-switch on hotplug, and native
`wlr-gamma-control` night light. Still open from the list below: custom modes, ICC, and
SDR transfer function.

Hyprland 0.57 detail found while testing: a runtime `hl.monitor` call keeps every field it
leaves out (an omitted `transform` stays rotated, `disabled` stays off). CLS therefore writes
every field, including `disabled = false` and `mirror = ""`. Unset VRR is omitted from cls.lua
so `misc.vrr` decides, and set to `hl.get_config("misc.vrr")` when applied live. Hyprland
reports `mirrorOf` as a monitor id, not a name.
- **Arrangement canvas:** drag monitors around. They snap to neighbouring edges
  without overlapping (a toggle, as in DMS). The canvas shows connected and disconnected outputs, and
  disconnected ones can be hidden. Labels use the connector (`DP-1`) or the model name (a "Name format" option).
- **Identify:** the shell shows a big label on every output for a few seconds
  (`cls ipc displays identify`). The settings app has no layer-shell surface of its own, so the shell draws it.
- **Per output:**
  - enabled/disabled (never the last one)
  - mirror of another output
  - resolution & refresh from the reported modes, plus a custom mode
  - scale
  - transform (normal, 90°, 180°, 270°, flipped, flipped 90/180/270)
  - VRR (off / on / fullscreen only)
  - bit depth (8 or 10)
  - colour management (auto, sRGB, wide/BT2020, HDR, HDR from EDID), with SDR brightness,
    SDR saturation, SDR transfer function and an ICC profile file
  - an "experimental" warning on HDR and a note when the output doesn't report HDR/VRR support
  - Hyprland 0.57 `HL.MonitorSpec` has a field for every one of these (`mode`,
    `position`, `scale`, `transform`, `vrr`, `bitdepth`, `cm`, `sdrbrightness`,
    `sdrsaturation`, `sdr_eotf`, `icc`, `mirror`, `disabled`), so the shell can generate
    `hl.monitor{…}` lines.
- **Apply safely:**
  - Apply live with `hl.monitor` over the Lua `eval` request.
  - Then show a "Keep these settings?" banner at the top of the settings window with a 15 s
    countdown that reverts on its own, so a black screen fixes itself. Closing the window
    reverts too. DMS doesn't do this; GNOME and KDE do.
  - Only write to `cls.lua` after the user confirms.
- **Profiles:**
  - Name and save sets of output settings. A profile is matched by its set of connected
    outputs and applied automatically on hotplug, through the shell's existing monitor events.
  - An output's settings are kept when it reconnects.
  - DMS stores this in `monitors.json`. CLS uses `[[displays.profiles]]` in `config.toml`.
- **Night light / gamma** (DMS "Gamma control"):
  - Settings: night and day colour temperature; manual, scheduled (start/end times) or
    location mode (sunrise/sunset computed locally, no network); transition length;
    current status.
  - Exceptions: pause while a fullscreen window has focus, or while a listed app has focus.
  - Implementation options:
    - Drive `hyprsunset` over its IPC.
    - Or speak `wlr-gamma-control` from the shell itself, which saves a process.
    - Pick the one with the lower total RSS.
  - Share the schedule and location with the light/dark theme schedule.
- **Per-display surfaces:** which outputs get notification popups, the OSD and toasts,
  with a "focused display only" option. Add it as those features land.

### Applications (DMS: Applications → Default apps, Autostart, Window rules, Running apps; launcher "Edit app")
- **Default apps:**
  - Choices: web browser, mail, maps, file manager, terminal, calendar, archive manager,
    text editor, PDF reader, word processor, spreadsheet, presentation, image viewer,
    video player and music player.
  - Each one is a dropdown of the apps that handle its MIME types, plus "Unset".
  - Writes `~/.config/mimeapps.list` through GIO (`AppInfo::set_as_default_for_type`).
    Terminal also writes `xdg-terminals.list` and CLS's own terminal setting.
  - The dock's "Add browser, files, terminal" button reads the same defaults.
- **Autostart:**
  - Lists `~/.config/autostart` plus `/etc/xdg/autostart`.
  - Add a desktop app or a command, enable or disable it (`Hidden=true`, with a user
    override for system entries) and remove it.
  - An optional command wrapper with a `%command%` placeholder, e.g. `uwsm app -- %command%`.
  - Hyprland doesn't run XDG autostart by itself.
    - Check `systemctl --user is-active xdg-desktop-autostart.target` and warn when nothing will run the
      entries, as DMS does.
    - Offer an opt-in "CLS runs autostart entries" fallback at shell start.
- **Per-app launch options** (DMS "Edit app"):
  - Per desktop entry: override name, icon and description; extra arguments; environment
    variables; launch prefix (overrides the global one); launch on the discrete GPU
    (via switcheroo-control's `GetGPUs` environment where available); hide from the launcher.
  - Stored as `[apps."<desktop-id>"]` in `config.toml`.
  - Used by everything that launches apps: launcher, dock and autostart.
  - Reachable from Settings → Applications and from a new right-click menu in the launcher.
- **Window rules:**
  - A GUI for Hyprland window rules, written as `hl.window_rule{name=…, match={…}, …}` into `cls.lua`.
  - "Create rule for:" picks an open window from `clients` and pre-fills its class and title.
  - Match: class, title, initial class/title (exact or regex), tag, floating, fullscreen
    state, pinned, workspace, and more.
  - Actions: float/tile, fullscreen/maximize, pin, size, position (with anchor), min/max size,
    workspace, monitor, opacity, no blur/shadow/border/rounding/anim/dim,
    no initial focus, stay focused, idle inhibit, VRR fullscreen only, border colour.
  - Check the exact field list against `HL.WindowRuleSpec` in `/usr/share/hypr/stubs/hl.meta.lua` when building it.
  - Show the user's own rules read-only.
- **Icon substitutions** (DMS "Running apps"):
  - A pattern → icon-name table for apps whose window class doesn't match their desktop entry.
  - Used by the dock, Alt-Tab and the window-title widget.
- **App theming** (DMS "Theme → Apps"): apply GTK/Qt colours, follow the portal's light/dark
  setting, terminal colours from the wallpaper, and run matugen templates. Build this with
  the matugen milestone.

### Other DMS settings worth copying
- **Input → Keyboard:**
  - Layouts, a layout-switch shortcut (Alt+Shift, both Shifts, Caps Lock or none), and XKB
    options, variant and model.
  - Remember the layout globally or per window; Num Lock at startup; repeat delay and rate.
  - Written as `input` config in `cls.lua`, opt-in.
- **Input → Mouse & touchpad:** focus follows mouse, pointer speed, acceleration profile,
  natural scrolling, scroll speed, left-handed, scroll method, middle-click emulation, tap
  to click, tap and drag, drag lock, click method (areas/clickfinger), disable while typing.
- **Hyprland layout** (DMS "Compositor layout"; extends our Hyprland page):
  - inner and outer gaps, rounding, border size
  - the dwindle / master / scrolling layout with their options (preserve split, smart split, master
    position, new-window placement, master size)
  - resize on border, inactive opacity, blur on/off
- **Power & sleep:**
  - Separate AC and battery timers for lock, displays off and suspend.
  - Lock before suspend; suspend, hibernate or suspend-then-hibernate; fade to lock with a grace period.
  - Implement with `ext-idle-notify-v1` inside the shell rather than another hypridle process, if it stays small.
- **Power menu:** which actions show (lock, log out, suspend, hibernate, reboot,
  reboot to firmware, power off, restart CLS), a default action, hold-to-confirm and custom commands.
- **Battery:**
  - Low and critical alerts with thresholds.
  - Power profile on AC and on battery through power-profiles-daemon.
  - An optional lower refresh rate on battery, which ties into Displays.
  - Charge limit only where sysfs allows it without root.
- **OSD:**
  - Which OSDs show: volume, mic, brightness, caps lock, num lock, keyboard layout,
    power profile, audio output switch.
  - Position, always show the percentage, and duration.
- **Notification rules:** per-app rules matching app, desktop entry, summary or body
  (contains/exact/regex). Each rule can mute popups, ignore completely, show popups only or skip history.
  It can also set the priority and allow the app through Do Not Disturb.
  Users can right-click a notification to mute its app. Build this with notifications.
- **Theme schedule:** automatic light/dark by time or sunrise/sunset, sharing settings with
  night light.
- **Wallpaper cycling:** per display, a folder (with subfolders), random order, and an interval or
  a daily time. Prev/next buttons already exist.
- **Clipboard:** maximum entries and entry size, auto-clear after N days, pinned entries,
  clear at startup, click or Enter to paste. Build this with the clipboard history.
- **Locale:** language and time/date formats for the clock and other widgets.
- **Lower priority / maybe:** event sounds, screen time ("digital wellbeing"), user
  accounts, printers. Skip these unless someone asks. (Software updates are done: the
  `updates` bar widget.)

## Greeter (absolutely last)
Do this after everything else, plugins included. Fork SDDM to make a CLS greeter. SDDM
already handles sessions, PAM, Wayland/X11 and multiple seats well, so there's no reason
to write a display manager from scratch. Goals:
- Use the CLS look: palette, font, radius and wallpaper, read from `config.toml`.
- Keep the fork's changes small so upstream fixes can be merged easily.

DMS also has a greeter (Users → Greeter, Greeter auth), but it's built differently.
Until then, CLS works with any display manager.

## Plugins (later phase)
- Lua via `mlua` for scripted widgets and actions, plus out-of-process plugins over the IPC socket.
- No Rust shared-library plugins (no stable ABI) and no WebAssembly plugins via wasmtime (too heavy).

## Workspace layout
`crates/`
- `config`: schema, defaults, migrations and presets.
- `services`: Hyprland, D-Bus and audio.
- `ipc`: protocol plus CLI.
- `shell`: bars, dock, popups and launcher.
- `settings`: the separate settings app.
- `hypr-gen`: generator for binds and rules.

## Milestones
Status as of 2026-12-07. ✓ done, ◐ partly done, ✗ not started.
See [DMS-PARITY.md](DMS-PARITY.md) for the per-setting view.

1. ✓ A single top bar (workspaces, clock, window title) with blur through generated layer rules.
2. ✓ A config schema with live reload. Multiple bars on any edge and any monitor.
3. ✓ The IPC/CLI and the keybinds generator with DMS defaults, per-monitor workspaces, and
   the Alt-Tab switcher. Thumbnails are still ✗.
4. ✓ A settings app covering Appearance (with Matugen), Bars, Dock, Displays, Workspaces,
   Widgets, Notifications, OSD, Launcher, Clipboard, Applications, Window rules, Alt-Tab,
   Zones, Wallpaper, Input, Power, Keybinds, Hyprland, Performance and About: done.
5. ✓ The dock with its full option set, and presets (palettes and layouts). Still ✗ from
   the dock plan: a trash item and window previews.
6. ◐ Launcher (apps, icons, search), wallpaper manager (with 4 bundled starter wallpapers
   and cycling), notifications (with per-app rules), clipboard history, control center,
   OSD, clickable widget flyouts, display profiles, native `wlr-gamma-control` night light,
   zone drag-to-snap, `System / Auto / Dark / Light` theme mode, and the service widgets
   (tray, volume, network, battery, media), the notepad, the dash (wallpaper browser and
   media player) and the updates widget: done. Lock screen and launcher file search: ✗.
7. ✗ Plugins.
8. ✗ Greeter (an SDDM fork). Deliberately last, after plugins.

Next up, in order (re-prioritised on 2026-12-07 — the shell feels bare without
notifications and widgets, so they come right after Displays):
1. ✓ The custom zone layout editor. See
   [Window zones](#window-zones-like-powertoys-fancyzones-not-in-dms).
2. ✓ The Displays page (profiles and night light completed in #8).
3. ✓ Notifications (per-app rules completed in #8).
4. ✓ The remaining bar widgets: tray, audio, network, battery, media (plus volume and
   media keys).
5. ✓ The Applications page (default apps, autostart, per-app launch options, icon rules),
   Window rules page, and clipboard history (`SUPER + V`). Follow-ups split out: launcher
   right-click "Edit app", `cls-settings --page`, `ext-data-control`, paste-on-select,
   restoring all original MIME types, and checking other `ThemedIcon::from_names` callers
   (GTK tries every name in the current theme before inherited themes).
6. **A polkit authentication agent, deferred:** without DMS nothing answers "authentication
   required" prompts (pkexec, GParted, mounting disks, NetworkManager system connections),
   so CLS can't replace DMS without it. Decided 2026-12-07: build it once CLS runs on a clean
   system where it can be tested end to end. See [Polkit agent](#polkit-agent-deferred).
7. ✓ The control center, clickable bar widget flyouts (including live CPU/RAM top processes),
   Matugen wallpaper colours, Input, Power, and OSD.
8. ✓ Display profiles (switch on hotplug), Night light (`wlr-gamma-control`), drag-to-snap
   zones, per-app notification rules, bundled starter wallpapers, `System / Auto / Dark / Light`
   theme mode, and Appearance/Hyprland DMS customizations.
9. ◐ First-run and update setup wizard: design spec in [SETUP-WIZARD.md](SETUP-WIZARD.md) (implementation next).
10. ✓ DMS animation styles/speeds & density, uniform bar flyouts (including Bluetooth), relative animated launcher with calculator/commands, and standalone process list (`SUPER + M`) & power menu (`SUPER + X`); remaining items (lock screen, file search, polkit agent, setup wizard) in [DMS-PARITY.md](DMS-PARITY.md).
11. ✓ Notepad (`SUPER + SHIFT + N`, DMS import), the dash (`SUPER + Y`: wallpapers and
    media) and the `updates` bar widget. The DMS features still missing are listed as
    to-dos at the bottom of [DMS-PARITY.md](DMS-PARITY.md).
12. ✓ Settings overhaul (2026-12-07): no Apply buttons (the shell rewrites `cls.lua` and
    reloads Hyprland itself), reset buttons on changed options, the window themed and
    blurred like the shell, a DMS-style grouped sidebar with icons, and a keep/revert
    banner for displays. Then (2026-12-08) search across every option: the index is the
    live window (every titled row and group), so new options need no index entry.
13. ✓ Wi-Fi networks in the network flyout (2026-12-08): scan, join with a password, disconnect,
    forget. Notes below.
14. Plugins.
15. Greeter (SDDM fork, last).

The greeter stays at the very end.

## Polkit agent (deferred)
A desktop session needs exactly one polkit authentication agent; DMS has one built in, so
switching to CLS today leaves pkexec and friends with nobody to ask for the password.
- **What it is:** a D-Bus object implementing `org.freedesktop.PolicyKit1.AuthenticationAgent`
  (`BeginAuthentication`, `CancelAuthentication`), registered with polkitd through
  `org.freedesktop.PolicyKit1.Authority.RegisterAuthenticationAgent` for the current
  logind session.
- **Checking the password:** never in CLS itself. Use libpolkit-agent-1's
  `PolkitAgentSession` (FFI), which runs the setuid `polkit-agent-helper-1` or, on polkit
  121+, the socket-activated helper. It drives the PAM conversation (password, OTP,
  fingerprint messages) and reports success or failure.
- **UI:** a dialog on the overlay layer with exclusive keyboard on the focused monitor:
  the action's message and icon, which user (a picker when several admin identities are
  allowed), a password field, PAM info/error text, Cancel, and a shake on a wrong
  password. It must work over fullscreen windows and lock out nothing else.
- **Coexisting with DMS:** registration fails while another agent is registered. Retry
  when the other agent's bus name goes away, like notifications and the tray do; show
  "DMS handles authentication" in settings meanwhile.
- **Where it runs:** in the shell (it is tiny and must always be there), or a small
  separate process if the PAM helper's blocking or memory turns out to matter. Decide when
  building it.
- **Testing:** polkitd is a system service. Test against a private bus with a fake
  Authority that calls `BeginAuthentication`, and check the real helper only with the
  user's go-ahead.

## Setup phase
Design specification in [SETUP-WIZARD.md](SETUP-WIZARD.md). "Default selections" on first
install and after updates, instead of today's silent defaults:
- **First run** (`cls-settings --setup`, started by `cls run` when there is no config):
  pick a layout preset and palette, wallpaper folder, terminal/browser/file manager
  defaults, whether to take over DMS's keys, and add the loader line to `hyprland.lua`
  only after showing the exact lines and asking.
- **Coming from DMS:** offer to import what maps cleanly (bar widget order, pinned dock
  apps, wallpaper, keybind overrides).
- **After an update:** run config migrations (`CONFIG_VERSION`), then show what's new and
  offer new defaults the user doesn't have yet (new widgets for the bar, new keybinds such
  as the media keys) as opt-in checkboxes. Never overwrite a choice the user made.

## Verification (per milestone)
- `cargo run --release`:
  - Bars and docks appear on the configured edges and monitors.
  - Editing the config in the settings app applies live, with no restart.
  - Generated binds trigger the right IPC actions after a Hyprland reload.
  - Blur is visible behind the shell.
- Resource budget, checked with `ps -o rss=` and idle CPU in `top`:
  - The shell with 2 bars and a dock stays under about 60 MB RSS and about 0% idle CPU.
  - The settings process uses 0 MB when closed.
  - Compare side by side against DMS on the same machine.
- Test on a low-end machine, including with `GSK_RENDERER=ngl`.

## Notes from milestone 1 (2026-12-06)
- Plain `gtk4-rs` (no relm4) for the shell: the bar is small and this keeps dependencies and
  RAM down. relm4 can still be used for the settings app.
- No tokio yet: one blocking thread reads Hyprland events and hands them to the GLib main loop.
- Hyprland 0.57 IPC is Lua: `dispatch <expr>` = `hl.dispatch(<expr>)`, `eval <code>` runs Lua.
  Per-monitor workspace binds are Lua functions in the generated file, so no process spawns.
- Workspace rules must be (re)registered on `monitor.added`: at config load Hyprland has no
  monitors yet. New monitors are moved onto their own block's workspace 1.
- Default renderer is Cairo: ~12 MB private memory for two bars vs ~46 MB with Vulkan.

## Notes from milestones 3–6 (2026-12-06)
- **No `cls setup` that edits `hyprland.lua`.** Users paste a loader printed by
  `cls gen --loader`. It wraps `dofile` in `pcall`, follows `$XDG_CONFIG_HOME`, and shows
  a notification instead of breaking Hyprland when `cls.lua` is missing.
- **Shell IPC is GApplication actions over D-Bus** (`dev.cls.Shell`), not a custom Unix
  socket. `cls ipc …` activates an action on the running shell. It's free with GTK and
  needs no extra thread.
- **Taking over keybinds:** `cls.bind()` runs `hl.unbind(keys)` before `hl.bind` when
  `hyprland.replace_binds` is on. This only works when the loader comes after the other
  binds, so DMS's must be `require`d first.
- **Monitor order is connection order** (monitor id), not name order. A monitor plugged in
  later always gets the next block, so existing workspaces never get renumbered.
- **Settings app:** libadwaita, a separate binary (`cls-settings`), about 78 MB while open
  and 0 once closed. It writes `config.toml` (debounced) and the shell live-reloads.
- **Launcher memory:** opening it in-process costs about 30 MB that glibc and GTK never
  give back (icon textures, glycin image loaders). `malloc_trim` and an arena limit barely
  help. The fix is `launcher.unload_on_close`, which runs the launcher as its own process
  (`cls launcher`, `dev.cls.Launcher`) that exits on close. It's about 0.1 s slower to open.
- **Wallpaper:** the built-in backend uses one background layer surface per monitor with
  a `gtk::Picture`. Its memory cost is the decoded image (about 30 MB for 4K + 1080p).
  A possible follow-up: draw once with raw `wl_shm` and free the decoded pixels.
- **Testing:** everything is verified in a nested Hyprland with a headless output.
  Screenshots come from `wf-recorder -D`. Key presses come from a small
  virtual-keyboard/pointer client. Disable the nested `wl_keyboard`, or keys held on the
  real keyboard leak in (a stuck SUPER turned a space press into "open launcher").

## Notes on the Alt-Tab switcher (2026-12-06)
- **Hyprland owns the keys and the shell never takes keyboard focus.** `cls.lua` binds
  `ALT + Tab` and friends to Lua functions that send `hl.dsp.event("cls:switcher next")`.
  The shell reads it from the event socket as `custom>>...`, so no process is spawned.
  The first press also enters the `cls-switcher` submap, which holds Tab, Shift+Tab, the
  arrows, Return and Escape.
- **Detecting release.** A `release = true` bind on `Alt_L` doesn't fire once another key
  was pressed during the hold, which is exactly the Alt-Tab case. So a 20 ms `hl.timer`
  checks `hl.is_key_down("Alt_L"/"Alt_R")` while the submap is active, sends `confirm`,
  and resets the submap.
- **Order:** Hyprland's `focusHistoryID` (0 = focused). No MRU tracking is needed in the
  shell.
- **Picking** is one `eval`:
  - `fullscreen{action="unset"}` on a covering fullscreen window, but only if the target
    is tiled. Floating windows already show above fullscreen ones.
  - `focus{window}`, which also switches workspace, monitor and group tab.
  - `alter_zorder{mode="top"}` when the target is floating.
- **Gotcha:** when the overlay unmaps, Hyprland refocuses the window under the pointer.
  So the shell hides the overlay, calls `display.sync()`, and only then focuses.
  Otherwise tiled targets lost focus to a floating window under the cursor.
- **Limitation:** a tiled window can't be drawn above floating windows. Hyprland renders
  floats in a later pass, and `alter_zorder` doesn't apply to tiled windows. The tiled
  window gets focus anyway.
- **Memory:** about +3 MB the first time it's shown (icons), then flat.

## Notes on the dock (2026-12-06)
- **Centering (2026-12-07).** Each dock defaults to the available area. With
  `center_on_screen`, layer zone −1 centers it across the whole monitor. CLS restores
  the inset on its own edge and uses the same bounds for intellihide. Only a centered
  dock that also reserves space needs a second, input-transparent 1 px layer to hold
  that reservation.
- **Model and view are split.** `dock::items()` turns `clients` plus the config into icons
  (pinned in config order, then running apps in the order they were started, so icons
  don't jump around when focus changes) and is unit-tested without GTK. Window classes map
  to desktop files through `apps.rs`, which the switcher shares.
- **Updates in place.** Icons are only recreated when the set of apps changes. Focus and
  window-count changes just update the indicator and CSS classes, so a hovered (magnified)
  icon stays hovered.
- **Clicks keep the pointer on the dock.** Hyprland warps the cursor to a window focused
  by a dispatcher, which made every second click or scroll land on the window. The dock
  wraps the switcher's focus chunk with `cursor.no_warps = true` and restores the old
  value afterwards (`activate_lua_keep_cursor`).
- **Hiding never resizes the surface.** The first version slid a `GtkRevealer`, which
  resized the layer surface on every animation frame. That stalled half-way, and a dock
  hidden from the start never mapped. Now the surface keeps its size, a `hidden` class
  slides the content out with a CSS transform, and the input region shrinks to a 2 px
  strip at the screen edge.
- **GTK gotcha:** GTK sends no new buffer when a frame has nothing to draw. A fully
  hidden dock therefore kept showing its last visible frame, or never appeared. The hidden
  window has a 1/255-alpha background so there is always something to draw. Hyprland's
  blur ignores it with the default `ignore_alpha`.
- **Input region:** the transparent room above the icons, kept for magnification, is left
  out, so it never eats clicks meant for windows. It is only set when it changes, because
  setting it triggers another `layout` signal.
- **Intellihide** compares the dock's rectangle with windows on the monitor's active and
  special workspaces; fullscreen always counts. Hyprland has no event for a floating
  window being moved or resized, so while an intellihide dock shares a workspace with a
  floating window, the shell re-reads `clients` every 500 ms. Otherwise it's purely
  event driven.
- **Pins live in config.toml.** Drag, pin and unpin from the dock rewrite the file, and the
  shell reloads it like any edit. The settings app now watches the file too, so an open
  settings window picks up those changes instead of overwriting them later.
- **Memory:** about +2 MB for a dock on each of two monitors, about +3 MB after menus and
  hovering. Idle CPU stays at 0.

## Notes on notifications (2026-12-07)
- **In the shell, on GIO's D-Bus.** No zbus or tokio: the daemon registers
  `/org/freedesktop/Notifications` on the GApplication's own session connection and runs on
  the GTK main loop. glib already unboxes the `v` values of the hints dictionary.
- **Never steals the name.** It asks for `org.freedesktop.Notifications` with
  `ALLOW_REPLACEMENT` but without `REPLACE`, so with DMS, mako or dunst running it waits in
  the queue and takes over when that daemon exits. The bell is greyed out meanwhile.
  Testing in the nested session uses a private `dbus-daemon`, because the nested shell
  would otherwise queue behind (and later replace) the real desktop's daemon.
- **Open until really gone.** A popup that times out moves to the history; the app is told
  the notification closed only when it is dismissed, an action runs, the app closes it, or
  the history drops it. That keeps action buttons working from the history, even after a
  shell restart (ids continue from the saved history).
- **Body markup** is rebuilt from scratch: only `b`, `i`, `u`, `a href`, `img` (as its alt
  text) and `br` survive, tags are balanced, and everything else is escaped. Pango itself
  rejects `<a>`; GtkLabel takes links out before Pango sees the markup. Only http(s) and
  mailto links open.
- **Images** from `image-data` are box-filtered down to 128 px RGBA when they arrive, and
  `image-path` files load at 96 px, so a screenshot notification doesn't keep a 4K bitmap.
  Raw pixels are not saved with the history.
- **Popup window:** one layer surface, not resizable so it shrinks as popups leave, with a
  `GtkRevealer` per popup. Resizing during the slide is fine here (unlike the dock), because
  the surface is mapped the whole time and is unmapped only once it is empty.
- **Hyprland focus gotcha:** opening the history panel while popups were on screen closed
  the panel again at once. The popups slid out and their surface unmapped after the panel
  mapped, Hyprland re-picked the keyboard focus, and the panel's focus-loss handler
  closed it. Popups are now removed without animation before the panel maps.
- **Memory:** about +1 MB with popups showing, +2–4 MB after the history panel has been
  open. Nothing polls: timers exist only while a popup is up or the panel is open.

## Notes on panel focus (2026-12-07)
- **Focus-follows-mouse stole the launcher's keyboard.** With `input:follow_mouse = 1`,
  Hyprland moves the keyboard to any window under the pointer unless the focused layer
  surface takes the keyboard *exclusively* (on-demand is not enough). But while an
  exclusive layer is up, Hyprland also refuses to focus a clicked window, so the panel
  never hears about a click outside it.
- **Fix:** the launcher and the notification history ask for the keyboard exclusively and
  put a see-through, full-screen click-catcher (`backdrop.rs`) under themselves on every
  monitor. A click anywhere on it closes the panel. The catchers exist only while a panel is
  open and are shared memory (no measurable USS). GTK draws nothing for a fully
  transparent window, so the catcher's background is `rgba(0, 0, 0, 0.004)`.
- **Search field "two layers":** GtkSearchEntry has an inner `text` node, which picked up
  the theme's entry styling on focus. The inner node is now reset; only the outer `entry`
  is styled.
- **Enter after fast typing** launched the previous match, because the search-changed
  signal waits ~150 ms. Enter now re-filters first if the list is stale.

## Notes on the service widgets (2026-12-07)
- **Shared services, started on first use** (`crates/cls/src/services/`). Each is a
  thread-local singleton that pushes state to listeners; bars and widgets come and go
  (config reloads rebuild them), the service stays. A service no widget asked for never
  starts.
- **D-Bus through GIO**, like notifications: `GetAll` plus `PropertiesChanged`
  subscriptions on the shared bus connection, no `GDBusProxy` (its signal handlers must be
  `Send`). UPower's display device for the battery; NetworkManager's primary connection,
  then its active connection, then the Wi-Fi access point.
- **Audio through libpulse** with the GLib main loop integration
  (`libpulse-glib-binding`, which unifies with gtk-rs's `glib`), so callbacks run on the
  GTK thread and nothing polls. The context's state callback can fire inside `connect()`
  itself, so it only schedules work. Volume changes are applied locally right away, so
  fast scrolling builds on the new value instead of waiting for the server's echo. The
  context reconnects 3 s after the server goes away (PipeWire restarts).
- **MPRIS:** players are found with `ListNames` and `NameOwnerChanged` (arg0 namespace).
  playerctld is skipped, since it mirrors other players. The current player is the one
  that most recently *started* playing; right-click pins another until a player starts.
- **Tray:** CLS is always a StatusNotifierHost and is the watcher only when nobody else is
  (`ALLOW_REPLACEMENT`, never `REPLACE`, same as notifications). Item properties are
  re-read on any `New*` signal (debounced 50 ms), because SNI items don't send
  `PropertiesChanged`. Pixmaps are ARGB32 in network byte order, which is GDK's
  `A8r8g8b8`. dbusmenu becomes a `GMenu` plus an action group in a `GtkPopoverMenu`;
  separators start sections, checkmarks are boolean-state actions, radio items are
  string-state actions with target "on". A left click on an item without an `Activate`
  method (most libappindicator apps) opens its menu. Icons are sorted by id, since apps
  re-register in random order after a restart.
- **Primary clicks:** `GtkButton` claims button 1, so an extra `GestureClick` never sees
  it. Left clicks go through `clicked`, the gesture handles middle and right.
- **Testing:** the nested shell gets a private "system" bus with fake UPower and
  NetworkManager (Python + GIO), fake MPRIS players and SNI items on the private session
  bus, and a private PipeWire + WirePlumber with every device monitor disabled and one
  null sink. That way volume tests never touch real audio. Services the private bus starts
  (portals) must get the nested `WAYLAND_DISPLAY`, or they attach to the real compositor.
- **Cost:** about +1–2 MB USS for all five widgets; idle CPU stays at zero.
- **Not yet:** microphone mute, per-app volume. (Album art and seeking live in the
  dash's media page; the Bluetooth widget is done.)

## Notes on the notepad, dash and updates widget (2026-12-07)
- **Notepad storage** (`crates/cls/src/notepad/store.rs`): `~/.local/state/cls/notepad`
  (0700) holds `session.toml` (tab order, titles, cursor, the open file of each tab) and
  one `<id>.txt` per note (0600, written to a temp file and renamed). A tab with an
  opened file keeps its unsaved text there as a recovery copy, so closing the panel or
  the shell never loses typing; the file itself is only written on Ctrl+S unless
  `autosave_files` is on. Writes are debounced 800 ms. Files over 10 MB or not UTF-8 are
  refused.
- **DMS import:** DMS keeps `~/.local/state/dms/notepad-session.json` plus
  `notepad-files/`. Import copies those notes and reopens the files DMS had open; it skips
  empty notes and ones already imported, refuses note paths that are absolute or contain
  `..`, and never changes DMS's files.
- **Disk changes:** a `GFileMonitor` per opened file. A tab without unsaved edits reloads;
  one with edits shows a bar to reload or keep yours.
- **Layer-shell sizing:** a surface anchored top and bottom must stay resizable, or GTK
  keeps it at its natural height. `set_default_size(width, -1)` stops long labels from
  widening it.
- **Dash pages are built when first shown** and dropped with the dash. Wallpaper
  thumbnails are decoded off the main thread, one page at a time, at cover size (a
  generation counter drops results for pages that are gone). A `gtk::Picture` asks for
  its texture's pixel size, so thumbnails and album art sit in an overlay over a box of
  the wanted size; that keeps HiDPI textures sharp without growing the layout.
- **Applying a wallpaper** edits `config.toml` (`wallpaper.default`, or
  `wallpaper.monitors` for one monitor) and lets live reload do the rest; it refuses
  while the config has an error, so a broken file is never overwritten.
- **MPRIS position** isn't sent in `PropertiesChanged`, so the media page polls
  `Position` once a second, and only while it is shown. `SetPosition` needs the track id
  as an object path. Seeking with the keys counts locally, so quick presses add up.
- **Updates** run in a worker thread with `timeout 180` and `LC_ALL=C`: `checkupdates`
  (exit 2 means none), `dnf check-update` (100 means some), `apt list --upgradable`,
  `zypper list-updates`, `paru`/`yay -Qua`, `flatpak remote-ls --updates`. The timer only
  runs while some bar shows the widget. "Update all" runs the command in the configured
  terminal through `sh -c`, waits for Enter, and checks again when the terminal exits.
- **Testing:** the nested session puts fake `checkupdates`, `paru` and `flatpak` first in
  `PATH`, and a fake MPRIS player with art, length, `Position`, `SetPosition`, `Shuffle`
  and `LoopStatus`. No real package manager runs.
- **Cost:** over repeated open/close cycles the shell's RSS stays level after the first
  open of the notepad or the dash (pages, thumbnails and buffers are dropped on close,
  followed by `malloc_trim`). The process monitor didn't level off at first (about
  1.3 MB per open): its refresh closure held the widgets, and the search box's handler
  held the closure, so GTK never disposed them. The handlers hold it weakly now
  (2026-12-08), and RSS stays level after about ten opens.

## Notes on the Wi-Fi list (2026-12-08)
- **A service that runs only while it's held** (`services/wifi.rs`). Unlike the other
  services it isn't a singleton for the life of the shell: the flyout's card holds it
  (dropped on the card's `destroy`), and it stops (unsubscribes, stops its 15 s rescan
  timer) when the last holder lets go. Following every access point costs work on each
  scan, and nothing else needs the list.
- **D-Bus:** the first device with `DeviceType` 2; `Device.Wireless` (`AccessPoints`,
  `ActiveAccessPoint`, `LastScan`, `AccessPointAdded`/`Removed`); one
  `PropertiesChanged` subscription for every access point (arg0 = the AP interface),
  settled for 60 ms so a scan's results land together; `Settings.ListConnections` plus
  `GetSettings` for saved Wi-Fi client profiles (hotspot profiles, `mode = ap`, don't
  count), kept current through `NewConnection`, `ConnectionRemoved` and `Updated`.
- **Security** comes from the AP's `WpaFlags | RsnFlags`: PSK → `wpa-psk` (also for
  WPA2/WPA3 transition networks), SAE only → `sae`, 802.1X → enterprise (not joined
  here), no key management but `Privacy` → WEP, OWE → open. WPA passwords are checked for
  8–63 characters (or 64 hex digits) before NetworkManager is asked.
- **Joining:** a saved network is `ActivateConnection` with its profile; a new one is
  `AddAndActivateConnection` with `connection`, `802-11-wireless` and the security
  section (`psk-flags = 0`, so NetworkManager keeps the password, like `nmcli`). A new
  password for a saved network is written with `GetSettings` → set the secret → `Update`,
  keeping the profile's own key management. The result comes from the device's
  `StateChanged` (new, old, reason): 100 means it worked, 120 failed; only after the device
  started on this join (40–90), so an older attempt's result doesn't count. Reasons 7, 8
  and 11 on a secured network open the password field again.
- **A failed join isn't kept:** the profile it created is deleted, as
  `nmcli device wifi connect` does. The service holds a reference to itself while a join
  runs (60 s at most), so that happens even when the flyout was closed meanwhile.
- **The list:** sorted like DMS (connected, saved, then signal in steps of 25 %, then
  name). Rows are kept per network and updated in place, so a scan never wipes a password
  being typed; the order only changes while the pointer is off the list and no row is
  open. Row closures hold the view weakly: a widget referenced from its own handler never
  gets disposed.
- **Edition 2024:** a `RefCell` borrow in an `if let` condition lives through the body,
  so "take, then act" must be two statements when the body can come back to the same cell
  (the Forget confirmation crashed this way in testing).
- **Testing:** a fake NetworkManager (Python + GIO) on the private system bus with a
  Wi-Fi device, ten access points (open, WEP, WPA2, WPA2/WPA3, WPA3-only, enterprise,
  hidden, a non-ASCII name, two APs for one name), saved profiles (one with a wrong
  password, one hotspot, one wired) and joins that check the password like NetworkManager
  without a secret agent (NEED_AUTH → FAILED with reason 7). Each scan changes signal
  levels and makes a network appear or vanish.
- **Against a real NetworkManager** (read-only, on a desktop without a Wi-Fi adapter):
  the nested shell's system bus was an `xdg-dbus-proxy --filter` that let through only
  property reads, `GetDevices`, `ListConnections`, `GetSettings` and `RequestScan`. The
  real devices and saved profiles parse, the card stays hidden without a Wi-Fi device, and
  the shell made no call the proxy refused. Joining on real hardware is still untested.
- **Cost:** opening and closing the flyout 20 times left the shell's RSS level (+14 kB
  per open); nothing scans after it closes.
