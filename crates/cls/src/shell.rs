//! The running shell: owns the bars, launcher, wallpapers, the Hyprland snapshot and the
//! CSS, and reacts to Hyprland events, monitor hotplug, config edits and IPC actions.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use anyhow::Result;
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use cls_config::{Bar as BarConfig, BarStyle, Config, Edge as BarEdge, LayerChoice, NAMESPACE_PREFIX};

use crate::dock::DockView;
use crate::launcher::Launcher;
use crate::state::{self, Change, HyprState};
use crate::switcher::{Step, Switcher};
use crate::wallpaper::Wallpapers;
use crate::widgets::{self, BarContext, Widget, workspaces};

pub const APP_ID: &str = "dev.cls.Shell";

/// Pick the GTK renderer from the config. Must run before GTK initialises; an explicit
/// GSK_RENDERER in the environment wins. On hybrid AMD/Intel + NVIDIA laptops, restrict
/// Vulkan ICD discovery to the boot iGPU so GTK doesn't map ~43 MB of NVIDIA libraries.
pub fn choose_renderer(config: &cls_config::Config) {
    if std::env::var_os("GSK_RENDERER").is_none() {
        if let Some(name) = config.performance.renderer.gsk_name() {
            // SAFETY: called before GTK or any other thread is started.
            unsafe { std::env::set_var("GSK_RENDERER", name) };
        }
    }
    let is_cairo = std::env::var("GSK_RENDERER").is_ok_and(|v| v.eq_ignore_ascii_case("cairo"));
    if !is_cairo
        && let Some(icd_files) = cls_config::preferred_igpu_vulkan_icd_files()
    {
        // SAFETY: called before GTK or any other thread is started.
        unsafe { std::env::set_var("VK_DRIVER_FILES", icd_files) };
    }
}

pub fn run(no_setup: bool) -> Result<()> {
    let needs_setup = !no_setup
        && !cls_config::config_path().exists()
        && !cls_config::state_dir().join("setup-done").exists();
    choose_renderer(&crate::load_config().unwrap_or_default());
    let app = gtk::Application::new(Some(APP_ID), gio::ApplicationFlags::default());
    let started = Rc::new(Cell::new(false));
    app.connect_activate(move |app| {
        // A second `cls run` activates the running instance; do not build twice.
        if started.replace(true) {
            eprintln!("cls: already running");
            return;
        }
        if !gtk4_layer_shell::is_supported() {
            eprintln!("cls: this compositor does not support wlr-layer-shell; is this Hyprland?");
            app.quit();
            return;
        }
        let shell = Shell::new(app);
        shell.start(needs_setup);
        // Keep the shell alive for the lifetime of the app.
        app.connect_shutdown(move |_| {
            crate::services::power::get().restore_idle_effects();
            shell.modes.restore_on_shutdown(&shell.config.borrow(), &shell.notifications);
            shell.notifications.save_now();
        });
    });
    // GTK must not parse our CLI arguments.
    let code = app.run_with_args::<&str>(&[]);
    if code != glib::ExitCode::SUCCESS {
        anyhow::bail!("GTK exited with {code:?}");
    }
    Ok(())
}

struct BarInstance {
    window: gtk::Window,
    widgets: Vec<Box<dyn Widget>>,
}

pub struct Shell {
    app: gtk::Application,
    config: RefCell<Config>,
    state: RefCell<HyprState>,
    bars: RefCell<Vec<BarInstance>>,
    docks: RefCell<Vec<Rc<DockView>>>,
    /// The dock keybind asked to show auto-hiding docks.
    dock_peek: Rc<Cell<bool>>,
    /// Polls window positions while an intellihide dock needs them (see `watch_floating`).
    dock_poll: RefCell<Option<glib::SourceId>>,
    launcher: Rc<Launcher>,
    switcher: Rc<Switcher>,
    overview: Rc<crate::overview::Overview>,
    zones: Rc<crate::zones::Picker>,
    identify: Rc<crate::identify::Identify>,
    notifications: Rc<crate::notifications::Notifications>,
    clipboard: Rc<crate::clipboard::Panel>,
    osd: Rc<crate::osd::Osd>,
    flyout: Rc<crate::flyout::FlyoutHost>,
    control_center: Rc<crate::control_center::ControlCenter>,
    power_menu: Rc<crate::power_menu::PowerMenu>,
    process_monitor: Rc<crate::process_monitor::ProcessMonitor>,
    notepad: Rc<crate::notepad::Notepad>,
    dash: Rc<crate::dash::Dash>,
    matugen: Rc<crate::matugen::MatugenManager>,
    modes: Rc<crate::modes::ModeManager>,
    wallpapers: Wallpapers,
    css: crate::style::Providers,
    rebuild_pending: Cell<bool>,
    reload_pending: Cell<bool>,
    /// Keeps the app running even when no bar is open (e.g. every monitor filtered out).
    _hold: gio::ApplicationHoldGuard,
    config_monitor: RefCell<Option<gio::FileMonitor>>,
    system_theme_watcher: RefCell<Option<crate::theme_mode::SystemThemeWatcher>>,
    last_monitor_set: RefCell<Vec<String>>,
    /// The monitors (and their geometry) the bars and docks were last built for.
    built_for: RefCell<Vec<String>>,
    active_display_profile: RefCell<Option<String>>,
}

impl Shell {
    fn new(app: &gtk::Application) -> Rc<Self> {
        let config = crate::load_config().unwrap_or_else(|e| {
            eprintln!("cls: {e:#}\ncls: starting with the default config");
            Config::default()
        });
        let state = HyprState::empty(&config.workspaces);
        let notifications = crate::notifications::Notifications::new(app, &config);
        let osd = crate::osd::Osd::new(app, &config);
        let flyout = crate::flyout::FlyoutHost::new(app);
        let modes = crate::modes::ModeManager::new();
        let control_center = crate::control_center::ControlCenter::new(
            app,
            &config,
            notifications.clone(),
            osd.clone(),
            flyout.clone(),
            modes.clone(),
        );
        let power_menu = crate::power_menu::PowerMenu::new(app, &config);
        let process_monitor = crate::process_monitor::ProcessMonitor::new(app, &config);
        let matugen = Rc::new(crate::matugen::MatugenManager::new());
        Rc::new(Self {
            app: app.clone(),
            launcher: Launcher::new(app, &config, false),
            switcher: Switcher::new(app, &config),
            overview: crate::overview::Overview::new(app, &config),
            zones: Rc::default(),
            identify: Rc::default(),
            notifications,
            clipboard: crate::clipboard::Panel::new(app, &config),
            osd,
            flyout,
            control_center,
            power_menu,
            process_monitor,
            notepad: crate::notepad::Notepad::new(app, &config),
            dash: crate::dash::Dash::new(app, &config),
            matugen,
            modes,
            wallpapers: Wallpapers::new(app),
            config: RefCell::new(config),
            state: RefCell::new(state),
            bars: RefCell::new(Vec::new()),
            docks: RefCell::new(Vec::new()),
            dock_peek: Rc::new(Cell::new(false)),
            dock_poll: RefCell::new(None),
            css: crate::style::Providers::install(),
            rebuild_pending: Cell::new(false),
            reload_pending: Cell::new(false),
            built_for: RefCell::new(Vec::new()),
            _hold: app.hold(),
            config_monitor: RefCell::new(None),
            system_theme_watcher: RefCell::new(None),
            last_monitor_set: RefCell::new(Vec::new()),
            active_display_profile: RefCell::new(None),
        })
    }

    fn start(self: &Rc<Self>, launch_setup: bool) {
        let display = gdk::Display::default().expect("no display");
        self.add_actions();
        self.notifications.start();
        crate::clipboard::get().set_config(&self.config.borrow().clipboard);
        crate::autostart::run_once(&self.config.borrow());
        crate::services::power::get().set_app(&self.app);
        crate::services::power::get().apply_config(&self.config.borrow().power);
        crate::services::night_light::get().apply_config(&self.config.borrow().night_light);
        crate::services::camera::start(self.osd.clone());
        crate::services::hardware_osd::start(self.osd.clone());
        {
            let weak = Rc::downgrade(self);
            let watcher = crate::theme_mode::watch_system_theme(move || {
                let Some(shell) = weak.upgrade() else { return };
                if shell.config.borrow().theme.mode == cls_config::ThemeMode::System {
                    shell.matugen.sync(&shell.config.borrow(), true);
                    shell.apply_look();
                }
            });
            *self.system_theme_watcher.borrow_mut() = Some(watcher);
        }
        {
            let weak = Rc::downgrade(self);
            self.matugen.set_on_change(move || {
                if let Some(shell) = weak.upgrade() {
                    shell.apply_look();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            self.control_center.set_on_cycle_theme_mode(move || {
                let Some(shell) = weak.upgrade() else {
                    return (cls_config::ThemeMode::System, true);
                };
                let next_mode = {
                    let mut cfg = shell.config.borrow_mut();
                    cfg.theme.mode = match cfg.theme.mode {
                        cls_config::ThemeMode::System => cls_config::ThemeMode::Auto,
                        cls_config::ThemeMode::Auto => cls_config::ThemeMode::Dark,
                        cls_config::ThemeMode::Dark => cls_config::ThemeMode::Light,
                        cls_config::ThemeMode::Light => cls_config::ThemeMode::System,
                    };
                    let _ = cfg.save(&cls_config::config_path());
                    cfg.theme.mode
                };
                shell.matugen.sync(&shell.config.borrow(), true);
                shell.apply_look();
                (next_mode, shell.matugen.resolved_is_dark(&shell.config.borrow()))
            });
        }
        {
            let weak = Rc::downgrade(self);
            self.control_center.set_on_toggle_mode(move |target| {
                if let Some(shell) = weak.upgrade() {
                    shell.set_mode(target, true);
                }
            });
        }
        {
            let weak_cfg = Rc::downgrade(self);
            let weak_cb = Rc::downgrade(self);
            self.modes.watch_battery(
                move || weak_cfg.upgrade().map(|s| s.config.borrow().clone()).unwrap_or_default(),
                move |target| {
                    if let Some(shell) = weak_cb.upgrade() {
                        shell.set_mode(target, true);
                    }
                },
            );
        }
        self.matugen.sync(&self.config.borrow(), false);
        self.apply_look();
        // A CLS update can change what cls.lua should say; bring it up to date.
        crate::hypr_sync::sync_now(&self.config.borrow());
        self.refresh(None);
        self.apply_matching_display_profile(false);
        self.build_bars();
        self.build_docks();
        self.wallpapers.apply(&self.config.borrow());
        self.listen_hyprland();
        self.watch_monitors(&display);
        self.watch_config();
        // Return transient startup allocations (CSS parse, icon lookup, initial Hyprland sync)
        // to the OS once the shell settles.
        glib::timeout_add_local_once(Duration::from_millis(2500), crate::memory::trim);
        if launch_setup {
            glib::timeout_add_local_once(Duration::from_millis(450), || {
                let exe = crate::self_exe();
                let sibling = exe.parent().map(|d| d.join("cls-settings"));
                let program = sibling.filter(|p| p.exists()).unwrap_or_else(|| std::path::PathBuf::from("cls-settings"));
                if let Err(e) = std::process::Command::new(&program).arg("--setup").spawn() {
                    eprintln!("cls: could not launch first-time setup ({}): {e}", program.display());
                }
            });
        }
    }

    /// IPC: `cls ipc <action> [arg]` activates these over D-Bus (GApplication actions).
    fn add_actions(self: &Rc<Self>) {
        let launcher = gio::SimpleAction::new("launcher", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        launcher.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let arg = arg.and_then(|a| a.str()).unwrap_or("toggle");
            // "Free memory when closed": the launcher runs as its own short-lived process.
            if shell.config.borrow().launcher.unload_on_close {
                crate::launcher::spawn_process(arg);
                return;
            }
            shell.launcher.run_action(arg);
        });
        self.app.add_action(&launcher);

        let switcher = gio::SimpleAction::new("switcher", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        switcher.connect_activate(move |_, arg| {
            let (Some(shell), Some(step)) = (weak.upgrade(), arg.and_then(|a| a.str()).and_then(Step::parse)) else {
                return;
            };
            shell.switcher.step(step);
        });
        self.app.add_action(&switcher);

        let zones = gio::SimpleAction::new("zones", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        zones.connect_activate(move |_, arg| {
            if let (Some(shell), Some(action)) = (weak.upgrade(), arg.and_then(|a| a.str())) {
                shell.zones.action(&shell.app, &shell.config.borrow().zones, action);
            }
        });
        self.app.add_action(&zones);

        let displays = gio::SimpleAction::new("displays", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        displays.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            match arg.and_then(|a| a.str()) {
                Some("identify") => shell.identify.show(&shell.app),
                Some(s) if s.starts_with("profile:") => {
                    shell.apply_display_profile(&s["profile:".len()..]);
                }
                _ => {}
            }
        });
        self.app.add_action(&displays);

        let overview = gio::SimpleAction::new("overview", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        overview.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            match arg.and_then(|a| a.str()).unwrap_or("toggle") {
                "open" => shell.overview.open(),
                "close" => shell.overview.close(),
                _ => shell.overview.toggle(),
            }
        });
        self.app.add_action(&overview);

        let notifications = gio::SimpleAction::new("notifications", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        notifications.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let n = &shell.notifications;
            match arg.and_then(|a| a.str()).unwrap_or("toggle") {
                "open" => n.open_center(None),
                "close" => n.close_center(),
                "dnd" => n.set_dnd(!n.dnd()),
                "dnd-on" => n.set_dnd(true),
                "dnd-off" => n.set_dnd(false),
                "clear" => n.clear(),
                "dismiss" => n.dismiss_newest(),
                _ => n.toggle_center(None),
            }
        });
        self.app.add_action(&notifications);

        // Volume and media keys.
        let audio = gio::SimpleAction::new("audio", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        audio.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let cmd = arg.and_then(|a| a.str()).unwrap_or("");
            if cmd == "mic-mute" {
                if let Some(muted) = toggle_mic_mute() {
                    shell.osd.show_mic_mute(muted);
                }
                return;
            }
            let Some(audio) = crate::services::audio::get() else { return };
            let options = shell.config.borrow().widgets.audio.clone();
            let step = options.step.clamp(1, 50) as i32;
            match cmd {
                "up" => audio.change_volume(step, options.max_volume),
                "down" => audio.change_volume(-step, options.max_volume),
                "mute" => audio.toggle_mute(),
                "mute-on" => audio.set_muted(true),
                "mute-off" => audio.set_muted(false),
                n => {
                    if let Ok(n) = n.parse::<u32>() {
                        audio.set_volume(n, 150);
                    }
                }
            }
            let st = audio.current();
            let icon = st.icon_names().first().copied().unwrap_or("audio-volume-high-symbolic");
            shell.osd.show_volume(st.volume, st.muted, icon, options.max_volume);
        });
        self.app.add_action(&audio);

        let control_center = gio::SimpleAction::new("control-center", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        control_center.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            match arg.and_then(|a| a.str()).unwrap_or("toggle") {
                "open" => shell.control_center.open(),
                "close" => shell.control_center.close(),
                _ => shell.control_center.toggle(),
            }
        });
        self.app.add_action(&control_center);

        let power_menu = gio::SimpleAction::new("power-menu", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        power_menu.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            match arg.and_then(|a| a.str()).unwrap_or("toggle") {
                "open" => shell.power_menu.open(),
                "close" => shell.power_menu.close(),
                s if s.starts_with("preview:") => {
                    let kind = &s["preview:".len()..];
                    let eff = shell.modes.effective_config(&shell.config.borrow());
                    crate::power_transition::preview(&shell.app, &eff, kind);
                }
                _ => shell.power_menu.toggle(),
            }
        });
        self.app.add_action(&power_menu);

        let processes = gio::SimpleAction::new("processes", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        processes.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            match arg.and_then(|a| a.str()).unwrap_or("toggle") {
                "open" => shell.process_monitor.open(),
                "close" => shell.process_monitor.close(),
                _ => shell.process_monitor.toggle(),
            }
        });
        self.app.add_action(&processes);

        let notepad = gio::SimpleAction::new("notepad", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        notepad.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            match arg.and_then(|a| a.str()).unwrap_or("toggle") {
                "open" => shell.notepad.open(),
                "close" => shell.notepad.close(),
                "import-dms" => shell.notepad.import_dms(),
                _ => shell.notepad.toggle(),
            }
        });
        self.app.add_action(&notepad);

        // "toggle", "open", "close", optionally followed by a page: "toggle media".
        let dash = gio::SimpleAction::new("dash", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        dash.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let arg = arg.and_then(|a| a.str().map(str::to_owned)).unwrap_or_default();
            let mut words = arg.split_whitespace();
            let verb = words.next().unwrap_or("toggle");
            let tab = words.next().and_then(cls_config::DashTab::parse);
            match verb {
                "open" => shell.dash.open(tab),
                "close" => shell.dash.close(),
                _ => shell.dash.toggle(tab),
            }
        });
        self.app.add_action(&dash);

        let brightness = gio::SimpleAction::new("brightness", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        brightness.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let svc = crate::services::brightness::get();
            let next = match arg.and_then(|a| a.str()).unwrap_or("") {
                "up" => svc.change(5),
                "down" => svc.change(-5),
                n => n.parse::<u32>().ok().and_then(|v| svc.set_percent(v)),
            };
            if let Some(pct) = next {
                shell.osd.show_brightness(pct);
            }
        });
        self.app.add_action(&brightness);

        let touchpad = gio::SimpleAction::new("touchpad", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        touchpad.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let action = arg.and_then(|a| a.str()).unwrap_or("toggle");
            crate::services::hardware_osd::touchpad_action(action, &shell.osd);
        });
        self.app.add_action(&touchpad);

        let power_profile = gio::SimpleAction::new("power-profile", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        power_profile.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let svc = crate::services::power::get();
            let arg = arg.and_then(|a| a.str()).unwrap_or("cycle");
            let applied = if arg == "cycle" {
                svc.cycle_profile()
            } else if svc.set_profile(arg) {
                Some(arg.to_owned())
            } else {
                None
            };
            if let Some(prof) = applied {
                shell.osd.show_power_profile(&prof);
            }
        });
        self.app.add_action(&power_profile);

        let osd_act = gio::SimpleAction::new("osd", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        osd_act.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            match arg.and_then(|a| a.str()) {
                Some("test") => shell.osd.show_test(),
                Some("camera-on") => shell.osd.show_camera(true),
                Some("camera-off") => shell.osd.show_camera(false),
                Some("airplane-on") => shell.osd.show_airplane_mode(true),
                Some("airplane-off") => shell.osd.show_airplane_mode(false),
                Some("touchpad-on") => shell.osd.show_touchpad(true),
                Some("touchpad-off") => shell.osd.show_touchpad(false),
                Some("caps-on") => shell.osd.show_caps_lock(true),
                Some("caps-off") => shell.osd.show_caps_lock(false),
                Some("fn-on") => shell.osd.show_fn_lock(true),
                Some("fn-off") => shell.osd.show_fn_lock(false),
                Some(s) if s.starts_with("kbd:") => {
                    if let Ok(level) = s["kbd:".len()..].parse::<i32>() {
                        let max = crate::services::laptop::kbd_backlight().map_or(2, |k| k.max);
                        shell.osd.show_keyboard_backlight(level, max);
                    }
                }
                _ => {}
            }
        });
        self.app.add_action(&osd_act);

        let night_light_act = gio::SimpleAction::new("night-light", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        night_light_act.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let svc = crate::services::night_light::get();
            match arg.and_then(|a| a.str()).unwrap_or("toggle") {
                "status" => {
                    let st = svc.status();
                    shell.osd.show_status("night-light-symbolic", "Night light", &st.summary());
                    return;
                }
                "on" => {
                    let mut cfg = shell.config.borrow_mut();
                    cfg.night_light.enabled = true;
                    let _ = cfg.save(&cls_config::config_path());
                }
                "off" => {
                    let mut cfg = shell.config.borrow_mut();
                    cfg.night_light.enabled = false;
                    let _ = cfg.save(&cls_config::config_path());
                }
                _ => {
                    let mut cfg = shell.config.borrow_mut();
                    cfg.night_light.enabled = !cfg.night_light.enabled;
                    let _ = cfg.save(&cls_config::config_path());
                }
            }
            svc.apply_config(&shell.config.borrow().night_light);
            let st = svc.status();
            shell.osd.show_status("night-light-symbolic", "Night light", &st.summary());
        });
        self.app.add_action(&night_light_act);

        let mode_act = gio::SimpleAction::new("mode", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        mode_act.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let cmd = arg.and_then(|a| a.str()).unwrap_or("status");
            let cur = shell.modes.active();
            let target = match cmd {
                "normal" | "off" => cls_config::SystemMode::Normal,
                "low-power" => cls_config::SystemMode::LowPower,
                "gaming" => cls_config::SystemMode::Gaming,
                "toggle-low-power" => {
                    if cur == cls_config::SystemMode::LowPower {
                        cls_config::SystemMode::Normal
                    } else {
                        cls_config::SystemMode::LowPower
                    }
                }
                "toggle-gaming" => {
                    if cur == cls_config::SystemMode::Gaming {
                        cls_config::SystemMode::Normal
                    } else {
                        cls_config::SystemMode::Gaming
                    }
                }
                "status" => {
                    shell.osd.show_status(cur.icon_name(), "Mode", cur.label());
                    return;
                }
                _ => return,
            };
            shell.set_mode(target, true);
        });
        self.app.add_action(&mode_act);

        let theme_act = gio::SimpleAction::new("theme", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        theme_act.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            match arg.and_then(|a| a.str()) {
                Some("matugen") => shell.matugen.sync(&shell.config.borrow(), true),
                Some(s) if s.starts_with("mode:") => {
                    let val = &s["mode:".len()..];
                    {
                        let mut cfg = shell.config.borrow_mut();
                        cfg.theme.mode = match val {
                            "system" => cls_config::ThemeMode::System,
                            "auto" => cls_config::ThemeMode::Auto,
                            "dark" => cls_config::ThemeMode::Dark,
                            "light" => cls_config::ThemeMode::Light,
                            _ => match cfg.theme.mode {
                                cls_config::ThemeMode::System => cls_config::ThemeMode::Auto,
                                cls_config::ThemeMode::Auto => cls_config::ThemeMode::Dark,
                                cls_config::ThemeMode::Dark => cls_config::ThemeMode::Light,
                                cls_config::ThemeMode::Light => cls_config::ThemeMode::System,
                            },
                        };
                        let _ = cfg.save(&cls_config::config_path());
                    }
                    shell.matugen.sync(&shell.config.borrow(), true);
                    shell.apply_look();
                }
                _ => {}
            }
        });
        self.app.add_action(&theme_act);
        let media = gio::SimpleAction::new("media", Some(glib::VariantTy::STRING));
        media.connect_activate(move |_, arg| {
            let method = match arg.and_then(|a| a.str()).unwrap_or("") {
                "play-pause" => "PlayPause",
                "play" => "Play",
                "pause" => "Pause",
                "next" => "Next",
                "previous" => "Previous",
                "stop" => "Stop",
                _ => return,
            };
            crate::services::mpris::get().command(method);
        });
        self.app.add_action(&media);

        let clipboard = gio::SimpleAction::new("clipboard", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        clipboard.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            match arg.and_then(|a| a.str()).unwrap_or("toggle") {
                "open" => shell.clipboard.open(),
                "close" => shell.clipboard.close(),
                "clear" => crate::clipboard::get().clear(),
                _ => shell.clipboard.toggle(),
            }
        });
        self.app.add_action(&clipboard);

        let dock = gio::SimpleAction::new("dock", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        dock.connect_activate(move |_, arg| {
            let Some(shell) = weak.upgrade() else { return };
            let peek = match arg.and_then(|a| a.str()).unwrap_or("toggle") {
                "show" => true,
                "hide" => false,
                _ => !shell.dock_peek.get(),
            };
            shell.dock_peek.set(peek);
            for dock in shell.docks.borrow().iter() {
                dock.update_reveal();
            }
        });
        self.app.add_action(&dock);

        let reload = gio::SimpleAction::new("reload", None);
        let weak = Rc::downgrade(self);
        reload.connect_activate(move |_, _| {
            if let Some(shell) = weak.upgrade() {
                shell.reload_config();
            }
        });
        self.app.add_action(&reload);

        let quit = gio::SimpleAction::new("quit", None);
        let app = self.app.downgrade();
        quit.connect_activate(move |_, _| {
            if let Some(app) = app.upgrade() {
                app.quit();
            }
        });
        self.app.add_action(&quit);
    }

    /// Switch between Normal, Low Power, and Gaming modes live.
    fn set_mode(self: &Rc<Self>, target: cls_config::SystemMode, show_osd: bool) {
        let raw = self.config.borrow().clone();
        let prev_eff = self.modes.effective_config(&raw);
        let changed = self.modes.set_mode(target, &raw, &self.notifications, &self.osd, show_osd);
        if !changed {
            return;
        }
        let eff = self.modes.effective_config(&raw);
        self.apply_look();
        self.apply_component_configs(&eff);
        let prev_bars: Vec<bool> = prev_eff.bars.iter().map(|b| b.enabled).collect();
        let next_bars: Vec<bool> = eff.bars.iter().map(|b| b.enabled).collect();
        if prev_bars != next_bars {
            self.build_bars();
        }
        let prev_docks: Vec<bool> = prev_eff.docks.iter().map(|d| d.enabled).collect();
        let next_docks: Vec<bool> = eff.docks.iter().map(|d| d.enabled).collect();
        if prev_docks != next_docks {
            self.build_docks();
        }
        self.wallpapers.apply(&eff);
        self.watch_floating();
        crate::memory::trim();
        crate::memory::trim_later();
    }

    fn apply_component_configs(&self, config: &Config) {
        self.launcher.set_config(config);
        self.switcher.set_config(config);
        self.overview.set_config(config);
        self.notifications.set_config(config);
        self.clipboard.set_config(config);
        self.osd.set_config(config);
        self.control_center.set_config(config);
        self.power_menu.set_config(config);
        self.process_monitor.set_config(config);
        self.notepad.set_config(config);
        self.dash.set_config(config);
        for dock in self.docks.borrow().iter() {
            dock.set_config(config);
        }
    }

    /// CSS and icon theme from the config.
    fn apply_look(&self) {
        let cfg = self.config.borrow();
        let mode_cfg = self.modes.effective_config(&cfg);
        let effective = self.matugen.effective_config(&mode_cfg);
        let is_dark = self.matugen.resolved_is_dark(&cfg);
        self.control_center.set_resolved_is_dark(is_dark);
        if cfg.theme.sync_gtk_color_scheme && !cfg.matugen.enabled {
            crate::theme_mode::sync_gsettings_color_scheme(is_dark);
        }
        self.matugen.sync_app_themes(&effective, is_dark);
        let wallpaper = format!(
            "\nwindow.cls-wallpaper {{ background: {}; }}\nwindow.cls-blackout {{ background-color: #000000; background-image: none; }}\n",
            effective.wallpaper.background
        );
        self.css.load(&effective, &wallpaper);
    }

    fn apply_matching_display_profile(&self, show_osd: bool) {
        let cfg = self.config.borrow().displays.clone();
        if !cfg.managed || !cfg.auto_switch_profiles || cfg.profiles.is_empty() {
            return;
        }
        let Ok(monitors) = cls_hypr::monitors_all() else { return };
        let mut connected: Vec<String> = monitors.into_iter().map(|m| m.name).collect();
        connected.sort_unstable();
        connected.dedup();
        if *self.last_monitor_set.borrow() == connected {
            return;
        }
        *self.last_monitor_set.borrow_mut() = connected.clone();
        if let Some(profile) = cfg.matching_profile(&connected) {
            if self.active_display_profile.borrow().as_deref() == Some(&profile.name) {
                return;
            }
            if let Err(e) = cls_hypr::displays::apply(&profile.outputs) {
                eprintln!("cls: display profile {:?} failed: {e}", profile.name);
            } else {
                *self.active_display_profile.borrow_mut() = Some(profile.name.clone());
                if show_osd {
                    self.osd.show_status("video-display-symbolic", "Display profile", &profile.name);
                }
            }
        }
    }

    fn apply_display_profile(&self, name: &str) {
        let cfg = self.config.borrow().displays.clone();
        let Some(profile) = cfg.profiles.iter().find(|p| p.name == name) else {
            eprintln!("cls: unknown display profile {name:?}");
            return;
        };
        if let Err(e) = cls_hypr::displays::apply(&profile.outputs) {
            eprintln!("cls: display profile {:?} failed: {e}", profile.name);
        } else {
            *self.active_display_profile.borrow_mut() = Some(profile.name.clone());
            self.osd.show_status("video-display-symbolic", "Display profile", &profile.name);
        }
    }

    /// Re-read the Hyprland state and push it to every widget.
    fn refresh(self: &Rc<Self>, urgent: Option<i64>) {
        let mut urgent_set: HashSet<i64> = self.state.borrow().urgent.clone();
        urgent_set.extend(urgent);
        let with_clients = !self.docks.borrow().is_empty();
        match HyprState::fetch(&self.config.borrow().workspaces, urgent_set, with_clients) {
            Ok(state) => *self.state.borrow_mut() = state,
            Err(e) => {
                eprintln!("cls: reading Hyprland state failed: {e}");
                return;
            }
        }
        let state = self.state.borrow();
        for bar in self.bars.borrow().iter() {
            for w in &bar.widgets {
                w.update(&state);
            }
        }
        for dock in self.docks.borrow().iter() {
            dock.update(&state);
        }
        let active_ws_ids: Vec<i64> = state.monitors.iter().filter(|m| m.focused).map(|m| m.active_workspace.id).collect();
        let fs = state.workspaces.iter().any(|w| active_ws_ids.contains(&w.id) && w.has_fullscreen);
        crate::modes::set_focused_fullscreen(fs);
        let nl_cfg = self.config.borrow().night_light.clone();
        if nl_cfg.enabled && (nl_cfg.pause_fullscreen || !nl_cfg.pause_apps.is_empty()) {
            let cls = if !nl_cfg.pause_apps.is_empty() {
                cls_hypr::active_window().ok().flatten().map(|w| w.class).unwrap_or_default()
            } else {
                String::new()
            };
            crate::services::night_light::get().set_focus_state(fs, &cls);
        }
        self.overview.update_state(&state);
        drop(state);
        self.watch_floating();
    }

    /// Hyprland sends no event when a floating window is moved or resized, so while an
    /// intellihide dock shares a workspace with a floating window, re-check every half second.
    fn watch_floating(self: &Rc<Self>) {
        let needed = if crate::modes::animations_paused() || self.docks.borrow().is_empty() {
            false
        } else {
            let config = self.modes.effective_config(&self.config.borrow());
            let state = self.state.borrow();
            let shown: Vec<i64> = state.monitors.iter().flat_map(|m| [m.active_workspace.id, m.special_workspace.id]).collect();
            config.docks.iter().any(|d| d.enabled && d.hide == cls_config::DockHide::Intellihide)
                && state.clients.iter().any(|c| c.floating && shown.contains(&c.workspace.id))
        };
        let mut poll = self.dock_poll.borrow_mut();
        if needed == poll.is_some() {
            return;
        }
        if let Some(id) = poll.take() {
            id.remove();
            return;
        }
        let weak = Rc::downgrade(self);
        *poll = Some(glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
            // Only the window list changes here; one request.
            if let Ok(clients) = cls_hypr::clients() {
                if clients != shell.state.borrow().clients {
                    shell.state.borrow_mut().clients = clients;
                    let state = shell.state.borrow();
                    for dock in shell.docks.borrow().iter() {
                        dock.update(&state);
                    }
                }
            }
            glib::ControlFlow::Continue
        }));
    }

    fn build_docks(self: &Rc<Self>) {
        for dock in self.docks.borrow_mut().drain(..) {
            dock.destroy();
        }
        let Some(display) = gdk::Display::default() else { return };
        let config = self.modes.effective_config(&self.config.borrow());
        let monitors = display.monitors();
        let mut docks = Vec::new();
        for i in 0..monitors.n_items() {
            let Some(monitor) = monitors.item(i).and_downcast::<gdk::Monitor>() else { continue };
            let Some(connector) = monitor.connector() else { continue };
            for (index, dock) in config.docks.iter().enumerate().filter(|(_, d)| d.enabled) {
                if dock.monitors.is_empty() || dock.monitors.iter().any(|m| m == connector.as_str()) {
                    docks.push(DockView::new(&self.app, &config, index, &monitor, connector.as_str(), self.dock_peek.clone()));
                }
            }
        }
        let state = self.state.borrow();
        for dock in &docks {
            dock.update(&state);
            dock.present();
        }
        *self.docks.borrow_mut() = docks;
    }

    fn build_bars(self: &Rc<Self>) {
        for bar in self.bars.borrow_mut().drain(..) {
            bar.window.destroy();
        }
        *self.built_for.borrow_mut() = monitor_key();
        let Some(display) = gdk::Display::default() else { return };
        let config = self.modes.effective_config(&self.config.borrow());
        let monitors = display.monitors();
        let mut bars = Vec::new();
        for i in 0..monitors.n_items() {
            let Some(monitor) = monitors.item(i).and_downcast::<gdk::Monitor>() else { continue };
            let Some(connector) = monitor.connector() else { continue };
            for bar in config.bars.iter().filter(|b| b.enabled) {
                if bar.monitors.is_empty() || bar.monitors.iter().any(|m| m == connector.as_str()) {
                    bars.push(self.build_bar(&config, bar, &monitor, connector.as_str()));
                }
            }
        }
        let state = self.state.borrow();
        for bar in &bars {
            for w in &bar.widgets {
                w.update(&state);
            }
            bar.window.present();
        }
        *self.bars.borrow_mut() = bars;
    }

    fn build_bar(
        self: &Rc<Self>,
        config: &Config,
        bar: &BarConfig,
        monitor: &gdk::Monitor,
        connector: &str,
    ) -> BarInstance {
        let vertical = bar.edge.is_vertical();
        let window = gtk::Window::builder().application(&self.app).decorated(false).build();
        window.set_widget_name(&format!("bar-{}", bar.name));
        window.add_css_class("cls-bar");
        window.add_css_class(bar.edge.as_str());
        window.add_css_class(if vertical { "vertical" } else { "horizontal" });
        window.add_css_class(match bar.style {
            BarStyle::Full => "full",
            BarStyle::Floating => "floating",
        });

        window.init_layer_shell();
        window.set_layer(match bar.layer {
            LayerChoice::Top => Layer::Top,
            LayerChoice::Overlay => Layer::Overlay,
        });
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-bar-{}", bar.name)));
        window.set_monitor(Some(monitor));
        window.set_keyboard_mode(KeyboardMode::None);
        let (edge, sides) = match bar.edge {
            BarEdge::Top => (Edge::Top, [Edge::Left, Edge::Right]),
            BarEdge::Bottom => (Edge::Bottom, [Edge::Left, Edge::Right]),
            BarEdge::Left => (Edge::Left, [Edge::Top, Edge::Bottom]),
            BarEdge::Right => (Edge::Right, [Edge::Top, Edge::Bottom]),
        };
        let margin = match bar.style {
            BarStyle::Full => 0,
            BarStyle::Floating => bar.margin as i32,
        };
        // An auto-hiding bar touches the screen edge (so the pointer can reach it) and
        // keeps its gap inside the window instead.
        window.set_anchor(edge, true);
        window.set_margin(edge, if bar.auto_hide { 0 } else { margin });
        for side in sides {
            window.set_anchor(side, true);
            window.set_margin(side, margin + bar.length_padding as i32);
        }
        let size = bar.size.max(16) as i32;
        window.set_exclusive_zone(if bar.exclusive && !bar.auto_hide { size + margin } else { 0 });

        let orientation = if vertical { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal };
        let body = gtk::CenterBox::builder().orientation(orientation).css_classes(["bar-body"]).build();
        if vertical {
            body.set_size_request(size, -1);
        } else {
            body.set_size_request(-1, size);
        }

        let mut all = Vec::new();
        let mut section = |kinds: &[cls_config::WidgetKind], name: &str, align: crate::flyout::FlyoutAlign| {
            let ctx = BarContext {
                config,
                bar,
                monitor: connector.to_owned(),
                vertical,
                section: align,
                notifications: &self.notifications,
                flyout: &self.flyout,
                osd: &self.osd,
            };
            let b = gtk::Box::builder()
                .orientation(orientation)
                .spacing(bar.spacing as i32)
                .css_classes(["section", name])
                .build();
            if vertical {
                b.set_halign(gtk::Align::Center);
            } else {
                b.set_valign(gtk::Align::Center);
            }
            for kind in kinds {
                if let Some(w) = widgets::build(kind, &ctx) {
                    b.append(&w.root());
                    all.push(w);
                }
            }
            b
        };
        body.set_start_widget(Some(&section(&bar.start, "start", crate::flyout::FlyoutAlign::Start)));
        body.set_center_widget(Some(&section(&bar.center, "center", crate::flyout::FlyoutAlign::Center)));
        body.set_end_widget(Some(&section(&bar.end, "end", crate::flyout::FlyoutAlign::End)));

        if bar.scroll_workspaces {
            let ctx = BarContext {
                config,
                bar,
                monitor: connector.to_owned(),
                vertical,
                section: crate::flyout::FlyoutAlign::Center,
                notifications: &self.notifications,
                flyout: &self.flyout,
                osd: &self.osd,
            };
            let scroll = gtk::EventControllerScroll::new(
                gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
            );
            let weak = Rc::downgrade(self);
            let opts = workspaces::Options::from_ctx(&ctx);
            scroll.connect_scroll(move |_, dx, dy| {
                if let Some(shell) = weak.upgrade() {
                    workspaces::step(&shell.state.borrow(), &opts, if dy + dx > 0.0 { 1 } else { -1 });
                }
                glib::Propagation::Stop
            });
            body.add_controller(scroll);
        }

        if bar.auto_hide {
            window.set_child(Some(&auto_hide(config, bar, &body, margin)));
        } else {
            window.set_child(Some(&body));
        }
        BarInstance { window, widgets: all }
    }

    /// Read Hyprland events on a thread, coalesce bursts on the main loop.
    fn listen_hyprland(self: &Rc<Self>) {
        let (tx, rx) = async_channel::unbounded::<cls_hypr::Event>();
        std::thread::Builder::new()
            .name("cls-hypr-events".into())
            .spawn(move || {
                loop {
                    match cls_hypr::events() {
                        Ok(events) => {
                            for event in events {
                                if tx.send_blocking(event).is_err() {
                                    return;
                                }
                            }
                            eprintln!("cls: Hyprland event socket closed; reconnecting");
                        }
                        Err(e) => eprintln!("cls: connecting to Hyprland events failed: {e}"),
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            })
            .expect("spawning event thread");

        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(first) = rx.recv().await {
                let Some(shell) = weak.upgrade() else { break };
                shell.handle_event(&first);
                let mut change = state::classify(&first);
                let mut urgent = state::urgent_workspace(&first);
                // Drain whatever else arrived in the same burst. Shortcut actions are handled
                // one by one, in order; everything else is merged into one refresh.
                while let Ok(event) = rx.try_recv() {
                    shell.handle_event(&event);
                    change = change.max_with(state::classify(&event));
                    urgent = urgent.or(state::urgent_workspace(&event));
                }
                match change {
                    Change::None => {}
                    Change::Refresh => shell.refresh(urgent),
                    Change::Monitors => {
                        shell.refresh(urgent);
                        shell.schedule_rebuild();
                    }
                }
            }
        });
    }

    /// Handle individual actions before coalescing state refreshes.
    fn handle_event(&self, event: &cls_hypr::Event) {
        if let Some(step) = Step::from_event(event) {
            self.switcher.step(step);
        } else if event.name == "custom" {
            if let Some(action) = event.data.strip_prefix("cls:zones ") {
                self.zones.action(&self.app, &self.config.borrow().zones, action);
            }
        } else if event.name == "closewindow" {
            self.switcher.window_closed(&event.data);
            self.zones.window_closed(&event.data);
        } else if state::classify(event) == Change::Monitors
            || (!self.zones.is_dragging()
                && matches!(event.name.as_str(), "workspace" | "workspacev2" | "activespecial" | "movewindowv2" | "moveintogroup"))
        {
            self.zones.cancel();
        }
    }

    fn watch_monitors(self: &Rc<Self>, display: &gdk::Display) {
        let weak = Rc::downgrade(self);
        display.monitors().connect_items_changed(move |_, _, _, _| {
            if let Some(shell) = weak.upgrade() {
                shell.schedule_rebuild();
            }
        });
    }

    /// Rebuild bars once things settle (hotplug sends several signals in a row).
    fn schedule_rebuild(self: &Rc<Self>) {
        if self.rebuild_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            if let Some(shell) = weak.upgrade() {
                shell.rebuild_pending.set(false);
                shell.apply_matching_display_profile(true);
                shell.refresh(None);
                // Hyprland reloads (every settings change that reaches cls.lua) land here
                // too. Rebuilding gives up the bars' reserved space for a moment and moves
                // every window, so only do it when the monitors really changed.
                if monitor_key() != *shell.built_for.borrow() {
                    shell.build_bars();
                    shell.build_docks();
                }
                let eff = shell.modes.effective_config(&shell.config.borrow());
                shell.wallpapers.apply(&eff);
            }
        });
    }

    /// Watch ~/.config/cls for edits to config.toml and style.css and apply them live.
    fn watch_config(self: &Rc<Self>) {
        let dir = cls_config::config_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            eprintln!("cls: cannot create {}: {e}", dir.display());
            return;
        }
        let monitor = match gio::File::for_path(&dir)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        {
            Ok(m) => m,
            Err(e) => {
                eprintln!("cls: cannot watch {}: {e}", dir.display());
                return;
            }
        };
        let weak = Rc::downgrade(self);
        monitor.connect_changed(move |_, file, other, _| {
            let relevant = |f: Option<&gio::File>| {
                f.and_then(|f| f.basename())
                    .is_some_and(|n| n.as_os_str() == "config.toml" || n.as_os_str() == "style.css")
            };
            if !(relevant(Some(file)) || relevant(other)) {
                return;
            }
            let Some(shell) = weak.upgrade() else { return };
            if shell.reload_pending.replace(true) {
                return;
            }
            let weak = Rc::downgrade(&shell);
            glib::timeout_add_local_once(Duration::from_millis(150), move || {
                if let Some(shell) = weak.upgrade() {
                    shell.reload_pending.set(false);
                    shell.reload_config();
                }
            });
        });
        *self.config_monitor.borrow_mut() = Some(monitor);
    }

    fn reload_config(self: &Rc<Self>) {
        match crate::load_config() {
            Ok(config) => {
                let old = self.config.replace(config);
                let config = self.config.borrow().clone();
                if old == config {
                    // style.css may have changed even if config.toml is identical.
                    self.apply_look();
                    eprintln!("cls: config reloaded");
                    return;
                }

                // Fast path: when ONLY `[wallpaper]` changed (e.g. automatic cycling or picking a
                // new wallpaper), skip reloading bars/docks/widgets/CSS right away so the
                // wallpaper transition runs with zero main-thread stalls, then lazily sync
                // Matugen / theme colours after the animation finishes.
                if wallpaper_only_change(&old, &config) {
                    if old.wallpaper.background != config.wallpaper.background {
                        self.apply_look();
                    }
                    let weak = Rc::downgrade(self);
                    let cfg_after = config.clone();
                    let eff_after = self.modes.effective_config(&config);
                    self.wallpapers.apply_with_done(&eff_after, move || {
                        if let Some(shell) = weak.upgrade() {
                            shell.matugen.sync(&cfg_after, false);
                            if cfg_after.wallpaper.backend != old.wallpaper.backend
                                || cfg_after.wallpaper.background != old.wallpaper.background
                            {
                                crate::hypr_sync::schedule(&cfg_after);
                            }
                        }
                    });
                    return;
                }

                let old_eff = self.modes.effective_config(&old);
                let eff = self.modes.effective_config(&config);
                self.apply_look();
                self.apply_component_configs(&eff);
                crate::services::updates::get().set_config(&config.updates);
                crate::services::power::get().apply_config(&config.power);
                crate::services::night_light::get().apply_config(&config.night_light);
                self.matugen.sync(&config, false);
                self.zones.cancel();
                self.refresh(None);
                // Rebuilding a bar or dock gives up its reserved space for a moment, which
                // moves every window; only do it when something they are built from changed.
                if bar_inputs(&old_eff) != bar_inputs(&eff) {
                    self.build_bars();
                }
                if dock_inputs(&old_eff) != dock_inputs(&eff) {
                    self.build_docks();
                }
                self.wallpapers.apply(&eff);
                if old.modes != config.modes && self.modes.active() != cls_config::SystemMode::Normal {
                    self.modes.reapply(&config, &self.notifications);
                }
                self.watch_floating();
                let weak_after = Rc::downgrade(self);
                crate::hypr_sync::schedule_with_after(
                    &config,
                    Some(Box::new(move || {
                        if let Some(shell) = weak_after.upgrade()
                            && shell.modes.active() != cls_config::SystemMode::Normal
                        {
                            let raw = shell.config.borrow().clone();
                            shell.modes.reapply(&raw, &shell.notifications);
                        }
                    })),
                );
                eprintln!("cls: config reloaded");
            }
            // Keep running with the previous config; a typo should not kill the bar.
            Err(e) => eprintln!("cls: {e:#}\ncls: keeping the previous config"),
        }
    }
}

/// Wrap `body` so it slides out of view and comes back when the pointer reaches the edge.
/// Each monitor's connector, geometry and scale, as GTK sees them.
fn monitor_key() -> Vec<String> {
    let Some(display) = gdk::Display::default() else { return Vec::new() };
    let list = display.monitors();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gdk::Monitor>())
        .map(|m| {
            let g = m.geometry();
            let connector = m.connector().unwrap_or_default();
            format!("{connector} {}x{}+{}+{} @{}", g.width(), g.height(), g.x(), g.y(), m.scale_factor())
        })
        .collect()
}

/// True when `old` and `new` differ exclusively in `[wallpaper]`.
fn wallpaper_only_change(old: &Config, new: &Config) -> bool {
    let mut probe = old.clone();
    probe.wallpaper = new.wallpaper.clone();
    probe == *new
}

/// What bars are built from. Widgets look apps up live, and the look is CSS (apply_look).
fn bar_inputs(c: &Config) -> impl PartialEq + '_ {
    (&c.bars, &c.widgets, &c.workspaces)
}

/// What docks are built from; the rest reaches them through `DockView::set_config`.
fn dock_inputs(c: &Config) -> impl PartialEq + '_ {
    (&c.docks, &c.widgets.launcher_button, &c.workspaces, &c.apps, &c.icon_rules)
}

fn auto_hide(config: &Config, bar: &BarConfig, body: &gtk::CenterBox, margin: i32) -> gtk::Widget {
    let transition = match bar.edge {
        BarEdge::Top => gtk::RevealerTransitionType::SlideDown,
        BarEdge::Bottom => gtk::RevealerTransitionType::SlideUp,
        BarEdge::Left => gtk::RevealerTransitionType::SlideRight,
        BarEdge::Right => gtk::RevealerTransitionType::SlideLeft,
    };
    let duration = config.theme.effective_animation_ms();
    // The gap to the screen edge lives inside the revealer, so it hides too.
    match bar.edge {
        BarEdge::Top => body.set_margin_top(margin),
        BarEdge::Bottom => body.set_margin_bottom(margin),
        BarEdge::Left => body.set_margin_start(margin),
        BarEdge::Right => body.set_margin_end(margin),
    }
    let revealer = gtk::Revealer::builder()
        .transition_type(transition)
        .transition_duration(duration)
        .child(body)
        .reveal_child(false)
        .build();
    // A 2px strip stays on screen so the pointer has something to touch.
    let holder = gtk::Box::builder().orientation(if bar.edge.is_vertical() {
        gtk::Orientation::Horizontal
    } else {
        gtk::Orientation::Vertical
    })
    .build();
    if bar.edge.is_vertical() {
        holder.set_size_request(2, -1);
    } else {
        holder.set_size_request(-1, 2);
    }
    holder.append(&revealer);

    let motion = gtk::EventControllerMotion::new();
    let pending: Rc<Cell<Option<glib::SourceId>>> = Rc::new(Cell::new(None));
    let delay = bar.auto_hide_delay_ms;
    {
        let revealer = revealer.clone();
        let pending = pending.clone();
        motion.connect_enter(move |_, _, _| {
            if let Some(id) = pending.take() {
                id.remove();
            }
            revealer.set_reveal_child(true);
        });
    }
    {
        let revealer = revealer.downgrade();
        let pending = pending.clone();
        motion.connect_leave(move |_| {
            let revealer = revealer.clone();
            let pending_inner = pending.clone();
            let id = glib::timeout_add_local_once(Duration::from_millis(delay as u64), move || {
                pending_inner.set(None);
                if let Some(r) = revealer.upgrade() {
                    r.set_reveal_child(false);
                }
            });
            if let Some(old) = pending.replace(Some(id)) {
                old.remove();
            }
        });
    }
    holder.add_controller(motion);
    holder.upcast()
}

trait MaxWith {
    fn max_with(self, other: Self) -> Self;
}

impl MaxWith for Change {
    fn max_with(self, other: Self) -> Self {
        use Change::*;
        match (self, other) {
            (Monitors, _) | (_, Monitors) => Monitors,
            (Refresh, _) | (_, Refresh) => Refresh,
            _ => None,
        }
    }
}

/// Toggle default microphone mute via `wpctl` (WirePlumber/PipeWire) or `pactl`,
/// returning `Some(true)` if muted or `Some(false)` if active.
fn toggle_mic_mute() -> Option<bool> {
    if let Ok(st) = std::process::Command::new("wpctl")
        .args(["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"])
        .status()
        && st.success()
        && let Ok(out) = std::process::Command::new("wpctl")
            .args(["get-volume", "@DEFAULT_AUDIO_SOURCE@"])
            .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        return Some(text.contains("[MUTED]"));
    }
    if let Ok(st) = std::process::Command::new("pactl")
        .args(["set-source-mute", "@DEFAULT_SOURCE@", "toggle"])
        .status()
        && st.success()
        && let Ok(out) = std::process::Command::new("pactl")
            .args(["get-source-mute", "@DEFAULT_SOURCE@"])
            .output()
    {
        let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
        return Some(text.contains("yes"));
    }
    None
}
