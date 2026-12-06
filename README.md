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

To try CLS inside your existing Wayland desktop, run `./scripts/preview.sh` from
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
  - clock (strftime formats, separate vertical format)
  - window title
  - CPU and memory
  - separator and spacer
- **Per-monitor workspaces**, niri style. Every monitor has its own 1–9.
  `SUPER + 2` means "workspace 2 *of the monitor I'm on*", so it never yanks you onto
  another screen, out of a fullscreen game for example.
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
- **Window zones** (optional). Pick a numbered rectangle with the mouse or keyboard.
  CLS floats just the window you snap. Hyprland keeps tiling everything else.
  Choose from six layouts per monitor, adjust the gap and assign your own shortcuts.
  Start under **Settings → Zones**. Zones are off by default and ship without shortcuts.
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
  - icons, list or grid view, fuzzy search;
  - most-used apps first;
  - Terminal apps open in your terminal.

  It can run as its own short-lived process, so it uses no memory while closed.
- **Wallpaper manager.**
  - Folder browser with thumbnails, per-monitor wallpapers, and next / previous / random
    from the CLI or a keybind.
  - Draws the wallpaper itself by default. It can also hand off to hyprpaper, swww or any
    command, at your own risk.
- **Settings app** (`SUPER + comma`):
  - Appearance, Bars, Dock, Workspaces, Widgets, Launcher, Alt-Tab, Zones, Wallpaper,
    Keybinds, Hyprland, Performance and About pages.
  - Changes apply live as you edit.
  - Palette presets: Ocean, Rose, Forest, Amber, Lavender, Amoled Noir, Paper.
  - Layout presets: Top bar, Bottom bar, Vertical left, DMS-like, Dock + top bar, Minimal,
    Low-end.
- **Keybinds.**
  - DMS defaults, rebindable in settings: record a key combination, enable or disable a
    bind, or bind any command.
  - CLS takes over the keys it uses from other binds (DMS's included), so nothing fires
    twice. Your other binds aren't touched.
- **Blur** behind every CLS surface, done by Hyprland through generated layer rules.
- **Live reload** of `config.toml` and `style.css`, plus monitor hotplug. Hotplugging never
  renumbers existing monitors' workspaces.

### Not yet

This is the rest of [the plan](docs/PLAN.md), roughly in order:

- custom zone layouts and drag-to-snap
- a Displays page (arrangement, modes, scale, VRR, HDR, profiles, night light)
- an Applications page (default apps, autostart, per-app launch options, window rules)
- notifications
- tray, audio, network, battery and media widgets
- control center
- clipboard
- lock screen
- file search in the launcher
- matugen colours from the wallpaper
- input, power and OSD settings
- plugins
- a greeter, forked from SDDM (last)

[`docs/DMS-PARITY.md`](docs/DMS-PARITY.md) tracks which DMS settings exist so far.

## Memory

Measured in a nested Hyprland session with the default Cairo renderer.

- **Private (USS)** is memory only CLS uses.
- **PSS** also counts a fair share of the shared GTK libraries.
- **RSS**, what `ps` shows, counts the shared libraries in full and comes to about 50 MB.

| What's running | Private (USS) | PSS |
|---|---|---|
| Shell, 4 bars on 2 monitors | ~12 MB | ~21 MB |
| + built-in wallpaper (a 4K and a 1080p image) | +~30 MB | |
| Alt-Tab switcher, after first use | +~3 MB, stays | |
| A dock on each of 2 monitors | +~2 MB, ~3 MB after use | |
| Launcher, default mode, after first open | +~30 MB, stays | |
| Launcher, `unload_on_close = true`, while open | ~40 MB in its own process | |
| Launcher, `unload_on_close = true`, closed | 0, the process exits | |
| Settings app, while open | ~78 MB in its own process | |
| Settings app, closed | 0 | |

The process-mode launcher opens in about 0.1 s instead of instantly, which is the price
of freeing its memory.

Renderer choice (`performance.renderer`), two bars on two monitors:

| Renderer | Private (USS) | PSS |
|---|---|---|
| `cairo` (default) | ~12 MB | ~20 MB |
| `gl` | ~37 MB | ~52 MB |
| `auto` (GTK default, Vulkan) | ~46 MB | ~64 MB |

A bar redraws a few times a minute, so software rendering is the lightest choice. Blur is
done by Hyprland, so it costs CLS nothing either way. There's no polling: the clock wakes
once a minute (once a second if your format shows seconds), and the CPU and memory
widgets every `interval_secs`.

## Quick start

The full version, with dependencies, DMS notes and troubleshooting, is in
[INSTALL.md](INSTALL.md).

```sh
cargo build --release
install -Dm755 -t ~/.local/bin target/release/cls target/release/cls-settings
cls config init      # ~/.config/cls/config.toml with every default spelled out
cls gen              # ~/.config/cls/hypr/cls.lua: blur rule, workspaces, keybinds
cls gen --loader     # the lines to paste at the END of ~/.config/hypr/hyprland.lua
cls run
```

**CLS never edits your Hyprland config.** You paste the loader yourself. It wraps the
`dofile` in a `pcall`, so a missing or broken `cls.lua` shows a notification instead of
breaking Hyprland.

## Using it

### CLI

```text
cls [run]                                  start the shell
cls settings                               open the settings app
cls ipc launcher [toggle|open|close]       show or hide the launcher
cls ipc launcher search TEXT               open the launcher with TEXT typed in
cls ipc switcher next|prev|app|confirm|cancel   drive Alt-Tab (normally the keys do this)
cls ipc dock [toggle|show|hide]            show auto-hiding docks, or let them hide again
cls ipc zones pick                       show the numbered picker for the focused window
cls ipc zones 1|2|3|4                    snap directly to a zone in the current layout
cls ipc zones 1-2                        span zones 1 to 2 (any N-M)
cls ipc zones next|prev|unsnap|cancel    cycle, return to tiling or dismiss the picker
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
end = ["window_title", "separator", "cpu", "memory"]

[[bars]]
name = "side"
edge = "left"
monitors = ["HDMI-A-1"]   # empty = every monitor
style = "full"            # or "floating"
size = 44
start = ["workspaces"]
end = ["clock"]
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
shortcut if you want to keep global bindings sparse. Use **Apply to Hyprland** after
changing shortcuts or toggling the feature. Layout and gap changes apply to your next snap.

Click a zone or press its number. To span zones, drag from one zone to another, or
hold **Shift** while clicking zones or pressing their numbers and then let go of Shift
(**Enter** works too). The window fills the rectangle around the chosen zones, gaps
included, so zones 1 and 4 of a 2 × 2 grid give the whole screen. **Esc** cancels.
**Backspace** returns a snapped window to tiling. These keys work only while the picker
is open. The settings page shows each layout to scale on your monitors. The picker uses the
window's monitor and leaves room for reserved bars and docks. Ungroup grouped windows
first. Apps can enforce minimum sizes. Moving a snapped window manually leaves it floating.

```toml
[zones]
enabled = true
layout = "columns"        # columns, thirds, rows, grid, priority or focus
gap = 8                   # logical pixels around and between zones

[zones.monitors]
DP-1 = "priority"         # wider middle column on this output

[zones.keys]              # optional, each value is a Hyprland key combination
# Available actions are pick, next, prev, unsnap, 1, 2, 3 and 4.
# Spans have no shortcut actions. Use the picker or `cls ipc zones 1-2` in your own binds.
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

Keybind actions are `launcher`, `settings`, `reload`, `wallpaper-next`, `dock`, or
`exec:<any command>`:

```toml
[[keybinds]]
keys = "SUPER + SHIFT + w"
action = "wallpaper-next"
```

For anything the config doesn't cover, `~/.config/cls/style.css` is loaded on top of the
generated theme. Useful selectors:

- bars: `window.cls-bar`, `#bar-<name>`, `.cls-bar.top`, `.cls-bar.vertical`, `.bar-body`
- widgets: `.workspaces button.focused`, `.clock`, `.window-title`
- launcher: `.cls-launcher`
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
                  wallpaper, CSS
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
