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
| Bar widgets | ◐ | Done: launcher button, workspaces, clock, window title, CPU, memory, notifications bell (count, Do Not Disturb), clipboard button, media (MPRIS: title, play/pause, previous/next, switch player), system tray (dbusmenu menus, attention state, hide passive or by id), volume (scroll, mute, mixer), network (NetworkManager: wired, Wi-Fi signal and name, VPN, no internet), battery (UPower; warning and critical levels), separator, spacer. Missing: bluetooth, power menu, control-center button, GPU, temperature, weather, idle inhibitor, media popout with album art, per-app volume. |
| Workspaces | ✓★ | Labels (numbers/dots), show empty, scroll to switch, wrap. **Per-monitor workspaces** are CLS only. |
| Window switcher (Alt-Tab) | ✓★ | MRU order; reaches windows behind floating ones, in group tabs, under fullscreen, on other workspaces/monitors; quick-tap flip; same-app cycling; scope; list/grid; never takes keyboard focus. Missing: live thumbnails. |
| Launcher ("Spotlight") | ◐ | Done: icons, list/grid, sizes, position, fuzzy search, usage sorting, history, launch prefix (e.g. `uwsm app --`), terminal apps. Missing: file search, calculator, plugins/modes, compact search (`SUPER + ALT + space`). ★ Can run as its own process to free memory when closed. |
| Keybinds | ◐ | Done: record, rebind, enable/disable, custom commands, duplicate warnings, taking over other binds, reset. Only actions CLS has so far are offered: launcher, settings, reload, wallpaper, dock, notifications, Do Not Disturb, clipboard, volume, media. |
| Dock | ✓★ | Any number of docks on any edge and monitors, centered on the screen or the available area; pinned + running apps, per app or per window; dots/line/count indicators; never / auto-hide / intellihide plus a show-dock keybind; magnify on hover; drag to reorder or pin; middle-click new window or close; scroll to cycle windows; right-click window list, pin/unpin, close. ★ Clicking reaches hidden windows like Alt-Tab. Missing: trash item, window previews. |
| Notifications | ◐ | Done: notification daemon (spec 1.2: actions, body markup and links, images, progress values, replacement and stack tags, resident and transient), popups in six positions on the focused or a fixed monitor, hover to pause, click to open the app, per-urgency timeouts, ignore app timeouts, countdown bar, over fullscreen, privacy mode, merge repeats, history with count and age limits that survives restarts, Do Not Disturb with critical passthrough, test button. ★ Waits for another daemon instead of fighting it. Missing: per-app rules (mute, ignore, priority, allow in DND), grouping by app in the history, inline replies, sounds. |
| Control center | ✗ | Quick toggles, volume, brightness, network, bluetooth. |
| Lock screen | ✗ | |
| Polkit agent | ✗ | Urgent: DMS answers authentication prompts; CLS doesn't yet. See PLAN "Polkit agent". |
| Clipboard history (`SUPER + V`) | ◐ | Done: text and image history via `wlr-data-control`, search, pins (`Ctrl+P`), remove/clear, secret filtering (`x-kde-passwordManagerHint`), optional persistence in `~/.local/state/cls/clipboard`, keep-on-close, configurable panel size, bar widget, `cls ipc clipboard`. Missing: auto-clear timer, paste-on-select, `ext-data-control`, restoring all original MIME types. |
| Process list (`SUPER + M`) | ✗ | |
| Power menu | ✗ | Planned: choose actions, default action, hold to confirm, custom commands. |
| Displays | ◐★ | Arrangement canvas with edge snapping and no overlaps, identify, resolution/refresh, scale (only whole-pixel values), rotation/flip, position, mirror, disable, VRR, 10-bit, colour gamut/HDR with SDR brightness and saturation. **Apply** reverts by itself after 15 s unless kept (★), and settings of unplugged outputs are kept. Opt-in: off, your `hl.monitor` lines stay in charge. Missing: custom modes, ICC profiles, SDR transfer function, profiles that switch on hotplug. |
| Night light / gamma | ✗ | Planned: day/night temperature, manual/schedule/sunrise-sunset, transition, pause for fullscreen or listed apps. |
| Per-display popups/OSD | ◐ | Notification popups follow the focused monitor or a chosen one. OSD and toasts come with those features. |
| Input | ✗ | Planned: keyboard layouts, switch shortcut, XKB options, repeat; mouse/touchpad speed, accel, natural scroll, tap to click, disable while typing. Opt-in, written to `cls.lua`. |
| Power & sleep | ✗ | Planned: idle lock/display-off/suspend timers per AC/battery, lock before suspend, fade to lock. |
| Battery | ◐ | Done: bar widget with warning/critical levels. Planned: low/critical alerts, power profile per AC/battery. |
| OSD | ✗ | Planned: volume, mic, brightness, caps/num lock, keyboard layout, power profile; position, duration. |
| Default apps | ✓ | Terminal + 14 MIME categories (browser, email, file manager, text, images, video, music, PDF, archives, documents, spreadsheets, presentations, calendar, torrents) written to `mimeapps.list` / `xdg-terminals.list` via GIO. |
| Autostart | ✓ | List, toggle, remove, add app or command in `~/.config/autostart` + `/etc/xdg/autostart`; opt-in CLS runner (`autostart.run`) that skips automatically when systemd's `xdg-desktop-autostart.target` is active. |
| Per-app launch options ("Edit app") | ◐ | Done: per-app name, icon, extra arguments, environment, prefix, discrete GPU (`switcheroo-control` / `DRI_PRIME=1`), hide from launcher; used by launcher, dock and autostart. Missing: launcher right-click "Edit app" shortcut / `cls-settings --page`. |
| Window rules | ✓ | GUI editor writing `hl.window_rule` into `cls.lua`, pre-filled from an open window, extra effects map, plus a read-only list of rules in your Hyprland config. |
| Icon substitutions | ✓ | Window class glob (`*`, `?`) → icon name or image path table used by docks, Alt-Tab and the bar. |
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
| `SUPER + V` | clipboard | ✓ |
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
