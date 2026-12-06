# DMS parity

This page tracks how CLS compares to [DankMaterialShell](https://github.com/AvengeMedia/DankMaterialShell),
section by section. It works as a to-do list: anything marked ✗ or ◐ is open for whoever
feels like building it.

Key: ✓ done · ◐ partly done · ✗ not yet · ★ CLS only, DMS doesn't have it

## Settings app sections

| DMS area | CLS | Notes |
|---|---|---|
| Appearance / theme | ◐ | Done: 7 palettes, every colour editable, font, weight, size, corner radius, animation speed, reduce motion, icon theme. Missing: matugen (Material You from the wallpaper), light/dark auto switch. |
| Wallpaper | ◐ | Done: folder browser, thumbnails, per-monitor wallpapers, random/next/prev, fit modes, other backends. Missing: wallpaper-based colours, cycling on a timer, transitions. |
| Bar ("DankBar") | ✓ | Done: any number of bars on any edge and any monitors. Floating/full, size, margins, padding, opacity, border, auto-hide, exclusive zone, layer, widget style, font/icon scale, start/center/end widget lists, layout presets. A drag-and-drop arranger would be nicer than the current chips. |
| Bar widgets | ◐ | Done: launcher button, workspaces, clock, window title, CPU, memory, separator, spacer. Missing: media, tray, audio, network, bluetooth, battery, notifications button, power menu, control-center button, GPU, temperature, weather, idle inhibitor. |
| Workspaces | ✓★ | Labels (numbers/dots), show empty, scroll to switch, wrap. **Per-monitor workspaces** are CLS only. |
| Window switcher (Alt-Tab) | ✓★ | MRU order; reaches windows behind floating ones, in group tabs, under fullscreen, on other workspaces/monitors; quick-tap flip; same-app cycling; scope; list/grid; never takes keyboard focus. Missing: live thumbnails. |
| Launcher ("Spotlight") | ◐ | Done: icons, list/grid, sizes, position, fuzzy search, usage sorting, history, launch prefix (e.g. `uwsm app --`), terminal apps. Missing: file search, calculator, plugins/modes, compact search (`SUPER + ALT + space`). ★ Can run as its own process to free memory when closed. |
| Keybinds | ◐ | Done: record, rebind, enable/disable, custom commands, duplicate warnings, taking over other binds, reset. Only actions CLS has so far are offered: launcher, settings, reload, wallpaper, dock. |
| Dock | ✓★ | Any number of docks on any edge and monitors, centered on the screen or the available area; pinned + running apps, per app or per window; dots/line/count indicators; never / auto-hide / intellihide plus a show-dock keybind; magnify on hover; drag to reorder or pin; middle-click new window or close; scroll to cycle windows; right-click window list, pin/unpin, close. ★ Clicking reaches hidden windows like Alt-Tab. Missing: trash item, window previews. |
| Notifications | ✗ | Notification daemon, popups, history, do-not-disturb. |
| Control center | ✗ | Quick toggles, volume, brightness, network, bluetooth. |
| Lock screen | ✗ | |
| Clipboard history (`SUPER + V`) | ✗ | |
| Process list (`SUPER + M`) | ✗ | |
| Power menu | ✗ | |
| Displays | ✗ | Use Hyprland's own `hl.monitor` for now. |
| Input | ✗ | |
| Default apps | ◐ | Only the terminal for `Terminal=true` apps. |
| Hyprland | ◐ | Blur rule, ignore-alpha, workspace bind modifier, connection status, one-click "Apply to Hyprland". Missing: gaps, rounding, animations. |
| Presets | ◐ | Built-in palette and layout presets. Missing: saving your own, import/export, backup before applying. |
| Window zones (FancyZones-style) | ◐★ | Six layouts, per-monitor overrides, gaps, numbered picker, cycling and return to tiling. Opt in and choose your own shortcuts. Custom layouts, spanning and drag gestures remain in the [plan](PLAN.md#window-zones-like-powertoys-fancyzones-not-in-dms). |
| Plugins | ✗ | Later: Lua scripting and plugins over IPC. |
| Performance | ★ | Renderer choice (Cairo / GL / Vulkan) and restarting the shell. |
| About | ✓ | |

## Default keybinds

| DMS | Action | CLS |
|---|---|---|
| `SUPER + space` | launcher | ✓ |
| `SUPER + comma` | settings | ✓ |
| `SUPER + 1..9` | workspace N | ✓★ per monitor |
| `SUPER + SHIFT + 1..9` | move window to workspace N | ✓★ per monitor |
| `SUPER + V` | clipboard | ✗ |
| `SUPER + M` | process list | ✗ |
| `SUPER + N` | notifications | ✗ |
| `SUPER + Y` | wallpaper browser | ✗ (Settings → Wallpaper for now) |
| `SUPER + TAB` | overview | ✗ |
| `SUPER + ALT + L` | lock | ✗ |
| `ALT + TAB` | window switcher | ✓★ reaches hidden windows |
| Media / volume / brightness keys | OSD + change | ✗ |

## Things CLS does differently on purpose

- **Separate processes.** Settings, and the launcher if you want, run only while open,
  so the always-running shell stays around 12 MB.
- **No Hyprland plugin.** Per-monitor workspaces are plain workspace rules plus Lua binds,
  so a Hyprland update can't break them.
- **Never edits `hyprland.lua`.** CLS writes its own `cls.lua`, and you paste a short
  loader yourself.
