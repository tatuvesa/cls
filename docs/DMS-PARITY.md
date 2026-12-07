# DMS parity

This page tracks how CLS compares to [DankMaterialShell](https://github.com/AvengeMedia/DankMaterialShell),
section by section. It works as a to-do list: anything marked ✗ or ◐ is open for whoever
feels like building it.

Key: ✓ done · ◐ partly done · ✗ not yet · ★ CLS only, DMS doesn't have it

## Settings app sections

| DMS area | CLS | Notes |
|---|---|---|
| Appearance / theme | ◐ | Done: `System / Auto / Dark / Light` mode switch, live desktop preview card, starter wallpapers, visual colour swatches, every colour editable, surface tint, panel opacity, border width/opacity, drop shadows, pill radius, workspace indicator style (`pill`/`underline`/`box`), font & scale, corner radius, DMS animation styles (`Standard`, `Directional`, `Depth`, `Fluid`, `Fade`), animation speed presets (`Off`, `Short`, `Medium`, `Long`, `Custom`), interface density (`Spacious`, `Comfortable`, `Compact`, `Dense`), dim background behind modals, reduce motion, icon theme, Material You colours from wallpaper via `matugen` (`-m smart` in Auto mode, CLS theme, Hyprland borders, optional GTK `cls-colors.css`). Missing: automatic time-based light/dark schedule. |
| Wallpaper | ◐ | Done: 4 bundled starter wallpapers, folder browser, thumbnails, per-monitor wallpapers, random/next/prev, automatic cycling timer, fit modes, other backends. Missing: transitions. |
| Bar ("DankBar") | ✓ | Done: any number of bars on any edge and any monitors. Floating/full, size, margins, padding, opacity, border, auto-hide, exclusive zone, layer, widget style, font/icon scale, start/center/end widget lists, starter layouts popover. A drag-and-drop arranger would be nicer than the current chips. |
| Bar widgets | ◐ | Done: uniform flyout design + centered/start/end section alignment for all clickable widgets: launcher button, workspaces, clock (centered calendar flyout), window title, CPU & memory (live System Monitor flyout with per-core bars, top processes, and Process Monitor link), notifications bell (count, Do Not Disturb), control-center button, clipboard button, media (MPRIS: title, play/pause, previous/next, flyout), system tray (dbusmenu menus, attention state, hide passive or by id), volume (slider & output device flyout, scroll, mute, mixer), network (NetworkManager: wired, Wi-Fi signal and name, VPN, no internet, Wi-Fi toggle flyout), bluetooth (BlueZ status, power toggle & paired/connected devices flyout), battery (UPower; warning/critical levels, power profile flyout), separator, spacer. Missing: weather, GPU, temperature, media popout with album art, per-app volume. |
| Workspaces | ✓★ | Labels (numbers/dots), show empty, scroll to switch, wrap. **Per-monitor workspaces** are CLS only. |
| Window switcher (Alt-Tab) | ✓★ | MRU order; reaches windows behind floating ones, in group tabs, under fullscreen, on other workspaces/monitors; quick-tap flip; same-app cycling; scope; list/grid; never takes keyboard focus. Missing: live thumbnails. |
| Launcher ("Spotlight") | ◐ | Done: icons, list/grid, `micro`/`small`/`medium`/`large` sizes, 9 positions + relative trigger positioning (`open_from_trigger`) with DMS entrance animations, inline math calculator (`2+2`, `= sqrt(144)`), shell command runner (`> cmd`), quick CLS actions (`? query`), fuzzy search, usage sorting, history, launch prefix (e.g. `uwsm app --`), terminal apps. Missing: file search. ★ Can run as its own process to free memory when closed. |
| Keybinds | ◐ | Done: record, rebind, enable/disable, custom commands, duplicate warnings, taking over other binds, reset. Actions include launcher, settings, reload, wallpaper, dock, notifications, Do Not Disturb, clipboard, control center, night light, power menu, process monitor, volume, brightness, and media. |
| Dock | ✓★ | Any number of docks on any edge and monitors, centered on the screen or the available area; pinned + running apps, per app or per window; dots/line/count indicators; never / auto-hide / intellihide plus a show-dock keybind; magnify on hover; drag to reorder or pin; middle-click new window or close; scroll to cycle windows; right-click window list, pin/unpin, close. ★ Clicking reaches hidden windows like Alt-Tab. Missing: trash item, window previews. |
| Notifications | ◐ | Done: notification daemon (spec 1.2: actions, body markup and links, images, progress values, replacement and stack tags, resident and transient), popups in six positions on the focused or a fixed monitor, hover to pause, click to open the app, middle-click to dismiss, right-click per-app menu, per-app rules (mute, hide from history, allow in DND, urgency override), per-urgency timeouts, ignore app timeouts, countdown bar, over fullscreen, privacy mode, merge repeats, history with count and age limits that survives restarts, Do Not Disturb with critical passthrough, test button. ★ Waits for another daemon instead of fighting it. Missing: grouping by app in the history, inline replies, sounds. |
| Control center | ✓ | Quick toggles (Wi-Fi, Bluetooth, Do Not Disturb, Power Profile, Keep Awake, Theme Mode, Night Light), volume + brightness sliders, mini media card, clickable CPU/RAM/Battery pills, inline two-click power menu (Lock, Suspend, Reboot, Power off). |
| Lock screen | ✗ | |
| Polkit agent | ✗ | Urgent: DMS answers authentication prompts; CLS doesn't yet. See PLAN "Polkit agent". |
| Clipboard history (`SUPER + V`) | ◐ | Done: text and image history via `wlr-data-control`, search, pins (`Ctrl+P`), remove/clear, secret filtering (`x-kde-passwordManagerHint`), optional persistence in `~/.local/state/cls/clipboard`, keep-on-close, configurable panel size, bar widget, `cls ipc clipboard`. Missing: auto-clear timer, paste-on-select, `ext-data-control`, restoring all original MIME types. |
| Process list (`SUPER + M`) | ✓ | Standalone searchable/sortable CPU & Memory Process Monitor (`SUPER + M` / `cls ipc processes`) with two-click Terminate, plus live System Monitor flyout on CPU/RAM bar click. |
| Power menu | ✓ | Standalone configurable Power Menu (`SUPER + X` / `cls ipc power-menu`) with grid/list layout, 1–N & arrow keyboard navigation, and optional confirm; plus inline two-click power menu in Control Center. |
| Displays | ◐★ | Arrangement canvas with edge snapping and no overlaps, identify, resolution/refresh, scale (only whole-pixel values), rotation/flip, position, mirror, disable, VRR, 10-bit, colour gamut/HDR with SDR brightness and saturation, **display profiles that auto-switch on hotplug**. **Apply** reverts by itself after 15 s unless kept (★), and settings of unplugged outputs are kept. Opt-in: off, your `hl.monitor` lines stay in charge. Missing: custom modes, ICC profiles, SDR transfer function. |
| Night light / gamma | ✓ | Native `wlr-gamma-control`: night/day Kelvin & gamma, manual / scheduled / local sunrise-sunset modes, transition duration, pause on fullscreen or listed apps, Control Center toggle & `night-light` keybind. |
| Per-display popups/OSD | ✓ | Notification popups follow the focused monitor or a chosen one; OSD appears on the focused monitor. |
| Input | ◐ | Opt-in keyboard (layouts, layout-switch shortcut, variant, model, XKB options, repeat rate/delay, Num Lock), mouse (follow_mouse, sensitivity, accel_profile, natural scroll, left-handed, scroll factor), and touchpad (natural scroll, tap-to-click, tap-and-drag, disable while typing, middle-click emulation, clickfinger, scroll factor), written to `cls.lua`. Missing: per-window layout memory. |
| Power & sleep | ✓ | Separate AC and battery timers for lock, DPMS, and suspend via `ext-idle-notify-v1`, lock command, suspend/hibernate/suspend-then-hibernate, lock before suspend. |
| Battery | ✓ | Bar widget with warning/critical levels, low/critical notifications, power profile auto-switch on AC/battery via `power-profiles-daemon`. |
| OSD | ✓ | Volume, brightness, and power profile OSD pills with configurable position, duration, width, opacity, border, and percentage display. |
| Default apps | ✓ | Terminal + 14 MIME categories (browser, email, file manager, text, images, video, music, PDF, archives, documents, spreadsheets, presentations, calendar, torrents) written to `mimeapps.list` / `xdg-terminals.list` via GIO. |
| Autostart | ✓ | List, toggle, remove, add app or command in `~/.config/autostart` + `/etc/xdg/autostart`; opt-in CLS runner (`autostart.run`) that skips automatically when systemd's `xdg-desktop-autostart.target` is active. |
| Per-app launch options ("Edit app") | ◐ | Done: per-app name, icon, extra arguments, environment, prefix, discrete GPU (`switcheroo-control` / `DRI_PRIME=1`), hide from launcher; used by launcher, dock and autostart. Missing: launcher right-click "Edit app" shortcut / `cls-settings --page`. |
| Window rules | ✓ | GUI editor writing `hl.window_rule` into `cls.lua`, pre-filled from an open window, extra effects map, plus a read-only list of rules in your Hyprland config. |
| Icon substitutions | ✓ | Window class glob (`*`, `?`) → icon name or image path table used by docks, Alt-Tab and the bar. |
| Hyprland | ✓ | Blur rule, ignore-alpha, workspace bind modifier, connection status, opt-in window look & layout (gaps, rounding, border size, active/inactive opacity, blur size/passes/vibrancy, dwindle/master layout, resize on border), one-click "Apply to Hyprland". |
| Presets | ◐ | Visual colour swatches and compact starter layouts popover. Missing: saving your own, import/export, backup before applying. |
| Window zones (FancyZones-style) | ✓★ | Six built-in layouts plus custom ones, per-monitor overrides, gaps, a numbered picker with spanning (drag or Shift), cycling, return to tiling, to-scale preview in Settings, and **modifier-assisted drag-to-snap** (`SUPER + Shift + Drag`). Opt in and choose your own shortcuts. Custom layouts drawn in an editor (split, resize, merge, undo). |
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
| `SUPER + M` | process list | ✓ |
| `SUPER + X` | power menu | ✓ |
| `SUPER + N` | notifications | ✓ history panel |
| `SUPER + Y` | wallpaper browser | ✗ (Settings → Wallpaper for now) |
| `SUPER + TAB` | overview | ✗ |
| `SUPER + ALT + L` | lock | ✗ |
| `ALT + TAB` | window switcher | ✓★ reaches hidden windows |
| Media / volume keys | OSD + change | ✓ change (step from the volume widget) + OSD |
| Brightness keys | OSD + change | ✓ change (5% step) + OSD |

## Things CLS does differently on purpose

- **Separate processes.** Settings, and the launcher if you want, run only while open,
  so the always-running shell stays around 12 MB.
- **No Hyprland plugin.** Per-monitor workspaces are plain workspace rules plus Lua binds,
  so a Hyprland update can't break them.
- **Never edits `hyprland.lua`.** CLS writes its own `cls.lua`, and you paste a short
  loader yourself.
