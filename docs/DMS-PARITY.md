# DMS parity

This page tracks how CLS compares to [DankMaterialShell](https://github.com/AvengeMedia/DankMaterialShell),
section by section. It works as a to-do list: anything marked ✗ or ◐ is open for whoever
feels like building it.

Key: ✓ done · ◐ partly done · ✗ not yet · ★ CLS only, DMS doesn't have it

## Settings app sections

| DMS area | CLS | Notes |
|---|---|---|
| Settings app | ✓ | Done: follows the CLS palette and panel opacity with Hyprland blur, DMS-style grouped sidebar with coloured icon tiles and summaries, a reset button on every option that differs from its default, every change applied live (no Apply buttons), keybind fields that only save keys Hyprland knows, and **Search settings** (Ctrl+F) across every option on every page, scored like DMS's (exact, plural, prefix, word start, squashed punctuation, spelling variants), jumping to the option and highlighting it. |
| Appearance / theme | ◐ | Done: `System / Auto / Dark / Light` mode switch, live desktop preview card, starter wallpapers, visual colour swatches, every colour editable, surface tint, panel opacity, border width/opacity, drop shadows, pill radius, workspace indicator style (`pill`/`underline`/`box`), font & scale, corner radius, DMS animation styles (`Standard`, `Directional`, `Depth`, `Fluid`, `Fade`), animation speed presets (`Off`, `Short`, `Medium`, `Long`, `Custom`), interface density (`Spacious`, `Comfortable`, `Compact`, `Dense`), dim background behind modals, reduce motion, icon theme, Material You colours from wallpaper via `matugen` (`-m smart` in Auto mode, CLS theme, Hyprland borders, optional GTK `cls-colors.css`). Missing: automatic time-based light/dark schedule. |
| Wallpaper | ◐ | Done: 4 bundled starter wallpapers, folder browser, thumbnails, per-monitor wallpapers, random/next/prev, automatic cycling timer, fit modes, other backends, and the dash's wallpaper browser (`SUPER + Y`). Missing: transitions. |
| Bar ("DankBar") | ✓ | Done: any number of bars on any edge and any monitors. Floating/full, size, margins, padding, opacity, border, auto-hide, exclusive zone, layer, widget style, font/icon scale, start/center/end widget lists, starter layouts popover. A drag-and-drop arranger would be nicer than the current chips. |
| Bar widgets | ◐ | Done: uniform flyout design + centered/start/end section alignment for all clickable widgets: launcher button, workspaces, clock (centered calendar flyout), window title, CPU & memory (live System Monitor flyout with per-core bars, top processes, and Process Monitor link), notifications bell (count, Do Not Disturb), control-center button, clipboard button, media (MPRIS: title, play/pause, previous/next, flyout), system tray (dbusmenu menus, attention state, hide passive or by id), volume (slider & output device flyout, scroll, mute, mixer), network (NetworkManager: wired, Wi-Fi signal and name, VPN, no internet; flyout with the Wi-Fi switch and nearby networks: scan, join with a password, disconnect, forget), bluetooth (BlueZ status, power toggle & paired/connected devices flyout), battery (UPower; warning/critical levels, power profile flyout), notepad button, system updates (checkupdates/dnf/apt/zypper + AUR via paru/yay + Flatpak; count, list flyout, "Update all" in your terminal, notification when more show up, ignore list), separator, spacer. Missing: weather, GPU, temperature, per-app volume, microphone mute. |
| Workspaces | ✓★ | Labels (numbers/dots), show empty, scroll to switch, wrap. **Per-monitor workspaces** are CLS only. |
| Window switcher (Alt-Tab) | ✓★ | MRU order; reaches windows behind floating ones, in group tabs, under fullscreen, on other workspaces/monitors; quick-tap flip; same-app cycling; scope; list/grid; never takes keyboard focus. Missing: live thumbnails. |
| Launcher ("Spotlight") | ◐ | Done: icons, list/grid, `micro`/`small`/`medium`/`large` sizes, 9 positions + relative trigger positioning (`open_from_trigger`) with DMS entrance animations, inline math calculator (`2+2`, `= sqrt(144)`), shell command runner (`> cmd`), quick CLS actions (`? query`), fuzzy search, usage sorting, history, launch prefix (e.g. `uwsm app --`), terminal apps. Missing: file search. ★ Can run as its own process to free memory when closed. |
| Keybinds | ◐ | Done: record, rebind, enable/disable, custom commands, duplicate warnings, taking over other binds, reset. Actions include launcher, settings, reload, wallpaper, dock, notifications, Do Not Disturb, clipboard, notepad, dash, control center, night light, power menu, process monitor, volume, brightness, and media. Invalid keys are skipped with a Hyprland notification. |
| Dock | ✓★ | Any number of docks on any edge and monitors, centered on the screen or the available area; pinned + running apps, per app or per window; dots/line/count indicators; never / auto-hide / intellihide plus a show-dock keybind; magnify on hover; drag to reorder or pin; middle-click new window or close; scroll to cycle windows; right-click window list, pin/unpin, close. ★ Clicking reaches hidden windows like Alt-Tab. Missing: trash item, window previews. |
| Notifications | ◐ | Done: notification daemon (spec 1.2: actions, body markup and links, images, progress values, replacement and stack tags, resident and transient), popups in six positions on the focused or a fixed monitor, hover to pause, click to open the app, middle-click to dismiss, right-click per-app menu, per-app rules (mute, hide from history, allow in DND, urgency override), per-urgency timeouts, ignore app timeouts, countdown bar, over fullscreen, privacy mode, merge repeats, history with count and age limits that survives restarts, Do Not Disturb with critical passthrough, test button. ★ Waits for another daemon instead of fighting it. Missing: grouping by app in the history, inline replies, sounds. |
| Control center | ✓ | Quick toggles (Wi-Fi, Bluetooth, Do Not Disturb, Power Profile, Keep Awake, Theme Mode, Night Light), volume + brightness sliders, mini media card, clickable CPU/RAM/Battery pills, inline two-click power menu (Lock, Suspend, Reboot, Power off). |
| Dash (`SUPER + Y`) | ◐ | Done: wallpaper page (paged thumbnail grid, search, keyboard, random, all monitors or one) and media page (album art, title/artist/album, seek bar, previous/play/next, shuffle, repeat, player switcher); opens on a chosen page, `cls ipc dash [verb] [page]`. Missing: the overview, weather, calendar and system cards (see below). |
| Notepad | ◐ | Done: slide-in panel from either side or a normal window; tabs of scratch notes saved as you type plus files from disk (open, save, save as); find; rename, close and switch tabs from the keyboard; recovery copy of unsaved file edits; reload on outside change with a conflict bar; monospace, size, wrap; import of DMS's notepad tabs. Missing: Markdown preview, line numbers, reordering tabs. |
| Lock screen | ✗ | |
| Polkit agent | ✗ | DMS answers authentication prompts; CLS doesn't yet, so it can't replace DMS without one. Deferred until CLS runs on a clean system where it can be tested end to end. See PLAN "Polkit agent". |
| Clipboard history (`SUPER + V`) | ◐ | Done: text and image history via `wlr-data-control`, search, pins (`Ctrl+P`), remove/clear, secret filtering (`x-kde-passwordManagerHint`), optional persistence in `~/.local/state/cls/clipboard`, keep-on-close, configurable panel size, bar widget, `cls ipc clipboard`. Missing: auto-clear timer, paste-on-select, `ext-data-control`, restoring all original MIME types. |
| Process list (`SUPER + M`) | ✓ | Standalone searchable/sortable CPU & Memory Process Monitor (`SUPER + M` / `cls ipc processes`) with two-click Terminate, plus live System Monitor flyout on CPU/RAM bar click. |
| Power menu | ✓ | Standalone configurable Power Menu (`SUPER + X` / `cls ipc power-menu`) with grid/list layout, 1–N & arrow keyboard navigation, and optional confirm; plus inline two-click power menu in Control Center. |
| Displays | ◐★ | Arrangement canvas with edge snapping and no overlaps, identify, resolution/refresh, scale (only whole-pixel values), rotation/flip, position, mirror, disable, VRR, 10-bit, colour gamut/HDR with SDR brightness and saturation, **display profiles that auto-switch on hotplug**. Changes apply live with a 15 s Keep / Revert banner (★), and settings of unplugged outputs are kept. Opt-in: off, your `hl.monitor` lines stay in charge. Missing: custom modes, ICC profiles, SDR transfer function. |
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
| Hyprland | ✓ | Blur rule, ignore-alpha, workspace bind modifier, connection status, opt-in window look & layout (gaps, rounding, border size, active/inactive opacity, blur size/passes/vibrancy, dwindle/master layout, resize on border), live `cls.lua` sync and Hyprland reload (no Apply button), blur rules for CLS surfaces and the settings window (with a no-blur rule when blur is off). |
| Presets | ◐ | Visual colour swatches and compact starter layouts popover. Missing: saving your own, import/export, backup before applying. |
| Window zones (FancyZones-style) | ✓★ | Six built-in layouts plus custom ones, per-monitor overrides, gaps, a numbered picker with spanning (drag or Shift), cycling, return to tiling, to-scale preview in Settings, and **modifier-assisted drag-to-snap** (`SUPER + Shift + Drag`). Opt in and choose your own shortcuts. Custom layouts drawn in an editor (split, resize, merge, undo). |
| Plugins | ✗ | Later: Lua scripting and plugins over IPC. |
| Greeter | ✓ | Native Rust + GTK4 `cls-greeter` on `greetd` + Hyprland blur, synced from CLS theme/wallpaper (`cls greeter sync` / `cls greeter preview`), session & user persistence, PAM challenges, and power actions. |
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
| `SUPER + Y` | wallpaper browser | ✓ dash, with a media page |
| `SUPER + SHIFT + N` | notepad | ✓ |
| `SUPER + TAB` | overview | ✗ |
| `SUPER + ALT + L` | lock | ✓ (`power.lock_command`, default `hyprlock`) |
| `ALT + TAB` | window switcher | ✓★ reaches hidden windows |
| Media / volume keys | OSD + change | ✓ change (step from the volume widget) + OSD |
| Brightness keys | OSD + change | ✓ change (5% step) + OSD |

## Still to port from DMS

Smaller DMS features that don't fit a row above. Pick one up and tick it off here.

| Feature | Notes |
|---|---|
| Dash overview card | DMS's first dash tab: clock, date, user, uptime, and small weather / media / system cards. |
| Weather | A bar widget and dash card. DMS uses Open-Meteo (no API key) with a city or automatic location; needs a units setting and a refresh interval. |
| Calendar events | Events in the clock flyout and the dash from `khal` or Evolution Data Server, as DMS does. |
| Notifications page in the dash | DMS can show the history inside the dash as well as in its own panel. |
| Colour picker | Pick a colour from the screen (`hyprpicker`) and keep a short history with hex/RGB/HSV copies. |
| Keybind cheatsheet | A modal listing the active binds by category, searchable; DMS reads them from the Hyprland config. |
| Hidden and enterprise Wi-Fi | The network flyout joins open, WEP, WPA and WPA3 networks it can see. DMS's password dialog also joins hidden networks by name and 802.1X networks (user name, EAP method), and DMS is a NetworkManager secret agent, so it answers when NetworkManager asks for a password. |
| Bluetooth pairing | Scan, pair and trust new devices from the Bluetooth flyout, with PIN/passkey confirmation through a BlueZ agent. |
| Workspace names | Rename a workspace from the bar (right-click) and show the name instead of the number. |
| QR codes | DMS shows a QR code to share a saved Wi-Fi network, and has a QR generator for any text. |
| Desktop widgets | DMS can pin clock, system and media cards to the desktop layer. |
| Screen time | DMS's dash Wellbeing tab: time per app per day and week, from focus events, with optional app limits. Low priority. |
| Lyrics | DMS's media page shows synced lyrics for the current track. |
| Overview (`SUPER + TAB`) | All workspaces with their windows at a glance; DMS draws its own for Hyprland. |
| Same leak in other panels | Not a DMS feature. The process monitor leaked about 1.3 MB per open because its refresh closure held its widgets and the search box's handler held the closure (fixed 2026-12-08). `control_center.rs` and `widgets/system.rs` (the CPU/RAM flyout) build the same kind of shared refresh closure: check them with the same open/close RSS test. |
| First-open memory | Not a DMS feature. The process monitor's first ten opens still add about 16 MB before RSS levels off; find out whether that is GSK textures, glyph caches or malloc arenas, and whether `memory::trim_later` can give it back. |
| Flyouts taller than the screen | Not a DMS feature. The network flyout with its Wi-Fi list ran past the bottom of a 540 px-high test screen. Flyouts should cap their height to the monitor's work area and scroll. |
| Wi-Fi in the control center | DMS's network tile opens a detail page with the network list. CLS's Wi-Fi tile only toggles Wi-Fi; it could open the same list as the network flyout (`widgets/wifi_list.rs`). |
| See-through GTK apps | GTK apps paint solid backgrounds, and GTK 4.24 only asks Hyprland for blur when its CSS has `backdrop-filter` (an opacity window rule doesn't help). An option in CLS's GTK colour file (`cls-colors.css`) could give libadwaita apps a translucent window background plus `backdrop-filter: blur()`, with solid popovers, the way the CLS settings window does it. |
| Wi-Fi joins on real hardware | The Wi-Fi list was tested against a fake NetworkManager, and read-only against a real one without a Wi-Fi adapter. Joining, wrong passwords and Forget still need a test on a computer with Wi-Fi. |

## Things CLS does differently on purpose

- **Separate processes.** Settings, and the launcher if you want, run only while open,
  so the always-running shell stays around 12 MB.
- **No Hyprland plugin.** Per-monitor workspaces are plain workspace rules plus Lua binds,
  so a Hyprland update can't break them.
- **Never edits `hyprland.lua`.** CLS writes its own `cls.lua`, and you paste a short
  loader yourself.
