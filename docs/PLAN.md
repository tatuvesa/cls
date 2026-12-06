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
  - **Placement:** edge and monitor filter.
  - **Hiding:** always show, auto-hide, intellihide (hides when a window overlaps), or reveal on a hotkey.
  - **Icons:** size, spacing, padding, background opacity/radius, hover magnification on/off with scale, and animation speed.
  - **Apps:** pinned apps (drag to reorder), whether to show running unpinned apps, group windows per app,
    indicator style (dot/line/count), and per-workspace or per-monitor filtering.
  - **Extras:** optional launcher/trash/separator items, middle-click and scroll actions, and right-click menus with window lists.
- Running apps come from Hyprland `clients`. Icons come from `.desktop` files via the `freedesktop-desktop-entry` and icon lookup crates.

## Settings app
- The layout mirrors DMS categories: **Appearance/Theme**, **Wallpaper & Colors** (matugen),
  **Bars**, **Dock**, **Widgets**, **Launcher**, **Notifications**, **Lock screen**, **Keybinds**,
  **Displays**, **Input**, **Hyprland** (gaps, blur, rounding, animations, written as config fragments),
  **Default apps**, **Plugins**, **Presets**, and **About**.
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
Requested 2026-12-06. Not started.

- **Goal:** put a window in a precise spot quickly: pick a zone and the window snaps to
  exactly that rectangle. It's for quick, precise placement next to Hyprland's tiling,
  not instead of it.
- **Opt-in and separate:**
  - `[zones] enabled = false` by default. While off, nothing is generated into `cls.lua`,
    no overlay is built and nothing is bound.
  - It has its own settings page ("Zones"), not mixed into the Keybinds defaults.
- **No default keybinds.** Hyprland's bind space is already crowded by the DMS-style
  scheme, so the user picks every zone bind:
  - The actions are offered in the Keybinds page under a "Zones" group as "Not set" until
    recorded: `zones-pick`, `zones-next`, `zones-prev`, `zones-unsnap`, and maybe
    `zones-1`..`zones-9`.
  - `cls gen` only writes binds the user set.
  - The Zones page says so up front and links to recording them.
- **Hyprland tiling stays in effect.**
  - Only windows the user explicitly snaps are touched. Snapping makes the window
    floating and moves/resizes it to the zone, and everything else keeps tiling as usual.
  - `zones-unsnap`, or dragging the window out of its zone, puts it back into tiling.
  - Open question: an optional mode that pins tiled windows into zones instead of
    floating them (a custom Hyprland layout or `hl.layout` API?). Look into it, but
    floating is the baseline.
- **Layouts:**
  - Per monitor, optionally per workspace.
  - Zones are rectangles in fractions of the usable area: the monitor minus reserved space
    (bars, exclusive docks; `reserved` in `monitors` JSON), with a configurable gap.
  - Built-in templates: 2 / 3 columns, rows, 2×2 grid, "priority grid" (wide centre,
    narrow sides), and focus (one centred zone).
  - A custom editor in the settings app: split a zone horizontally / vertically, drag
    the dividers, merge neighbours. Saved in `config.toml`.
- **Placing a window:**
  1. **Picker:** the `zones-pick` bind shows an overlay of numbered zones on the focused
     monitor. Press a number or click a zone, and the focused window goes there; Escape
     cancels. Shift (or click-drag across zones) spans several zones. Use the same
     approach as the Alt-Tab switcher: overlay with `KeyboardMode::None`, Hyprland submap
     for the keys, and a single Lua `eval` to place the window.
  2. **Next / previous zone binds**, like Win+arrows in FancyZones.
  3. **Drag with a modifier** (FancyZones: hold Shift while dragging): show the zones,
     highlight the one under the pointer, snap on release.
     - Needs research: Hyprland has no drag-start event. Options: a submap / timer while
       the mouse-move bind is held, or polling `hl.get_cursor_pos()` while a button is
       down.
     - Keep it out of the first version if it costs idle CPU.
- **Placing, technically:**
  - Make the window floating, then `hl.dsp.window.resize({ x, y, window })` and
    `hl.dsp.window.move({ x, y, window })`. Both work on floating windows; on a
    maximized or fullscreen window they fail ("Window is fullscreen"), so unset that
    first.
  - Account for monitor scale and position (layout coordinates, see `Monitor::logical_rect`).
  - Grouped windows: move the whole group or refuse. Special workspaces: allowed.
- **Memory of placement (options):**
  - Re-snap zoned windows when the layout, the monitor or the reserved area changes.
  - "Open new windows of this app in their last zone" (FancyZones has this), keyed by
    window class.
  - Off by default.
- **Cost:** like the switcher, the overlay is built on first use and nothing polls
  while idle.
- **Verify** in the nested Hyprland:
  - Snap tiled and floating windows into every template.
  - Span two zones.
  - Unsnap returns the window to tiling.
  - Zones respect bars and exclusive docks on all four edges, at scale 1 and 2.
  - With zones disabled, `cls.lua` and memory are unchanged.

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
Status as of 2026-12-06. ✓ done, ◐ partly done, ✗ not started.
See [DMS-PARITY.md](DMS-PARITY.md) for the per-setting view.

1. ✓ A single top bar (workspaces, clock, window title) with blur through generated layer rules.
2. ✓ A config schema with live reload. Multiple bars on any edge and any monitor.
3. ✓ The IPC/CLI and the keybinds generator with DMS defaults, per-monitor workspaces, and
   the Alt-Tab switcher. Thumbnails are still ✗.
4. ◐ A settings app covering Bars, Dock, Theme, Keybinds, Workspaces, Widgets, Launcher,
   Alt-Tab, Wallpaper, Hyprland and Performance: done. Matugen colours: ✗.
5. ✓ The dock with its full option set, and presets (palettes and layouts). Still ✗ from
   the dock plan: a trash item and window previews.
6. ◐ Launcher (apps, icons, search) and wallpaper manager: done. Notifications, control
   center, clipboard, lock screen and launcher file search: ✗.
7. ✗ Plugins.

Next up, in rough order: window zones (opt-in, see
[Window zones](#window-zones-like-powertoys-fancyzones-not-in-dms)), notifications, the
remaining bar widgets (tray, audio, network, battery, media), then the control center.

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
