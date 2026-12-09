//! Runs the generated Lua under a stock `lua` interpreter with a fake `hl` API, to check
//! that the Lua workspace mapping agrees with the Rust one. Skipped when `lua` is missing.

use std::io::Write;
use std::process::{Command, Stdio};

use cls_config::Config;
use cls_hypr::{lua, workspaces::WorkspaceMap};

const FAKE_HL: &str = r#"
local dispatched, rules, binds = {}, {}, {}
local active = "DP-2"
hl = {
	-- Listed out of id order on purpose: CLS must sort by id, not by list position or name.
	get_monitors = function() return { { name = "DP-1", id = 2 }, { name = "DP-2", id = 0 }, { name = "HDMI-A-1", id = 1 } } end,
	get_active_monitor = function() return { name = active } end,
	dispatch = function(d) dispatched[#dispatched + 1] = d end,
	config = function() end,
	layer_rule = function(r) rules[#rules + 1] = r end,
	workspace_rule = function(r) rules[#rules + 1] = r end,
	bind = function(k, f) binds[k] = f end,
	unbind = function(k) binds[k] = nil end,
	notification = { create = function() end },
	on = function() end,
	dsp = {
		exec_cmd = function(c) return 'exec ' .. c end,
		focus = function(t) return "focus " .. t.workspace .. " " .. tostring(t.on_current_monitor) end,
		layout = function(s) return "layout " .. s end,
		window = {
			move = function(t) return "move " .. t.workspace .. " " .. tostring(t.follow) end,
			close = function() return "close" end,
			float = function() return "float" end,
			fullscreen = function() return "fullscreen" end,
			pin = function() return "pin" end,
			pseudo = function() return "pseudo" end,
		},
	},
}
"#;

#[test]
fn lua_mapping_matches_rust() {
    if Command::new("lua").arg("-v").output().is_err() {
        eprintln!("lua not installed, skipping");
        return;
    }
    let mut config = Config::default();
    config.workspaces.monitor_order = vec!["HDMI-A-1".into()];
    let generated = lua::generate(&config, "cls");

    let script = format!(
        "{FAKE_HL}\nlocal cls = (function()\n{generated}\nend)()\n\
         binds['SUPER + 3']()\nbinds['SUPER + SHIFT + 4']()\n\
         active = 'HDMI-A-1'\nbinds['SUPER + 1']()\n\
         for _, d in ipairs(dispatched) do print(d) end\n\
         print('offset DP-1 ' .. cls.offset('DP-1'))\n"
    );
    // `dispatched` and `binds` are locals of the harness chunk; expose via upvalues by
    // keeping everything in one chunk (the generated code is wrapped in a function).
    let mut child = Command::new("lua").arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "lua failed: {}", String::from_utf8_lossy(&out.stderr));

    // Connection (id) order: DP-2, HDMI-A-1, DP-1.
    let map = WorkspaceMap::new(&config.workspaces, ["DP-2", "HDMI-A-1", "DP-1"]);
    let expected = format!(
        "focus {} true\nmove {} true\nfocus {} true\noffset DP-1 {}\n",
        map.global("DP-2", 3),
        map.global("DP-2", 4),
        map.global("HDMI-A-1", 1),
        map.offset("DP-1"),
    );
    assert_eq!(stdout, expected);
    // HDMI-A-1 is first by config, then DP-2 (id 0) and DP-1 (id 2) by connection order.
    assert_eq!(expected, "focus 13 true\nmove 14 true\nfocus 1 true\noffset DP-1 20\n");
}

/// The loader finds `cls.lua` under `$XDG_CONFIG_HOME` (like `cls gen` writes it) and only
/// notifies, never errors, when the file is missing.
#[test]
fn loader_follows_xdg_and_never_fails() {
    if Command::new("lua").arg("-v").output().is_err() {
        eprintln!("lua not installed, skipping");
        return;
    }
    let dir = std::env::temp_dir().join(format!("cls-loader-test-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("cls/hypr")).unwrap();
    std::fs::write(dir.join("cls/hypr/cls.lua"), "loaded = true\n").unwrap();
    let script = format!(
        "local notes = 0\nhl = {{ notification = {{ create = function() notes = notes + 1 end }} }}\n\
         {}\nprint(tostring(loaded) .. ' ' .. notes)\n",
        lua::LOADER
    );
    let run = |xdg: &std::path::Path| {
        let mut child = Command::new("lua")
            .arg("-")
            .env("XDG_CONFIG_HOME", xdg)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "lua failed: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert_eq!(run(&dir), "true 0\n");
    assert_eq!(run(&dir.join("missing")), "nil 1\n");
    std::fs::remove_dir_all(&dir).ok();
}

/// The switcher binds: holding the modifier and pressing Tab sends next/prev to the shell
/// and enters the submap; the timer sends `confirm` once the modifier is let go.
#[test]
fn switcher_keys_and_release() {
    if Command::new("lua").arg("-v").output().is_err() {
        eprintln!("lua not installed, skipping");
        return;
    }
    const FAKE: &str = r#"
local log, current, down, timer, defining = {}, "", {}, nil, nil
local binds, sub = {}, {}
hl = {
	get_monitors = function() return {} end,
	get_active_monitor = function() return nil end,
	config = function() end,
	layer_rule = function() end,
	workspace_rule = function() end,
	on = function() end,
	notification = { create = function() end },
	unbind = function(k) binds[k] = nil end,
	bind = function(k, f) if defining then sub[k] = f else binds[k] = f end end,
	define_submap = function(name, fn) defining = name; fn(); defining = nil end,
	get_current_submap = function() return current end,
	is_key_down = function(k) return down[k] == true end,
	timer = function(cb) timer = { cb = cb, enabled = true, set_enabled = function(self, v) self.enabled = v end }; return timer end,
	dispatch = function(d)
		if type(d) == "table" then current = (d.submap == "reset") and "" or d.submap else log[#log + 1] = d end
	end,
	dsp = {
		exec_cmd = function(c) return "exec " .. c end,
		event = function(e) return e end,
		submap = function(s) return { submap = s } end,
		focus = function() return "focus" end,
		layout = function(s) return "layout " .. s end,
		window = {
			move = function() return "move" end,
			close = function() return "close" end,
			float = function() return "float" end,
			fullscreen = function() return "fullscreen" end,
			pin = function() return "pin" end,
			pseudo = function() return "pseudo" end,
		},
	},
}
"#;
    const SCRIPT: &str = r#"
down.Alt_L = true
binds["ALT + Tab"]()
assert(current == "cls-switcher" and timer.enabled, "opening enters the submap and starts the timer")
sub["ALT + Tab"]()
sub["ALT + SHIFT + Tab"]()
sub["Right"]()
timer.cb()
assert(current == "cls-switcher", "still held: stays open")
down.Alt_L = nil
timer.cb()
assert(current == "" and not timer.enabled, "letting go leaves the submap and stops the timer")
down.Alt_R = true
binds["ALT + code:49"]()
sub["Escape"]()
assert(current == "" and not timer.enabled)
print(table.concat(log, "|"))
"#;
    let config = Config::default();
    let generated = lua::generate(&config, "cls");
    let script = format!("{FAKE}\n(function()\n{generated}\nend)()\n{SCRIPT}");
    let mut child = Command::new("lua").arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "lua failed: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "cls:switcher next|cls:switcher next|cls:switcher prev|cls:switcher next|cls:switcher confirm|cls:switcher app|cls:switcher cancel\n"
    );
}

#[test]
fn cls_overwrites_default_hyprland_binds() {
    if Command::new("lua").arg("-v").output().is_err() {
        eprintln!("lua not installed, skipping");
        return;
    }
    let mut config = Config::default();
    config.launcher.terminal = "ghostty -e".into();
    let generated = lua::generate(&config, "cls");
    // Seed binds matching /usr/share/hypr/hyprland.lua (case-insensitive key lookup like Hyprland).
    let script = format!(
        r#"{FAKE_HL}
local function norm(k) return string.lower(k) end
hl.bind = function(k, f) binds[norm(k)] = f end
hl.unbind = function(k) binds[norm(k)] = nil end
hl.bind("SUPER + Q", "default:kitty")
hl.bind("SUPER + E", "default:dolphin")
hl.bind("SUPER + R", "default:hyprlauncher")
hl.bind("SUPER + S", "default:special")
hl.bind("SUPER + SHIFT + S", "default:move_special")
hl.bind("SUPER + V", "default:float")
hl.bind("SUPER + M", "default:exit")
hl.bind("SUPER + C", "default:close")
hl.bind("SUPER + 0", "default:ws10")
hl.bind("SUPER + SHIFT + 0", "default:move_ws10")
hl.bind("SUPER + mouse_down", "default:e+1")
local _cls = (function()
{generated}
end)()
assert(binds["super + q"] == "exec ghostty", "terminal overwritten: " .. tostring(binds["super + q"]))
assert(binds["super + e"] ~= "default:dolphin" and binds["super + e"] ~= nil, "file-manager overwritten")
assert(binds["super + r"] == nil, "dead hyprlauncher unbound")
assert(binds["super + s"] == nil, "orphaned special:magic unbound")
assert(binds["super + shift + s"] ~= "default:move_special" and binds["super + shift + s"] ~= nil, "screenshot-region bound")
assert(binds["super + v"] == "exec cls ipc clipboard toggle", "clipboard wins over default float")
assert(binds["super + t"] == "float", "float moved to SUPER + t")
assert(binds["super + m"] == "exec cls ipc processes toggle", "processes wins over default exit")
assert(binds["super + c"] == "close", "close owned by CLS")
assert(binds["super + 0"] == nil and binds["super + shift + 0"] == nil, "unused workspace 0 unbound")
assert(binds["super + mouse_down"] == "focus m+1 nil", "mouse scroll is per-monitor")
print("ALL_OVERRIDDEN")
"#
    );
    let mut child = Command::new("lua").arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "lua failed: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ALL_OVERRIDDEN\n");
}
