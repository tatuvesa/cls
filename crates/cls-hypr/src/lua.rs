//! Generates `~/.config/cls/hypr/cls.lua`, the one file a user loads from `hyprland.lua`
//! (see `LOADER` for the line to add).
//!
//! It contains the blur layer rule, the per-monitor workspace rules and binds, the CLS
//! keybinds (launcher, settings, ...), and a small
//! `cls` table with helpers (`cls.focus(n)`, `cls.move(n)`, `cls.move_silent(n)`) that users
//! can bind themselves. The workspace binds are plain Lua functions, so a key press does
//! not spawn a process.

use std::collections::HashSet;

use cls_config::{Config, NAMESPACE_PREFIX, WallpaperBackend, normalize_keys};

use crate::lua_string;

/// The snippet users add to `hyprland.lua`. `pcall` keeps Hyprland's config working even
/// when the file is missing (e.g. before the first `cls gen`), and shows why instead. The
/// path follows `$XDG_CONFIG_HOME` the same way `cls_config::config_dir` does.
pub const LOADER: &str = r#"-- CLS (Coasting Larp Shell)
local cls_dir = os.getenv("XDG_CONFIG_HOME")
if not cls_dir or cls_dir == "" then cls_dir = os.getenv("HOME") .. "/.config" end
local cls_ok, cls_err = pcall(dofile, cls_dir .. "/cls/hypr/cls.lua")
if not cls_ok then
	hl.notification.create({ text = "CLS: " .. tostring(cls_err) .. " (run `cls gen`)", timeout = 8000 })
end
"#;

/// Layer-shell namespaces (after `cls-`) Hyprland blurs behind: everything CLS draws except
/// the wallpaper, the click-catcher behind panels and space reservations.
pub const BLURRED: &str = "bar|dock|launcher|switcher|overview|popup|notepad|dash|processes|power-menu|power-transition|zones|identify";

/// The settings and setup windows' Wayland app ids, as a Hyprland class regex.
pub const SETTINGS_CLASS: &str = r"^dev\.cls\.(Settings|Setup)$";

/// What a keybind action runs. `cls` is the command that starts the CLS binary.
pub fn keybind_command(action: &str, cls: &str) -> Option<String> {
    if let Some(cmd) = action.strip_prefix("exec:") {
        return Some(cmd.trim().to_owned()).filter(|c| !c.is_empty());
    }
    let sub = match action {
        "launcher" => "ipc launcher toggle",
        "overview" => "ipc overview toggle",
        "settings" => "settings",
        "reload" => "ipc reload",
        "wallpaper-next" => "wallpaper next",
        "dock" => "ipc dock toggle",
        "notifications" => "ipc notifications toggle",
        "dnd" => "ipc notifications dnd",
        "clipboard" => "ipc clipboard toggle",
        "control-center" => "ipc control-center toggle",
        "night-light" => "ipc night-light toggle",
        "mode-low-power" => "ipc mode toggle-low-power",
        "mode-gaming" => "ipc mode toggle-gaming",
        "mode-normal" => "ipc mode normal",
        "power-menu" => "ipc power-menu toggle",
        "processes" => "ipc processes toggle",
        "notepad" => "ipc notepad toggle",
        "dash" => "ipc dash toggle",
        "volume-up" => "ipc audio up",
        "volume-down" => "ipc audio down",
        "volume-mute" => "ipc audio mute",
        "brightness-up" => "ipc brightness up",
        "brightness-down" => "ipc brightness down",
        "media-play-pause" => "ipc media play-pause",
        "media-next" => "ipc media next",
        "media-previous" => "ipc media previous",
        "touchpad-toggle" => "ipc touchpad toggle",
        "touchpad-on" => "ipc touchpad on",
        "touchpad-off" => "ipc touchpad off",
        _ => return None,
    };
    Some(format!("{cls} {sub}"))
}

/// Extra Hyprland bind options for an action: media keys also work on the lock screen,
/// and volume/brightness keys repeat while held.
pub fn keybind_options(action: &str) -> &'static str {
    match action {
        "volume-up" | "volume-down" | "brightness-up" | "brightness-down" => ", locked = true, repeating = true",
        "volume-mute" | "mic-mute" | "media-play-pause" | "media-next" | "media-previous"
        | "touchpad-toggle" | "touchpad-on" | "touchpad-off" => ", locked = true",
        _ => "",
    }
}

/// Lua dispatcher expression for a keybind action. Window-management actions emit native
/// `hl.dsp.*` dispatchers (zero process spawn); shell and desktop actions emit `hl.dsp.exec_cmd(...)`.
pub fn keybind_dispatcher(action: &str, cls: &str, config: &Config) -> Option<String> {
    let native = match action {
        "window-close" => Some("hl.dsp.window.close()"),
        "window-float" => Some(r#"hl.dsp.window.float({ action = "toggle" })"#),
        "window-fullscreen" => Some(r#"hl.dsp.window.fullscreen({ action = "toggle", mode = "fullscreen" })"#),
        "window-maximize" => Some(r#"hl.dsp.window.fullscreen({ action = "toggle", mode = "maximized" })"#),
        "window-pin" => Some(r#"hl.dsp.window.pin({ action = "toggle" })"#),
        "window-pseudo" => Some("hl.dsp.window.pseudo()"),
        "window-split" => Some(r#"hl.dsp.layout("togglesplit")"#),
        _ => None,
    };
    if let Some(expr) = native {
        return Some(expr.to_owned());
    }
    let cmd = match action {
        "terminal" => {
            let configured = config.launcher.terminal.split_whitespace().next().unwrap_or("");
            if !configured.is_empty() {
                configured.to_owned()
            } else {
                r#"sh -c 'for t in xdg-terminal-exec ghostty kitty foot alacritty wezterm konsole gnome-terminal xterm; do command -v "$t" >/dev/null 2>&1 && exec "$t"; done'"#.to_owned()
            }
        }
        "file-manager" => {
            r#"sh -c 'xdg-open "$HOME" || for f in nautilus thunar dolphin pcmanfm nemo; do command -v "$f" >/dev/null 2>&1 && exec "$f" "$HOME"; done'"#.to_owned()
        }
        "lock" => {
            let configured = config.power.lock_command.trim();
            if !configured.is_empty() {
                configured.to_owned()
            } else {
                r#"sh -c 'for l in hyprlock swaylock gtklock; do command -v "$l" >/dev/null 2>&1 && exec "$l"; done'"#.to_owned()
            }
        }
        "screenshot-region" => format!("{cls} screenshot region"),
        "screenshot-full" => format!("{cls} screenshot full"),
        "mic-mute" => format!("{cls} ipc audio mic-mute"),
        _ => keybind_command(action, cls)?,
    };
    Some(format!("hl.dsp.exec_cmd({})", lua_string(&cmd)))
}

/// Quote a path for the shell Hyprland runs `exec_cmd` with, when needed.
pub fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+:@%".contains(c)) {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// Render the Lua fragment for `config`. `cls_command` is how Hyprland should start CLS
/// (usually the absolute path of the binary).
pub fn generate(config: &Config, cls_command: &str) -> String {
    let ws = &config.workspaces;
    let hypr = &config.hyprland;
    let count = ws.count.max(1);
    let block = ws.block_size.max(count + 1);
    let order = ws.monitor_order.iter().map(|m| lua_string(m)).collect::<Vec<_>>().join(", ");

    let mut out = String::new();
    out.push_str(&format!(
        r#"-- Generated by CLS (Coasting Larp Shell) v{version}.
-- Do not edit: the shell rewrites this file (and reloads Hyprland) whenever
-- ~/.config/cls/config.toml changes, so change that instead.
--
-- hyprland.lua loads it with the lines `cls gen` prints. After loading, the global `cls`
-- table is available to your own binds, e.g. cls.focus(2).

local cls = {{
	per_monitor = {per_monitor},
	count = {count},
	block = {block},
	order = {{ {order} }},
	follow = {follow},
	-- Remove other binds on a key before CLS binds it (e.g. DMS's SUPER + space).
	replace = {replace},
}}

-- hl.bind, but first drop whatever else is bound to the same keys when cls.replace is set.
-- Load cls.lua after your other binds (DMS's included) so CLS wins. Keys Hyprland doesn't
-- know only skip their own bind; they're listed in one notification at the end.
cls.bad_keys = {{}}
function cls.bind(keys, action, opts)
	if cls.replace then
		pcall(hl.unbind, keys)
	end
	if not pcall(hl.bind, keys, action, opts) then
		cls.bad_keys[#cls.bad_keys + 1] = keys
	end
end

-- Monitor order: the configured order first, then every other known output in connection
-- order (monitor id), so a newly plugged monitor never renumbers the others.
-- Must match cls_hypr::workspaces::monitor_order in Rust.
function cls.monitor_names()
	local names, seen, rest = {{}}, {{}}, {{}}
	for _, n in ipairs(cls.order) do
		if not seen[n] then
			names[#names + 1] = n
			seen[n] = true
		end
	end
	for _, m in ipairs(hl.get_monitors({{ all = true }}) or {{}}) do
		if m.name and not seen[m.name] then
			rest[#rest + 1] = m
			seen[m.name] = true
		end
	end
	table.sort(rest, function(a, b) return (a.id or 0) < (b.id or 0) end)
	for _, m in ipairs(rest) do
		names[#names + 1] = m.name
	end
	return names
end

-- First workspace id of a monitor's block, minus one.
function cls.offset(name)
	if not cls.per_monitor then
		return 0
	end
	for i, n in ipairs(cls.monitor_names()) do
		if n == name then
			return (i - 1) * cls.block
		end
	end
	return 0
end

-- Hyprland workspace id for local workspace n on the focused monitor.
function cls.workspace(n)
	local m = hl.get_active_monitor()
	return tostring(cls.offset(m and m.name or "") + n)
end

-- Go to workspace n of the focused monitor. Never jumps to another monitor.
function cls.focus(n)
	hl.dispatch(hl.dsp.focus({{ workspace = cls.workspace(n), on_current_monitor = cls.per_monitor }}))
end

-- Move the focused window to workspace n of the focused monitor.
function cls.move(n, follow)
	if follow == nil then
		follow = cls.follow
	end
	hl.dispatch(hl.dsp.window.move({{ workspace = cls.workspace(n), follow = follow }}))
end

function cls.move_silent(n)
	cls.move(n, false)
end
"#,
        version = env!("CARGO_PKG_VERSION"),
        per_monitor = ws.per_monitor,
        follow = ws.move_follows,
        replace = hypr.replace_binds,
    ));

    if config.displays.managed {
        out.push_str("\n-- Displays (Settings → Displays). The first line covers outputs without their own.\n");
        out.push_str(crate::displays::FALLBACK);
        out.push('\n');
        for (name, output) in &config.displays.outputs {
            out.push_str(&crate::displays::spec(name, output));
            out.push('\n');
        }
    }

    if hypr.blur {
        out.push_str(&format!(
            r#"
-- Blur behind every CLS surface (bars, docks, popups, panels) and translucent windows.
hl.layer_rule({{ name = "cls-blur", match = {{ namespace = {ns} }}, blur = true, ignore_alpha = {alpha} }})
"#,
            ns = lua_string(&format!("^{NAMESPACE_PREFIX}-({BLURRED})")),
            alpha = hypr.ignore_alpha.clamp(0.0, 1.0),
        ));
        if !hypr.manage_look {
            out.push_str("hl.config({ decoration = { blur = { enabled = true, ignore_opacity = true, popups = true } } })\n");
        }
    } else {
        out.push_str(&format!(
            r#"
-- Blur behind CLS is off, for the settings window too.
pcall(hl.window_rule, {{ name = "cls-settings-no-blur", match = {{ class = {class} }}, no_blur = true }})
"#,
            class = lua_string(SETTINGS_CLASS),
        ));
    }

    out.push_str(
        r#"
-- Always float and center the first-time CLS Setup Wizard window.
pcall(hl.window_rule, { name = "cls-setup-float", match = { class = "^dev\\.cls\\.Setup$" }, float = true, center = true })
"#,
    );

    if ws.per_monitor {
        out.push_str(
            r#"
-- Pin every monitor's block of workspaces to that monitor. Local workspace 1 is the default.
-- At config load Hyprland may not have any monitors yet, so this runs again on hotplug.
cls.ruled = {}
function cls.apply_rules()
	for i, name in ipairs(cls.monitor_names()) do
		local base = (i - 1) * cls.block
		if cls.ruled[name] ~= base then
			cls.ruled[name] = base
			for n = 1, cls.count do
				hl.workspace_rule({ workspace = tostring(base + n), monitor = name, default = (n == 1) })
			end
		end
	end
end

-- A monitor that appears is given whatever workspace was free (often a low id that
-- belongs to another monitor). Move it onto its own workspace 1, keeping focus where it was.
function cls.adopt_monitor(m)
	cls.apply_rules()
	if not (m and m.name and m.active_workspace and m.active_workspace.id) then
		return
	end
	local base, id = cls.offset(m.name), m.active_workspace.id
	if id > base and id <= base + cls.count then
		return
	end
	local focused = hl.get_active_monitor()
	hl.dispatch(hl.dsp.focus({ monitor = m.name }))
	hl.dispatch(hl.dsp.focus({ workspace = tostring(base + 1), on_current_monitor = true }))
	if focused and focused.name ~= m.name then
		hl.dispatch(hl.dsp.focus({ monitor = focused.name }))
	end
end

cls.apply_rules()
hl.on("monitor.added", cls.adopt_monitor)
hl.on("hyprland.start", function()
	for _, m in ipairs(hl.get_monitors() or {}) do
		cls.adopt_monitor(m)
	end
end)
"#,
        );
    }

    // Track every normalized key combination CLS binds so sections never overlap each other.
    // Priority order: explicit [[keybinds]] > workspace binds > switcher > zones.
    let mut used_keys: HashSet<String> = HashSet::new();

    if hypr.replace_binds {
        let m = hypr.modifier.trim();
        out.push_str(&format!(
            r#"
-- Clear stale Hyprland default binds that CLS replaces indirectly (e.g. hyprlauncher on {m} + R,
-- orphaned scratchpad on {m} + S). Any explicit CLS [[keybinds]] on these keys below still win.
if cls.replace then
	pcall(hl.unbind, {r_key})
	pcall(hl.unbind, {s_key})
end
"#,
            m = m,
            r_key = lua_string(&format!("{m} + R")),
            s_key = lua_string(&format!("{m} + S")),
        ));
    }

    let binds: Vec<String> = config
        .keybinds
        .iter()
        .filter(|b| b.enabled && !b.keys.trim().is_empty())
        .filter_map(|b| {
            let keys = b.keys.trim();
            let norm = normalize_keys(keys);
            if norm.is_empty() || !used_keys.insert(norm) {
                return None;
            }
            let dsp = keybind_dispatcher(&b.action, cls_command, config)?;
            Some(format!(
                "cls.bind({}, {}, {{ description = {}{} }})",
                lua_string(keys),
                dsp,
                lua_string(&format!("CLS: {}", b.action)),
                keybind_options(&b.action),
            ))
        })
        .collect();
    if !binds.is_empty() {
        out.push_str("\n-- CLS keybinds (edit them in `cls settings` or [[keybinds]] in config.toml).\n");
        for line in binds {
            out.push_str(&line);
            out.push('\n');
        }
    }

    if hypr.workspace_binds {
        let m = hypr.modifier.trim();
        let digits = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
        let active_count = (count as usize).min(digits.len());
        let mut ws_lines = Vec::new();
        for (idx, digit) in digits.iter().enumerate() {
            let n = idx + 1;
            let focus_keys = format!("{m} + {digit}");
            let move_keys = format!("{m} + SHIFT + {digit}");
            if n <= active_count {
                if used_keys.insert(normalize_keys(&focus_keys)) {
                    ws_lines.push(format!(
                        "cls.bind({}, function() cls.focus({n}) end, {{ description = \"CLS: workspace {n}\" }})",
                        lua_string(&focus_keys),
                    ));
                }
                if used_keys.insert(normalize_keys(&move_keys)) {
                    ws_lines.push(format!(
                        "cls.bind({}, function() cls.move({n}) end, {{ description = \"CLS: move window to workspace {n}\" }})",
                        lua_string(&move_keys),
                    ));
                }
            } else if hypr.replace_binds {
                // Unbind unused digits (e.g. SUPER + 0 when count = 9) so Hyprland's default
                // global workspace 10 bind never leaks into per-monitor workspaces.
                if !used_keys.contains(&normalize_keys(&focus_keys)) {
                    ws_lines.push(format!("pcall(hl.unbind, {})", lua_string(&focus_keys)));
                }
                if !used_keys.contains(&normalize_keys(&move_keys)) {
                    ws_lines.push(format!("pcall(hl.unbind, {})", lua_string(&move_keys)));
                }
            }
        }
        let next_ws = if ws.per_monitor { "m+1" } else { "e+1" };
        let prev_ws = if ws.per_monitor { "m-1" } else { "e-1" };
        let scroll_down = format!("{m} + mouse_down");
        let scroll_up = format!("{m} + mouse_up");
        if used_keys.insert(normalize_keys(&scroll_down)) {
            ws_lines.push(format!(
                "cls.bind({}, hl.dsp.focus({{ workspace = \"{next_ws}\" }}), {{ description = \"CLS: next workspace\" }})",
                lua_string(&scroll_down),
            ));
        }
        if used_keys.insert(normalize_keys(&scroll_up)) {
            ws_lines.push(format!(
                "cls.bind({}, hl.dsp.focus({{ workspace = \"{prev_ws}\" }}), {{ description = \"CLS: previous workspace\" }})",
                lua_string(&scroll_up),
            ));
        }
        if !ws_lines.is_empty() {
            out.push_str(&format!(
                "\n-- Workspace binds: {m} + N goes to workspace N of the focused monitor,\n-- {m} + SHIFT + N moves the focused window there.\n"
            ));
            for line in ws_lines {
                out.push_str(&line);
                out.push('\n');
            }
        }
    }

    if config.switcher.enabled {
        let block = switcher(&config.switcher, &mut used_keys);
        if !block.is_empty() {
            out.push_str(&block);
        }
    }

    for (action, keys) in config.zone_binds(&mut Vec::new()) {
        out.push_str(&format!(
            "\ncls.bind({}, hl.dsp.event(\"cls:zones {action}\"), {{ description = \"CLS: zones {action}\" }})\n",
            lua_string(keys),
        ));
    }

    if config.zones.enabled && config.zones.drag_snap {
        out.push_str(&zone_drag_block(&config.zones));
    }

    out.push_str(&window_rules(&config.window_rules));

    if config.input.managed {
        out.push_str(&input_block(&config.input));
    }

    if config.hyprland.manage_look {
        out.push_str(&look_block(&config.hyprland));
    }

    if config.hyprland.manage_animations {
        out.push_str(&animations_block(config));
    }

    let bg_color = if config.wallpaper.backend == WallpaperBackend::None {
        Some("rgb(000000)".to_owned())
    } else {
        hypr_rgb(&config.wallpaper.background).or_else(|| Some("rgb(000000)".to_owned()))
    };
    let bg_line = bg_color
        .map(|c| format!("\n\t\tbackground_color = {},", lua_string(&c)))
        .unwrap_or_default();
    out.push_str(&format!(
        "\n-- Suppress Hyprland's default mascot wallpaper/splash and set true black background behind disabled wallpapers.\n\
         hl.config({{\n\
         \tmisc = {{\n\
         \t\tdisable_hyprland_logo = true,\n\
         \t\tdisable_splash_rendering = true,\n\
         \t\tforce_default_wallpaper = 0,{bg_line}\n\
         \t}},\n\
         }})\n"
    ));

    let custom_borders = !config.theme.colors.hypr_active_border.trim().is_empty()
        || !config.theme.colors.hypr_inactive_border.trim().is_empty();
    if (config.matugen.enabled && config.matugen.hyprland_borders) || custom_borders {
        // Load dynamic border colours from the state directory at Hyprland startup so
        // automatic wallpaper rotation never rewrites cls.lua or triggers Hyprland's inotify
        // auto-reload ("Config reloaded" banner). Live updates are pushed via `cls_hypr::eval`.
        out.push_str(
            "\n-- CLS dynamic border colours (loaded from state dir so wallpaper changes never reload Hyprland)\n\
             pcall(dofile, (os.getenv(\"XDG_STATE_HOME\") or ((os.getenv(\"HOME\") or \"\") .. \"/.local/state\")) .. \"/cls/matugen-borders.lua\")\n",
        );
    }

    out.push_str(
        r#"
-- Ensure a polkit authentication agent is running (idempotent across reloads).
if hl.exec_cmd then
	hl.exec_cmd("pgrep -u \"$USER\" -f '^(/usr/|/lib|[^ ]*/)?(polkit.*agent|hyprpolkitagent|lxqt-policykit-agent|xfce-polkit|mate-polkit)' >/dev/null 2>&1 || for a in /usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1 /usr/libexec/polkit-gnome-authentication-agent-1 /usr/lib/policykit-1-gnome/polkit-gnome-authentication-agent-1 /usr/lib/hyprpolkitagent/hyprpolkitagent; do [ -x \"$a\" ] && exec \"$a\"; done")
end

if #cls.bad_keys > 0 then
	hl.notification.create({ text = "CLS: Hyprland doesn't know the keys " .. table.concat(cls.bad_keys, ", ") .. ", so those binds are skipped", timeout = 8000 })
end
"#,
    );
    // Global, so `hyprctl eval 'cls.focus(2)'` and user binds in other files can use it.
    out.push_str("\n_G.cls = cls\nreturn cls\n");
    out
}

fn hypr_rgb(color: &str) -> Option<String> {
    let c = color.trim();
    if let Some(hex) = c.strip_prefix('#') {
        if hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Some(format!("rgb({hex})"));
        }
        if hex.len() == 8 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Some(format!("rgba({hex})"));
        }
    }
    if c.starts_with("rgb(") || c.starts_with("rgba(") {
        return Some(c.to_owned());
    }
    None
}

const BORDERS_BEGIN: &str = "-- CLS matugen border colours\n";
const BORDERS_END: &str = "-- CLS matugen border colours end\n";

/// The Matugen / custom border-colour `hl.config(...)` snippet for the active config (or empty when disabled).
pub fn current_border_colors_lua(config: &Config) -> String {
    let custom_active = config.theme.colors.hypr_active_border.trim();
    let custom_inactive = config.theme.colors.hypr_inactive_border.trim();
    let has_custom = !custom_active.is_empty() || !custom_inactive.is_empty();
    if !(config.matugen.enabled && config.matugen.hyprland_borders) && !has_custom {
        return String::new();
    }
    let cached = if config.matugen.enabled { cls_config::ThemeColors::load_cached() } else { None };
    let (base_primary, base_outline, urgent) = match cached.as_ref() {
        Some(c) => (c.primary.as_str(), c.outline.as_str(), c.urgent.as_str()),
        None => (config.theme.primary.as_str(), config.theme.outline.as_str(), config.theme.urgent.as_str()),
    };
    let primary = if custom_active.is_empty() { base_primary } else { custom_active };
    let outline = if custom_inactive.is_empty() { base_outline } else { custom_inactive };
    border_colors_lua(primary, outline, urgent)
}

/// Remove the Matugen border-colour block from a generated `cls.lua` so callers can tell
/// whether *only* the dynamic wallpaper border colours changed (which can be applied live
/// via `repl` without triggering Hyprland's "Config reloaded" banner).
pub fn strip_border_colors(lua: &str) -> String {
    let Some(start) = lua.find(BORDERS_BEGIN) else {
        return lua.to_owned();
    };
    if let Some(rel_end) = lua[start..].find(BORDERS_END) {
        let end = start + rel_end + BORDERS_END.len();
        let mut out = String::with_capacity(lua.len() - (end - start));
        out.push_str(&lua[..start]);
        out.push_str(&lua[end..]);
        return out;
    }
    // Backwards-compatible fallback for older cls.lua files written before the end marker existed.
    if let Some(rel_end) = lua[start..].find("})\n") {
        let end = start + rel_end + 3;
        let mut out = String::with_capacity(lua.len() - (end - start));
        out.push_str(&lua[..start]);
        out.push_str(&lua[end..]);
        return out;
    }
    lua.to_owned()
}

/// Hyprland 0.57 `hl.config` snippet that sets active/inactive window and group border colours.
pub fn border_colors_lua(primary: &str, outline: &str, urgent: &str) -> String {
    let Some(active) = hypr_rgb(primary) else { return String::new() };
    let inactive = hypr_rgb(outline).unwrap_or_else(|| "rgb(717675)".into());
    let locked = hypr_rgb(urgent).unwrap_or_else(|| "rgb(ffb4ab)".into());
    format!(
        r#"-- CLS matugen border colours
hl.config({{
	general = {{
		col = {{
			active_border = {active},
			inactive_border = {inactive},
		}},
	}},
	group = {{
		col = {{
			border_active = {active},
			border_inactive = {inactive},
			border_locked_active = {locked},
			border_locked_inactive = {inactive},
		}},
		groupbar = {{
			col = {{
				active = {active},
				inactive = {inactive},
				locked_active = {locked},
				locked_inactive = {inactive},
			}},
		}},
	}},
}})
-- CLS matugen border colours end
"#,
        active = lua_string(&active),
        inactive = lua_string(&inactive),
        locked = lua_string(&locked),
    )
}

fn animations_block(config: &Config) -> String {
    let h = &config.hyprland;
    let speed = h.workspace_animation_speed.clamp(1.0, 12.0);
    let out_speed = (speed * 0.88).max(1.0);
    let style = if config.theme.reduce_motion {
        cls_config::WorkspaceAnimation::None
    } else {
        h.workspace_animation
    };

    if style == cls_config::WorkspaceAnimation::None {
        return r#"
-- CLS workspace switching animations (disabled)
if hl.animation then
	hl.animation({ leaf = "workspaces", enabled = false })
	hl.animation({ leaf = "workspacesIn", enabled = false })
	hl.animation({ leaf = "workspacesOut", enabled = false })
	hl.animation({ leaf = "specialWorkspace", enabled = false })
	hl.animation({ leaf = "specialWorkspaceIn", enabled = false })
	hl.animation({ leaf = "specialWorkspaceOut", enabled = false })
end
"#
        .into();
    }

    let (curve_def, curve_arg, ws_style) = match style {
        cls_config::WorkspaceAnimation::SlideFadeSpring => (
            r#"hl.curve("clsWsSpring", { type = "spring", mass = 1.0, stiffness = 250, damping = 21 })"#,
            r#"spring = "clsWsSpring""#,
            "slidefade 18%",
        ),
        cls_config::WorkspaceAnimation::OvershootSlide => (
            r#"hl.curve("clsWsOvershoot", { type = "bezier", points = { {0.05, 0.90}, {0.10, 1.05} } })"#,
            r#"bezier = "clsWsOvershoot""#,
            "slide",
        ),
        cls_config::WorkspaceAnimation::FluidSlide => (
            r#"hl.curve("clsWsFluid", { type = "bezier", points = { {0.16, 1.00}, {0.30, 1.00} } })"#,
            r#"bezier = "clsWsFluid""#,
            "slide",
        ),
        cls_config::WorkspaceAnimation::DepthSlide => (
            r#"hl.curve("clsWsDepth", { type = "bezier", points = { {0.22, 1.00}, {0.36, 1.00} } })"#,
            r#"bezier = "clsWsDepth""#,
            "slidefade 24%",
        ),
        cls_config::WorkspaceAnimation::VerticalSlide => (
            r#"hl.curve("clsWsVertSpring", { type = "spring", mass = 1.0, stiffness = 250, damping = 21 })"#,
            r#"spring = "clsWsVertSpring""#,
            "slidefadevert 18%",
        ),
        cls_config::WorkspaceAnimation::Fade => (
            r#"hl.curve("clsWsFade", { type = "bezier", points = { {0.23, 1.00}, {0.32, 1.00} } })"#,
            r#"bezier = "clsWsFade""#,
            "fade",
        ),
        cls_config::WorkspaceAnimation::None => unreachable!(),
    };

    format!(
        r#"
-- CLS workspace switching animations
if hl.curve and hl.animation then
	hl.config({{ animations = {{ enabled = true }} }})
	{curve_def}
	hl.curve("clsSpecialSpring", {{ type = "spring", mass = 1.0, stiffness = 280, damping = 24 }})
	hl.animation({{ leaf = "workspaces",          enabled = true, speed = {speed:.2}, {curve_arg}, style = "{ws_style}" }})
	hl.animation({{ leaf = "workspacesIn",        enabled = true, speed = {speed:.2}, {curve_arg}, style = "{ws_style}" }})
	hl.animation({{ leaf = "workspacesOut",       enabled = true, speed = {out_speed:.2}, {curve_arg}, style = "{ws_style}" }})
	hl.animation({{ leaf = "specialWorkspace",    enabled = true, speed = {speed:.2}, spring = "clsSpecialSpring", style = "slidefadevert 15%" }})
	hl.animation({{ leaf = "specialWorkspaceIn",  enabled = true, speed = {speed:.2}, spring = "clsSpecialSpring", style = "slidefadevert 15%" }})
	hl.animation({{ leaf = "specialWorkspaceOut", enabled = true, speed = {out_speed:.2}, spring = "clsSpecialSpring", style = "slidefadevert 15%" }})
end
"#
    )
}

fn look_block(h: &cls_config::Hyprland) -> String {
    let (active_op, inactive_op) = if h.affect_text_opacity {
        (h.active_opacity.clamp(0.1, 1.0), h.inactive_opacity.clamp(0.1, 1.0))
    } else {
        (1.0, 1.0)
    };
    format!(
        r#"
-- CLS window look and layout (opt-in via [hyprland] manage_look = true)
hl.config({{
	general = {{
		gaps_in = {gaps_in},
		gaps_out = {gaps_out},
		border_size = {border_size},
		layout = {layout},
		resize_on_border = {resize},
	}},
	decoration = {{
		rounding = {rounding},
		active_opacity = {active_opacity:.2},
		inactive_opacity = {inactive_opacity:.2},
		blur = {{
			enabled = {blur_enabled},
			ignore_opacity = true,
			popups = true,
			size = {blur_size},
			passes = {blur_passes},
			vibrancy = {blur_vibrancy:.2},
		}},
	}},
	dwindle = {{
		preserve_split = {preserve_split},
	}},
	master = {{
		mfact = {master_mfact:.2},
	}},
}})
"#,
        gaps_in = h.gaps_in.min(64),
        gaps_out = h.gaps_out.min(128),
        border_size = h.border_size.min(16),
        layout = lua_string(h.layout.as_str()),
        resize = h.resize_on_border,
        rounding = h.rounding.min(48),
        active_opacity = active_op,
        inactive_opacity = inactive_op,
        blur_enabled = h.blur,
        blur_size = h.blur_size.clamp(1, 32),
        blur_passes = h.blur_passes.clamp(1, 8),
        blur_vibrancy = h.blur_vibrancy.clamp(0.0, 1.0),
        preserve_split = h.dwindle_preserve_split,
        master_mfact = h.master_mfact.clamp(0.15, 0.85),
    )
}

fn zone_drag_block(z: &cls_config::Zones) -> String {
    let mod_expr = match z.drag_modifier.to_ascii_uppercase().as_str() {
        "CTRL" | "CONTROL" => r#"hl.is_key_down("Control_L") or hl.is_key_down("Control_R")"#,
        "ALT" => r#"hl.is_key_down("Alt_L") or hl.is_key_down("Alt_R")"#,
        _ => r#"hl.is_key_down("Shift_L") or hl.is_key_down("Shift_R")"#,
    };
    let mouse_btn = z
        .drag_bind
        .split('+')
        .map(str::trim)
        .find(|p| p.starts_with("mouse:"))
        .unwrap_or("mouse:272");
    format!(
        r#"
-- CLS drag-to-snap window zones (opt-in via [zones] drag_snap = true)
cls.zone_drag = {{ timer = nil, active = false, addr = nil, last_x = 0, last_y = 0, unsnap = {unsnap} }}
function cls.zone_mod_down()
	return {mod_expr}
end
function cls.zone_drag_stop()
	if cls.zone_drag.timer then
		cls.zone_drag.timer:set_enabled(false)
		cls.zone_drag.timer = nil
	end
end
function cls.zone_drag_begin()
	cls.zone_drag_stop()
	local w = hl.get_active_window()
	if not w or (w.grouped and #w.grouped > 0) then
		return
	end
	cls.zone_drag.addr = w.address
	cls.zone_drag.active = false
	cls.zone_drag.last_x = -1
	cls.zone_drag.last_y = -1
	cls.zone_drag.timer = hl.timer(function()
		if cls.zone_mod_down() then
			local pos = hl.get_cursor_pos()
			local mon = hl.get_monitor_at_cursor()
			if pos and mon then
				local x, y = math.floor(pos.x), math.floor(pos.y)
				if not cls.zone_drag.active or math.abs(x - cls.zone_drag.last_x) >= 4 or math.abs(y - cls.zone_drag.last_y) >= 4 then
					cls.zone_drag.active = true
					cls.zone_drag.last_x = x
					cls.zone_drag.last_y = y
					hl.dispatch(hl.dsp.event(string.format("cls:zones drag-move %s %s %d %d", cls.zone_drag.addr, mon.name, x, y)))
				end
			end
		elseif cls.zone_drag.active then
			cls.zone_drag.active = false
			hl.dispatch(hl.dsp.event("cls:zones drag-cancel"))
		end
	end, {{ timeout = 30, type = "repeat" }})
end
function cls.zone_drag_end()
	cls.zone_drag_stop()
	local addr = cls.zone_drag.addr
	cls.zone_drag.addr = nil
	if not addr then
		return
	end
	if cls.zone_drag.active and cls.zone_mod_down() then
		cls.zone_drag.active = false
		local pos = hl.get_cursor_pos()
		local mon = hl.get_monitor_at_cursor()
		if pos and mon then
			hl.dispatch(hl.dsp.event(string.format("cls:zones drag-drop %s %s %d %d", addr, mon.name, math.floor(pos.x), math.floor(pos.y))))
			return
		end
	end
	if cls.zone_drag.active then
		cls.zone_drag.active = false
		hl.dispatch(hl.dsp.event("cls:zones drag-cancel"))
	elseif cls.zone_drag.unsnap then
		hl.dispatch(hl.dsp.window.tag({{ tag = "-cls-zone-*", window = addr }}))
	end
end
hl.bind({drag_bind}, cls.zone_drag_begin, {{ non_consuming = true, ignore_mods = true, description = "CLS: zone drag start" }})
hl.bind({mouse_btn}, cls.zone_drag_end, {{ release = true, non_consuming = true, ignore_mods = true, description = "CLS: zone drag drop" }})
"#,
        unsnap = z.unsnap_on_drag,
        mod_expr = mod_expr,
        drag_bind = lua_string(z.drag_bind.trim()),
        mouse_btn = lua_string(mouse_btn),
    )
}

fn input_block(i: &cls_config::Input) -> String {
    let accel_line = if i.accel_profile.trim().is_empty() {
        String::new()
    } else {
        format!("\t\taccel_profile = {},\n", lua_string(i.accel_profile.trim()))
    };
    format!(
        r#"
-- CLS input settings (opt-in via [input] managed = true)
hl.config({{
	input = {{
		kb_layout = {kb_layout},
		kb_variant = {kb_variant},
		kb_model = {kb_model},
		kb_options = {kb_options},
		repeat_rate = {repeat_rate},
		repeat_delay = {repeat_delay},
		numlock_by_default = {numlock},
		follow_mouse = {follow_mouse},
		sensitivity = {sensitivity},
{accel_line}		natural_scroll = {natural_scroll},
		left_handed = {left_handed},
		scroll_factor = {scroll_factor},
		touchpad = {{
			natural_scroll = {tp_natural},
			tap_to_click = {tp_tap},
			tap_and_drag = {tp_drag},
			disable_while_typing = {tp_dwt},
			middle_button_emulation = {tp_middle},
			clickfinger_behavior = {tp_clickfinger},
			scroll_factor = {tp_scroll},
		}},
	}},
}})
"#,
        kb_layout = lua_string(i.kb_layout.trim()),
        kb_variant = lua_string(i.kb_variant.trim()),
        kb_model = lua_string(i.kb_model.trim()),
        kb_options = lua_string(i.kb_options.trim()),
        repeat_rate = i.repeat_rate.clamp(1, 200),
        repeat_delay = i.repeat_delay.clamp(100, 3000),
        numlock = i.numlock_by_default,
        follow_mouse = i.follow_mouse.min(3),
        sensitivity = i.sensitivity.clamp(-1.0, 1.0),
        accel_line = accel_line,
        natural_scroll = i.natural_scroll,
        left_handed = i.left_handed,
        scroll_factor = i.scroll_factor.max(0.05),
        tp_natural = i.touchpad_natural_scroll,
        tp_tap = i.touchpad_tap_to_click,
        tp_drag = i.touchpad_tap_and_drag,
        tp_dwt = i.touchpad_disable_while_typing,
        tp_middle = i.touchpad_middle_button_emulation,
        tp_clickfinger = i.touchpad_clickfinger_behavior,
        tp_scroll = i.touchpad_scroll_factor.max(0.05),
    )
}

/// The window rules from Settings → Applications. Each goes through `pcall`, so a value
/// Hyprland rejects (a malformed size) skips that rule with a notification instead of
/// stopping the rest of cls.lua.
fn window_rules(rules: &[cls_config::WindowRule]) -> String {
    let lines: Vec<String> = rules
        .iter()
        .enumerate()
        .filter(|(_, r)| r.enabled)
        .filter_map(|(i, r)| window_rule(i + 1, r))
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        r#"
-- Window rules (Settings → Window rules, or [[window_rules]] in config.toml).
function cls.window_rule(spec)
	local ok, err = pcall(hl.window_rule, spec)
	if not ok then
		hl.notification.create({ text = "CLS: window rule " .. tostring(spec.name) .. ": " .. tostring(err), timeout = 8000 })
	end
end
"#,
    );
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// One `cls.window_rule{...}` line; None for a rule that matches nothing.
pub fn window_rule(n: usize, rule: &cls_config::WindowRule) -> Option<String> {
    use cls_config::WindowMode;
    let matches = rule.matches();
    if matches.is_empty() {
        return None;
    }
    let mut fields = vec![format!("name = {}", lua_string(&format!("cls-{n}")))];
    let m: Vec<String> = matches.iter().map(|(k, v)| format!("{k} = {}", lua_string(v))).collect();
    fields.push(format!("match = {{ {} }}", m.join(", ")));
    match rule.mode {
        WindowMode::Unchanged => {}
        WindowMode::Float => fields.push("float = true".into()),
        WindowMode::Tile => fields.push("tile = true".into()),
        WindowMode::Fullscreen => fields.push("fullscreen = true".into()),
        WindowMode::Maximize => fields.push("maximize = true".into()),
    }
    for (key, value) in [
        ("size", &rule.size),
        ("move", &rule.position),
        ("workspace", &rule.workspace),
        ("monitor", &rule.monitor),
    ] {
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if !value.is_empty() {
            fields.push(format!("{key} = {}", lua_string(&value)));
        }
    }
    if rule.opacity < 1.0 {
        fields.push(format!("opacity = {:.2}", rule.opacity.clamp(0.0, 1.0)));
    }
    for (on, key) in [
        (rule.center, "center"),
        (rule.pin, "pin"),
        (rule.no_initial_focus, "no_initial_focus"),
        (rule.focus_on_activate, "focus_on_activate"),
        (rule.no_blur, "no_blur"),
        (rule.no_shadow, "no_shadow"),
        (rule.no_anim, "no_anim"),
        (rule.opaque, "opaque"),
        (rule.immediate, "immediate"),
    ] {
        if on {
            fields.push(format!("{key} = true"));
        }
    }
    for (key, value) in &rule.extra {
        if let Some(v) = lua_value(value).filter(|_| cls_config::valid_effect_name(key)) {
            fields.push(format!("{key} = {v}"));
        }
    }
    let label = rule.name.replace(['\n', '\r'], " ");
    let comment = if label.trim().is_empty() { String::new() } else { format!("-- {}\n", label.trim()) };
    Some(format!("{comment}cls.window_rule({{ {} }})", fields.join(", ")))
}

/// A config value as Lua: strings, numbers, booleans and lists of numbers.
fn lua_value(v: &cls_config::toml::Value) -> Option<String> {
    use cls_config::toml::Value;
    match v {
        Value::String(s) => Some(lua_string(s)),
        Value::Integer(i) => Some(i.to_string()),
        Value::Float(f) if f.is_finite() => Some(f.to_string()),
        Value::Boolean(b) => Some(b.to_string()),
        Value::Array(items) => {
            let nums: Option<Vec<String>> = items
                .iter()
                .map(|i| match i {
                    Value::Integer(i) => Some(i.to_string()),
                    Value::Float(f) if f.is_finite() => Some(f.to_string()),
                    _ => None,
                })
                .collect();
            nums.map(|n| format!("{{ {} }}", n.join(", ")))
        }
        _ => None,
    }
}

/// Submap that holds the switcher keys while the switcher is open.
pub const SWITCHER_SUBMAP: &str = "cls-switcher";

/// The Alt-Tab section: binds that tell the shell `next` / `prev` / `app`, and a submap plus
/// a timer that turn letting go of the modifier into `confirm`.
fn switcher(opts: &cls_config::Switcher, used_keys: &mut HashSet<String>) -> String {
    let (modifier, held) = cls_config::switcher_modifier(&opts.modifier).unwrap_or(cls_config::SWITCHER_MODIFIERS[0]);
    let mut candidates = vec![
        (format!("{modifier} + Tab"), "next", "CLS: switch to the next window"),
        (format!("{modifier} + SHIFT + Tab"), "prev", "CLS: switch to the previous window"),
    ];
    let app_key = opts.same_app_key.trim();
    if !app_key.is_empty() {
        candidates.push((format!("{modifier} + {app_key}"), "app", "CLS: switch between windows of this app"));
    }
    let keys: Vec<_> = candidates
        .into_iter()
        .filter(|(k, _, _)| used_keys.insert(normalize_keys(k)))
        .collect();
    if keys.is_empty() {
        return String::new();
    }
    let keys = keys
        .iter()
        .map(|(k, step, desc)| format!("\t\t{{ {}, {}, {} }},", lua_string(k), lua_string(step), lua_string(desc)))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"
-- Alt-Tab window switcher. {modifier} + Tab opens it (or moves on), {modifier} + SHIFT + Tab moves
-- back. While it is open a submap takes the keys and a timer watches {modifier}: letting go of it
-- picks the window, Escape cancels. The shell only draws the list, so keyboard focus never
-- leaves the window you are in (nice with fullscreen games). Needs Hyprland 0.57+.
if hl.timer and hl.is_key_down and hl.define_submap then
	cls.switcher = {{ held_keys = {{ {held} }}, keys = {{
{keys}
	}} }}
	function cls.switcher.send(what)
		hl.dispatch(hl.dsp.event("cls:switcher " .. what))
	end
	function cls.switcher.held()
		for _, key in ipairs(cls.switcher.held_keys) do
			if hl.is_key_down(key) then
				return true
			end
		end
		return false
	end
	function cls.switcher.finish(what)
		if cls.switcher.timer then
			cls.switcher.timer:set_enabled(false)
		end
		hl.dispatch(hl.dsp.submap("reset"))
		cls.switcher.send(what)
	end
	-- Created lazily on first use so config verification (without an event loop) never crashes.
	cls.switcher.timer = nil
	function cls.switcher.ensure_timer()
		if not cls.switcher.timer then
			cls.switcher.timer = hl.timer(function()
				if not cls.switcher.held() then
					cls.switcher.finish("confirm")
				end
			end, {{ timeout = 20, type = "repeat" }})
		end
		return cls.switcher.timer
	end
	function cls.switcher.step(what)
		return function()
			cls.switcher.send(what)
			if hl.get_current_submap() ~= {submap} then
				hl.dispatch(hl.dsp.submap({submap}))
				cls.switcher.ensure_timer():set_enabled(true)
			end
		end
	end
	for _, k in ipairs(cls.switcher.keys) do
		cls.bind(k[1], cls.switcher.step(k[2]), {{ description = k[3] }})
	end
	hl.define_submap({submap}, function()
		for _, k in ipairs(cls.switcher.keys) do
			pcall(hl.bind, k[1], cls.switcher.step(k[2]))
		end
		for _, key in ipairs({{ "Right", "Down" }}) do
			hl.bind(key, cls.switcher.step("next"), {{ ignore_mods = true }})
		end
		for _, key in ipairs({{ "Left", "Up" }}) do
			hl.bind(key, cls.switcher.step("prev"), {{ ignore_mods = true }})
		end
		hl.bind("Return", function() cls.switcher.finish("confirm") end, {{ ignore_mods = true }})
		hl.bind("Escape", function() cls.switcher.finish("cancel") end, {{ ignore_mods = true }})
	end)
end
"#,
        held = held.iter().map(|k| lua_string(k)).collect::<Vec<_>>().join(", "),
        submap = lua_string(SWITCHER_SUBMAP),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_sections_based_on_config() {
        let mut config = Config::default();
        let lua = generate(&config, "/usr/bin/cls");
        assert!(lua.contains("blur = true"));
        for ns in ["notepad", "dash", "processes", "power-menu", "popup"] {
            assert!(lua.contains(ns), "{ns} is blurred");
        }
        assert!(!lua.contains("wallpaper|") && !lua.contains("|backdrop"));
        // A bad key only skips its own bind and is reported once at the end.
        assert!(lua.contains("if not pcall(hl.bind, keys, action, opts) then"));
        assert!(lua.contains("polkit-gnome-authentication-agent-1"));
        assert!(lua.contains("#cls.bad_keys > 0"));
        assert!(lua.contains("clsWsSpring"));
        assert!(lua.contains(r#"style = "slidefade 18%""#));
        assert!(lua.contains(r#"cls.bind("SUPER + space", hl.dsp.exec_cmd("/usr/bin/cls ipc launcher toggle")"#));
        assert!(lua.contains(r#"cls.bind("SUPER + c", hl.dsp.window.close()"#));
        assert!(lua.contains(r#"cls.bind("SUPER + t", hl.dsp.window.float({ action = "toggle" })"#));
        assert!(lua.contains(r#"cls.bind("SUPER + f", hl.dsp.window.fullscreen({ action = "toggle", mode = "fullscreen" })"#));
        assert!(lua.contains(r#"cls.bind("SUPER + 1", function() cls.focus(1) end"#));
        assert!(lua.contains(r#"pcall(hl.unbind, "SUPER + 0")"#));
        assert!(lua.contains(r#"pcall(hl.unbind, "SUPER + R")"#));
        assert!(lua.contains(r#"cls.bind("SUPER + mouse_down", hl.dsp.focus({ workspace = "m+1" })"#));
        assert!(lua.contains("replace = true"));
        assert!(lua.contains("hl.workspace_rule"));
        assert!(lua.trim_end().ends_with("return cls"));
        assert!(!lua.contains("hl.monitor"), "displays are not managed by default");

        config.displays.outputs.insert("DP-1".into(), cls_config::Output::default());
        assert!(!generate(&config, "cls").contains("hl.monitor"));
        config.displays.managed = true;
        let lua = generate(&config, "cls");
        assert!(lua.contains(crate::displays::FALLBACK));
        assert!(lua.contains(r#"hl.monitor({ output = "DP-1", disabled = false, mode = "preferred""#));

        config.hyprland.blur = false;
        config.hyprland.workspace_binds = false;
        config.workspaces.per_monitor = false;
        config.keybinds.clear();
        let lua = generate(&config, "cls");
        assert!(!lua.contains("hl.layer_rule"));
        assert!(lua.contains(r#"no_blur = true"#), "blur off reaches the settings window too");
        assert!(!lua.contains("hl.workspace_rule"));
        // Only the cls.bind helper itself, no actual binds.
        assert!(!lua.contains("cls.bind(\""));
        assert!(!lua.contains("cls.focus(1)"));
        assert!(lua.contains("cls:switcher"));

        config.switcher.enabled = false;
        assert!(!generate(&config, "cls").contains("cls:switcher"));
    }

    #[test]
    fn explicit_keybinds_take_priority_and_never_overlap() {
        let mut config = Config::default();
        config.launcher.terminal = "ghostty -e".into();
        config.power.lock_command = "hyprlock".into();
        // Override workspace 1 and Alt+Tab explicitly, plus add a duplicate of SUPER + space.
        config.keybinds.push(cls_config::Keybind { keys: "SUPER + 1".into(), action: "exec:my-app".into(), enabled: true });
        config.keybinds.push(cls_config::Keybind { keys: "ALT + Tab".into(), action: "exec:my-tab".into(), enabled: true });
        config.keybinds.push(cls_config::Keybind { keys: "super + Space".into(), action: "exec:ignored-dup".into(), enabled: true });
        let lua = generate(&config, "cls");
        assert!(lua.contains(r#"cls.bind("SUPER + q", hl.dsp.exec_cmd("ghostty")"#));
        assert!(lua.contains(r#"cls.bind("SUPER + ALT + l", hl.dsp.exec_cmd("hyprlock")"#));
        assert!(lua.contains(r#"cls.bind("SUPER + 1", hl.dsp.exec_cmd("my-app")"#));
        assert!(!lua.contains("cls.focus(1)"), "workspace 1 must yield to explicit keybind");
        assert!(lua.contains(r#"cls.bind("ALT + Tab", hl.dsp.exec_cmd("my-tab")"#));
        assert!(!lua.contains(r#"{ "ALT + Tab", "next""#), "switcher must yield to explicit keybind");
        assert!(!lua.contains("ignored-dup"), "duplicate keybind must be skipped");
    }

    #[test]
    fn window_rules_are_guarded_and_skip_empty_matches() {
        use cls_config::{WindowMode, WindowRule, toml::Value};
        let mut config = Config::default();
        assert!(!generate(&config, "cls").contains("cls.window_rule"));
        config.window_rules.push(WindowRule { mode: WindowMode::Float, ..WindowRule::default() });
        config.window_rules.push(WindowRule {
            name: "Video\nplayer".into(),
            class: "^mpv$".into(),
            mode: WindowMode::Float,
            size: " 800   600 ".into(),
            opacity: 0.9,
            center: true,
            extra: [("rounding".to_owned(), Value::Integer(0)), ("max_size".to_owned(), Value::Array(vec![Value::Integer(900), Value::Integer(700)]))].into(),
            ..WindowRule::default()
        });
        config.window_rules.push(WindowRule { class: "^off$".into(), enabled: false, ..WindowRule::default() });
        let lua = generate(&config, "cls");
        assert!(lua.contains("pcall(hl.window_rule, spec)"));
        assert!(lua.contains("-- Video player\n"));
        assert!(lua.contains(
            r#"cls.window_rule({ name = "cls-2", match = { class = "^mpv$" }, float = true, size = "800 600", opacity = 0.90, center = true, max_size = { 900, 700 }, rounding = 0 })"#
        ), "{lua}");
        assert!(!lua.contains("cls-1"), "a rule without a match is never written");
        assert!(!lua.contains("^off$"));
    }

    #[test]
    fn switcher_modifier_and_keys() {
        let mut config = Config::default();
        // Remove the default SUPER + Tab overview bind so the switcher can claim SUPER + Tab.
        config.keybinds.retain(|b| b.action != "overview");
        config.switcher.modifier = "super".into();
        config.switcher.same_app_key = String::new();
        let lua = generate(&config, "cls");
        assert!(lua.contains(r#"held_keys = { "Super_L", "Super_R" }"#));
        assert!(lua.contains(r#"{ "SUPER + Tab", "next""#));
        assert!(lua.contains(r#"{ "SUPER + SHIFT + Tab", "prev""#));
        assert!(!lua.contains(r#""app""#));
        // An unsupported modifier falls back to ALT instead of generating broken Lua.
        config.switcher.modifier = "SHIFT".into();
        assert!(generate(&config, "cls").contains(r#"{ "ALT + Tab", "next""#));
    }

    #[test]
    fn escapes_monitor_names() {
        let mut config = Config::default();
        config.workspaces.monitor_order = vec![r#"evil"name"#.into()];
        assert!(generate(&config, "cls").contains(r#"order = { "evil\"name" }"#));
    }

    #[test]
    fn zone_shortcuts_are_opt_in_and_do_not_displace_cls_binds() {
        let mut config = Config::default();
        let original = generate(&config, "cls");
        config.zones.enabled = true;
        assert_eq!(generate(&config, "cls"), original);
        for (action, keys) in [("pick", "SUPER + z"), ("next", "Mod4 + 1"), ("prev", "ALT + Tab"),
                               ("1", "WIN + Space"), ("2", ""), ("unknown", "CTRL + x")] {
            config.zones.keys.insert(action.into(), keys.into());
        }
        let lua = generate(&config, "cls");
        assert!(lua.contains(r#"cls.bind("SUPER + z", hl.dsp.event("cls:zones pick")"#));
        assert_eq!(lua.matches("cls:zones ").count(), 1);
        assert_eq!(config.validate().len(), 4);
        config.zones.enabled = false;
        assert_eq!(generate(&config, "cls"), original);
    }

    #[test]
    fn keybind_commands() {
        assert_eq!(keybind_command("launcher", "cls").as_deref(), Some("cls ipc launcher toggle"));
        assert_eq!(keybind_command("exec: ghostty ", "cls").as_deref(), Some("ghostty"));
        assert_eq!(keybind_command("exec:", "cls"), None);
        assert_eq!(keybind_command("nope", "cls"), None);
        assert_eq!(keybind_command("volume-up", "cls").as_deref(), Some("cls ipc audio up"));
        assert_eq!(keybind_options("volume-up"), ", locked = true, repeating = true");
        assert_eq!(keybind_options("launcher"), "");
        assert_eq!(shell_quote("/home/me/.cargo/bin/cls"), "/home/me/.cargo/bin/cls");
        assert_eq!(shell_quote("/My Apps/cls"), "'/My Apps/cls'");
    }

    #[test]
    fn input_is_opt_in_and_border_colors_emit_rgb() {
        let mut config = Config::default();
        assert!(!generate(&config, "cls").contains("kb_layout"));
        config.input.managed = true;
        config.input.kb_layout = "us,fi".into();
        let lua = generate(&config, "cls");
        assert!(lua.contains(r#"kb_layout = "us,fi""#));
        assert!(lua.contains("tap_to_click = true"));

        let borders = border_colors_lua("#a8c8ff", "#8e9099", "#ffb4ab");
        assert!(borders.contains(r#"active_border = "rgb(a8c8ff)""#));
        assert!(borders.contains(r#"inactive_border = "rgb(8e9099)""#));

        // Changing only the border colour block leaves strip_border_colors identical.
        let b2 = border_colors_lua("#ff99aa", "#112233", "#ffee00");
        let doc1 = format!("-- header\n{borders}-- footer\n");
        let doc2 = format!("-- header\n{b2}-- footer\n");
        assert_eq!(strip_border_colors(&doc1), strip_border_colors(&doc2));
        assert_eq!(strip_border_colors(&doc1), "-- header\n-- footer\n");
    }

    #[test]
    fn zone_drag_snap_manage_look_and_night_light() {
        assert_eq!(keybind_command("night-light", "cls").as_deref(), Some("cls ipc night-light toggle"));
        let mut config = Config::default();
        assert!(!generate(&config, "cls").contains("cls.zone_drag"));
        assert!(!generate(&config, "cls").contains("gaps_in"));

        config.zones.enabled = true;
        config.zones.drag_snap = true;
        config.zones.drag_modifier = "CTRL".into();
        config.zones.drag_bind = "SUPER + mouse:273".into();
        config.hyprland.manage_look = true;
        config.hyprland.gaps_in = 8;
        config.hyprland.layout = cls_config::HyprLayout::Master;

        let lua = generate(&config, "cls");
        assert!(lua.contains("cls.zone_drag_begin"));
        assert!(lua.contains(r#"hl.is_key_down("Control_L")"#));
        assert!(lua.contains(r#"hl.bind("SUPER + mouse:273", cls.zone_drag_begin"#));
        assert!(lua.contains(r#"hl.bind("mouse:273", cls.zone_drag_end"#));
        assert!(lua.contains("gaps_in = 8"));
        assert!(lua.contains(r#"layout = "master""#));
    }
}
