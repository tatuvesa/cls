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
| Bar widgets | ◐ | Done: launcher button, workspaces, clock, window title, CPU, memory, notifications bell (count, Do Not Disturb), media (MPRIS: title, play/pause, previous/next, switch player), system tray (dbusmenu menus, attention state, hide passive or by id), volume (scroll, mute, mixer), network (NetworkManager: wired, Wi-Fi signal and name, VPN, no internet), battery (UPower; warning and critical levels), separator, spacer. Missing: bluetooth, power menu, control-center button, GPU, temperature, weather, idle inhibitor, media popout with album art, per-app volume. |
| Workspaces | ✓★ | Labels (numbers/dots), show empty, scroll to switch, wrap. **Per-monitor workspaces** are CLS only. |
| Window switcher (Alt-Tab) | ✓★ | MRU order; reaches windows behind floating ones, in group tabs, under fullscreen, on other workspaces/monitors; quick-tap flip; same-app cycling; scope; list/grid; never takes keyboard focus. Missing: live thumbnails. |
| Launcher ("Spotlight") | ◐ | Done: icons, list/grid, sizes, position, fuzzy search, usage sorting, history, launch prefix (e.g. `uwsm app --`), terminal apps. Missing: file search, calculator, plugins/modes, compact search (`SUPER + ALT + space`). ★ Can run as its own process to free memory when closed. |
| Keybinds | ◐ | Done: record, rebind, enable/disable, custom commands, duplicate warnings, taking over other binds, reset. Only actions CLS has so far are offered: launcher, settings, reload, wallpaper, dock, notifications, Do Not Disturb. |
| Dock | ✓★ | Any number of docks on any edge and monitors, centered on the screen or the available area; pinned + running apps, per app or per window; dots/line/count indicators; never / auto-hide / intellihide plus a show-dock keybind; magnify on hover; drag to reorder or pin; middle-click new window or close; scroll to cycle windows; right-click window list, pin/unpin, close. ★ Clicking reaches hidden windows like Alt-Tab. Missing: trash item, window previews. |
| Notifications | ◐ | Done: notification daemon (spec 1.2: actions, body markup and links, images, progress values, replacement and stack tags, resident and transient), popups in six positions on the focused or a fixed monitor, hover to pause, click to open the app, per-urgency timeouts, ignore app timeouts, countdown bar, over fullscreen, privacy mode, merge repeats, history with count and age limits that survives restarts, Do Not Disturb with critical passthrough, test button. ★ Waits for another daemon instead of fighting it. Missing: per-app rules (mute, ignore, priority, allow in DND), grouping by app in the history, inline replies, sounds. |
| Control center | ✗ | Quick toggles, volume, brightness, network, bluetooth. |
| Lock screen | ✗ | |
| Clipboard history (`SUPER + V`) | ✗ | Planned options: max entries/size, auto-clear, pins, click or Enter to paste. |
| Process list (`SUPER + M`) | ✗ | |
| Power menu | ✗ | Planned: choose actions, default action, hold to confirm, custom commands. |
| Displays | ◐★ | Arrangement canvas with edge snapping and no overlaps, identify, resolution/refresh, scale (only whole-pixel values), rotation/flip, position, mirror, disable, VRR, 10-bit, colour gamut/HDR with SDR brightness and saturation. **Apply** reverts by itself after 15 s unless kept (★), and settings of unplugged outputs are kept. Opt-in: off, your `hl.monitor` lines stay in charge. Missing: custom modes, ICC profiles, SDR transfer function, profiles that switch on hotplug. |
| Night light / gamma | ✗ | Planned: day/night temperature, manual/schedule/sunrise-sunset, transition, pause for fullscreen or listed apps. |
| Per-display popups/OSD | ◐ | Notification popups follow the focused monitor or a chosen one. OSD and toasts come with those features. |
| Input | ✗ | Planned: keyboard layouts, switch shortcut, XKB options, repeat; mouse/touchpad speed, accel, natural scroll, tap to click, disable while typing. Opt-in, written to `cls.lua`. |
| Power & sleep | ✗ | Planned: idle lock/display-off/suspend timers per AC/battery, lock before suspend, fade to lock. |
| Battery | ◐ | Done: bar widget with warning/critical levels. Planned: low/critical alerts, power profile per AC/battery. |
| OSD | ✗ | Planned: volume, mic, brightness, caps/num lock, keyboard layout, power profile; position, duration. |
| Default apps | ◐ | Only the terminal for `Terminal=true` apps. Planned: browser, mail, files, terminal, editor, PDF, image/video/music and more, written to `mimeapps.list`. |
| Autostart | ✗ | Planned: add/disable/remove XDG autostart apps and commands, command wrapper, warn when nothing runs them. |
| Per-app launch options ("Edit app") | ◐ | Done: one global launch prefix. Planned: per-app name/icon, extra arguments, environment, prefix, discrete GPU, hide. Used by launcher, dock and autostart. |
| Window rules | ✗ | Planned: GUI editor writing `hl.window_rule` into `cls.lua`, pre-filled from an open window. |
| Icon substitutions | ✗ | Planned: window class → icon name table for the dock, Alt-Tab and window title. |
| Hyprland | ◐ | Blur rule, ignore-alpha, workspace bind modifier, connection status, one-click "Apply to Hyprland". Missing: gaps, rounding, border, animations, dwindle/master/scrolling layout options. |
| Presets | ◐ | Built-in palette and layout presets. Missing: saving your own, import/export, backup before applying. |
| Window zones (FancyZones-style) | ◐★ | Six built-in layouts plus custom ones, per-monitor overrides, gaps, a numbered picker with spanning (drag or Shift), cycling, return to tiling, and a to-scale preview in Settings. Opt in and choose your own shortcuts. Custom layouts drawn in an editor (split, resize, merge, undo). Drag gestures remain in the [plan](PLAN.md#window-zones-like-powertoys-fancyzones-not-in-dms). |
| Plugins | ✗ | Later: Lua scripting and plugins over IPC. |
| Greeter | ✗ | Last item on the plan: an SDDM fork with the CLS look. |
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
| `SUPER + N` | notifications | ✓ history panel |
| `SUPER + Y` | wallpaper browser | ✗ (Settings → Wallpaper for now) |
| `SUPER + TAB` | overview | ✗ |
| `SUPER + ALT + L` | lock | ✗ |
| `ALT + TAB` | window switcher | ✓★ reaches hidden windows |
| Media / volume keys | OSD + change | ◐ change (step from the volume widget), no OSD yet |
| Brightness keys | OSD + change | ✗ |

## Things CLS does differently on purpose

- **Separate processes.** Settings, and the launcher if you want, run only while open,
  so the always-running shell stays around 12 MB.
- **No Hyprland plugin.** Per-monitor workspaces are plain workspace rules plus Lua binds,
  so a Hyprland update can't break them.
- **Never edits `hyprland.lua`.** CLS writes its own `cls.lua`, and you paste a short
  loader yourself.
