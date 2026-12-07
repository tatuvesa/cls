# CLS Setup Wizard (`cls-settings --setup`)

Design specification for the first-run onboarding and post-update migration wizard.

## Goals

- Guide new users through a working desktop in under 60 seconds without editing files by hand.
- Show a live preview of their wallpaper, bar, theme mode, and accent colours as they choose.
- Let users pick their default apps (terminal, browser, file manager, text editor, media viewers) using the existing GIO/MIME helpers in `crates/cls-settings/src/apps.rs`.
- Never silently overwrite user files (`hyprland.lua`, `mimeapps.list`, `~/.config/matugen`); always show what will change and apply only on confirmation.

## Entry Points

1. **First run:** When `cls run` starts and `~/.config/cls/config.toml` does not exist, it writes defaults (or holds in-memory defaults) and spawns `cls-settings --setup` (unless `--no-setup` is passed).
2. **Manual re-run:** Users can launch `cls-settings --setup` at any time or click **Run setup wizard…** on **Settings → About**.
3. **Post-update mode (`cls-settings --whats-new`):** When `config.toml` has `version < CONFIG_VERSION` (or a new minor milestone flag in `$XDG_STATE_HOME/cls/seen-version`), `cls-settings` opens a focused **What's new** sheet offering opt-in checkboxes for newly added widgets/keybinds without touching existing choices.

## Wizard Flow (6 Steps)

Implemented as an `adw::NavigationView` / `gtk::Stack` inside a dedicated `820 × 620` `adw::ApplicationWindow` (responsive down to `360 px` wide), respecting `theme_mode::apply_adw_color_scheme`.

### Step 1: Welcome & System Check
- **Environment readiness:** Checks and displays status pills for:
  - Hyprland 0.55+ (Lua config support & live IPC)
  - `matugen` (optional — enables wallpaper colour extraction & `Auto` smart mode)
  - `power-profiles-daemon` / `tuned-ppd`, `NetworkManager`, `PipeWire`, `UPower`
  - Notification daemon conflict check (e.g. if `mako`, `dunst`, or `DMS` is currently owning `org.freedesktop.Notifications`)
- **Import from DMS (optional):** If `~/.config/DankMaterialShell/` exists, offers checkboxes to import:
  - Pinned dock apps
  - Wallpaper folder / current wallpaper
  - Bar widget order

### Step 2: Look, Wallpaper & Theme Mode
- **Live desktop preview card** (reusing the Cairo preview from `appearance.rs`) at the top of the step.
- **Starter wallpaper picker:** Thumbnails of the bundled wallpapers (`night-peaks.jpg`, `misty-forest.jpg`, `alpine-clouds.jpg`, `summer-fields.jpg`) plus a **Choose folder / file…** button.
- **Theme mode selector:** `System` | `Auto (from wallpaper)` | `Dark` | `Light` segmented control.
- **Matugen toggle:** Enable/disable wallpaper-derived Material You colours (when `matugen` is installed), plus fallback accent swatches and corner radius / panel opacity / drop shadow quick toggles.

### Step 3: Bar Layout & Dock
- **Visual layout cards** (drawn to scale, not plain dropdowns):
  - **Top floating bar** (default)
  - **DMS-style pills bar**
  - **Top bar + bottom dock** (adds default pinned browser, file manager, terminal)
  - **Vertical left bar**
  - **Minimal**
- **Optional toggles:** Per-monitor workspaces (`workspaces.per_monitor`), Control Center button in bar, Night Light quick-enable.

### Step 4: Default Applications
- Reuses `crates/cls-settings/src/apps.rs` (`AppInfo::all_for_type`, `xdg-terminals.list`, `mimeapps.list`) to let the user pick:
  - **Terminal** (written to `xdg-terminals.list` and `launcher.terminal`)
  - **Web browser** (`x-scheme-handler/https`)
  - **File manager** (`inode/directory`)
  - **Text editor** (`text/plain`)
  - **Image viewer**, **Video player**, **PDF reader**
- Shows currently detected defaults pre-selected; writes `mimeapps.list` and `xdg-terminals.list` only when the user clicks **Finish** (or **Apply**).

### Step 5: Keybinds & Hyprland Integration
- **Keybind style:**
  - Toggle: **Replace conflicting binds (e.g. DMS)** (`hyprland.replace_binds`)
  - Preview of core binds (`SUPER + Space` launcher, `SUPER + ,` settings, `SUPER + V` clipboard, `SUPER + N` notifications, `ALT + Tab` switcher, media/volume/brightness keys)
  - Optional: enable **Window zones** + **Drag-to-snap (`SUPER + Shift + Drag`)**
- **Hyprland loader (`cls.lua`):**
  - Displays the exact 4-line `pcall(dofile, ...)` loader snippet (`cls_hypr::lua::LOADER`).
  - **Copy snippet** button + **Generate `cls.lua` & reload Hyprland** button + live check (`repl return _G.cls ~= nil`) showing whether Hyprland has loaded `cls.lua`.

### Step 6: Summary & Finish
- Summarizes chosen wallpaper, theme mode, bar/dock layout, default apps, and Hyprland loader status.
- **Finish** saves `config.toml`, writes `cls.lua`, applies default apps if modified, triggers `cls ipc reload` / `cls ipc theme matugen`, and optionally opens full **CLS Settings**.

## Post-Update "What's New" Flow
- Tracks `last_seen_version` in `$XDG_STATE_HOME/cls/setup-state.toml`.
- On version bump, lists newly introduced opt-in features (e.g. `Control Center`, `Night Light`, `Zone Drag-to-Snap`, `Matugen Auto mode`) with one-click **Enable** switches, leaving all existing user settings intact.
