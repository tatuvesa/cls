//! Control Center panel: quick toggles, volume/brightness sliders, mini media player,
//! system status pills, and inline two-click session power actions.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use cls_config::{Config, NAMESPACE_PREFIX, SystemMode, ThemeMode};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::backdrop::Backdrop;
use crate::flyout::FlyoutHost;
use crate::modes::ModeManager;
use crate::notifications::Notifications;
use crate::osd::Osd;
use crate::proc_stats::{format_uptime, read_mem_snapshot};
use crate::services::{audio, battery, bluetooth, brightness, laptop, mpris, network, night_light, power};
use crate::widgets::system::{self, SystemTab};

pub struct ControlCenter {
    app: gtk::Application,
    config: RefCell<Config>,
    notifications: Rc<Notifications>,
    osd: Rc<Osd>,
    flyout: Rc<FlyoutHost>,
    modes: Rc<ModeManager>,
    backdrop: Backdrop,
    window: RefCell<Option<gtk::Window>>,
    on_cycle_theme_mode: RefCell<Option<Rc<dyn Fn() -> (ThemeMode, bool)>>>,
    on_toggle_mode: RefCell<Option<Rc<dyn Fn(SystemMode)>>>,
    resolved_is_dark: Cell<bool>,
}

impl ControlCenter {
    pub fn new(
        app: &gtk::Application,
        config: &Config,
        notifications: Rc<Notifications>,
        osd: Rc<Osd>,
        flyout: Rc<FlyoutHost>,
        modes: Rc<ModeManager>,
    ) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            config: RefCell::new(config.clone()),
            notifications,
            osd,
            flyout,
            modes,
            backdrop: Backdrop::default(),
            window: RefCell::new(None),
            on_cycle_theme_mode: RefCell::new(None),
            on_toggle_mode: RefCell::new(None),
            resolved_is_dark: Cell::new(true),
        })
    }

    pub fn set_config(&self, config: &Config) {
        *self.config.borrow_mut() = config.clone();
    }

    pub fn set_resolved_is_dark(&self, is_dark: bool) {
        self.resolved_is_dark.set(is_dark);
    }

    pub fn set_on_cycle_theme_mode(&self, cb: impl Fn() -> (ThemeMode, bool) + 'static) {
        *self.on_cycle_theme_mode.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn set_on_toggle_mode(&self, cb: impl Fn(SystemMode) + 'static) {
        *self.on_toggle_mode.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn is_open(&self) -> bool {
        self.window.borrow().is_some()
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.is_open() {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn close(&self) {
        self.backdrop.hide();
        if let Some(w) = self.window.borrow_mut().take() {
            w.set_keyboard_mode(KeyboardMode::None);
            w.remove_css_class("entering");
            w.add_css_class("leaving");
            w.queue_draw();
            let weak = w.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(185), move || {
                if let Some(w) = weak.upgrade() {
                    w.destroy();
                    crate::memory::trim_later();
                }
            });
        }
    }

    pub fn open(self: &Rc<Self>) {
        if self.is_open() {
            return;
        }
        self.flyout.close();

        let weak = Rc::downgrade(self);
        self.backdrop.show(&self.app, move || {
            if let Some(cc) = weak.upgrade() {
                cc.close();
            }
        });

        let window = gtk::Window::builder()
            .application(&self.app)
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("cls-control-center");
        window.add_css_class("from-top-right");
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-popup-control-center")));
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(0);

        let mon_name = cls_hypr::monitors()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| m.focused).map(|m| m.name))
            .unwrap_or_default();
        if !mon_name.is_empty()
            && let Some(m) = crate::switcher::gdk_monitor(&mon_name)
        {
            window.set_monitor(Some(&m));
        }

        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Right, true);
        window.set_margin(Edge::Top, 10);
        window.set_margin(Edge::Right, 10);

        let width = crate::switcher::focused_monitor_size()
            .map_or(360, |(mw, _)| 360.min((mw - 24).max(280)));

        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .width_request(width)
            .css_classes(["control-center"])
            .build();

        // Header: user@host + uptime, Settings button, Power menu toggle
        let header = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        let host = std::fs::read_to_string("/etc/hostname")
            .or_else(|_| std::fs::read_to_string("/proc/sys/kernel/hostname"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "linux".into());
        let up = format_uptime(crate::proc_stats::read_uptime());
        let who = gtk::Label::builder()
            .label(format!("{user}@{host}  ·  up {up}"))
            .css_classes(["cc-header-meta"])
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let settings_btn = gtk::Button::builder()
            .icon_name("preferences-system-symbolic")
            .tooltip_text("CLS Settings")
            .css_classes(["cc-icon-btn"])
            .build();
        {
            let weak = Rc::downgrade(self);
            settings_btn.connect_clicked(move |_| {
                let exe = crate::self_exe();
                let _ = std::process::Command::new(exe).arg("settings").spawn();
                if let Some(cc) = weak.upgrade() {
                    cc.close();
                }
            });
        }
        let power_btn = gtk::ToggleButton::builder()
            .icon_name("system-shutdown-symbolic")
            .tooltip_text("Power options")
            .css_classes(["cc-icon-btn"])
            .build();
        header.append(&who);
        header.append(&settings_btn);
        header.append(&power_btn);
        panel.append(&header);

        // Collapsible inline power actions (two-click confirm)
        let power_revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .reveal_child(false)
            .build();
        let power_row = gtk::Box::builder().spacing(6).css_classes(["cc-power-row"]).build();
        let pending_action: Rc<RefCell<Option<&'static str>>> = Rc::default();
        let power_buttons: Rc<RefCell<Vec<(&'static str, &'static str, gtk::Button)>>> = Rc::default();
        for (action, label) in [
            ("lock", "Lock"),
            ("suspend", "Suspend"),
            ("reboot", "Reboot"),
            ("poweroff", "Power off"),
        ] {
            let btn = gtk::Button::builder()
                .label(label)
                .hexpand(true)
                .css_classes(["cc-power-btn"])
                .build();
            power_row.append(&btn);
            power_buttons.borrow_mut().push((action, label, btn));
        }
        for (action, label, btn) in power_buttons.borrow().iter() {
            let action = *action;
            let label = *label;
            let pending = pending_action.clone();
            let all = power_buttons.clone();
            let weak = Rc::downgrade(self);
            btn.connect_clicked(move |b| {
                let is_armed = *pending.borrow() == Some(action);
                if is_armed {
                    if let Some(cc) = weak.upgrade() {
                        let app = cc.app.clone();
                        let cfg = cc.config.borrow().clone();
                        cc.close();
                        crate::power_transition::run_with_transition(&app, &cfg, action);
                    }
                } else {
                    *pending.borrow_mut() = Some(action);
                    for (_, orig, other) in all.borrow().iter() {
                        other.set_label(orig);
                        other.remove_css_class("confirm");
                    }
                    b.set_label(&format!("Confirm {label}?"));
                    b.add_css_class("confirm");
                }
            });
        }
        power_revealer.set_child(Some(&power_row));
        {
            let rev = power_revealer.clone();
            power_btn.connect_toggled(move |b| rev.set_reveal_child(b.is_active()));
        }
        panel.append(&power_revealer);

        // Quick Toggles (2-column grid)
        let grid = gtk::Grid::builder()
            .column_spacing(8)
            .row_spacing(8)
            .column_homogeneous(true)
            .build();

        let (wifi_btn, wifi_sub) = quick_toggle("network-wireless-symbolic", "Wi-Fi");
        let (bt_btn, bt_sub) = quick_toggle("bluetooth-active-symbolic", "Bluetooth");
        let (dnd_btn, dnd_sub) = quick_toggle("notifications-disabled-symbolic", "Do Not Disturb");
        let (prof_btn, prof_sub) = quick_toggle("power-profile-balanced-symbolic", "Power profile");
        let (awake_btn, awake_sub) = quick_toggle("caffeine-cup-full-symbolic", "Keep awake");
        let (theme_btn, theme_sub) = quick_toggle("weather-clear-night-symbolic", "Theme mode");
        let (nl_btn, nl_sub) = quick_toggle("night-light-symbolic", "Night light");

        grid.attach(&wifi_btn, 0, 0, 1, 1);
        grid.attach(&bt_btn, 1, 0, 1, 1);
        grid.attach(&dnd_btn, 0, 1, 1, 1);
        grid.attach(&prof_btn, 1, 1, 1, 1);
        grid.attach(&awake_btn, 0, 2, 1, 1);
        grid.attach(&theme_btn, 1, 2, 1, 1);
        grid.attach(&nl_btn, 0, 3, 1, 1);

        if let Some(kb) = laptop::kbd_backlight() {
            let (kbd_btn, kbd_sub) = quick_toggle("keyboard-brightness-symbolic", "Kbd light");
            let kbd_label = |lvl: i32, max: i32| -> String {
                if lvl <= 0 {
                    "Off".into()
                } else if max == 2 {
                    if lvl == 1 { "Low".into() } else { "High".into() }
                } else {
                    format!("{lvl}/{max}")
                }
            };
            let cur_lvl = Rc::new(Cell::new(kb.current));
            kbd_sub.set_text(&kbd_label(kb.current, kb.max));
            set_active_class(&kbd_btn, kb.current > 0);
            let osd_kb = Rc::downgrade(&self.osd);
            let kbd_btn_c = kbd_btn.clone();
            let kbd_sub_c = kbd_sub.clone();
            kbd_btn.connect_clicked(move |_| {
                let next = (cur_lvl.get() + 1) % (kb.max + 1);
                cur_lvl.set(next);
                laptop::set_kbd_backlight(next);
                let txt = kbd_label(next, kb.max);
                kbd_sub_c.set_text(&txt);
                set_active_class(&kbd_btn_c, next > 0);
                if let Some(o) = osd_kb.upgrade() {
                    o.show_status("keyboard-brightness-symbolic", "Keyboard backlight", &txt);
                }
            });
            grid.attach(&kbd_btn, 1, 3, 1, 1);
        }

        let (low_pwr_btn, low_pwr_sub) = quick_toggle("power-profile-power-saver-symbolic", "Low power");
        let (gaming_btn, gaming_sub) = quick_toggle("input-gaming-symbolic", "Gaming");
        grid.attach(&low_pwr_btn, 0, 4, 1, 1);
        grid.attach(&gaming_btn, 1, 4, 1, 1);
        {
            let weak_cc = Rc::downgrade(self);
            low_pwr_btn.connect_clicked(move |_| {
                if let Some(cc) = weak_cc.upgrade()
                    && let Some(cb) = cc.on_toggle_mode.borrow().clone()
                {
                    let next = if cc.modes.active() == SystemMode::LowPower {
                        SystemMode::Normal
                    } else {
                        SystemMode::LowPower
                    };
                    cb(next);
                }
            });
            let weak_cc = Rc::downgrade(self);
            gaming_btn.connect_clicked(move |_| {
                if let Some(cc) = weak_cc.upgrade()
                    && let Some(cb) = cc.on_toggle_mode.borrow().clone()
                {
                    let next = if cc.modes.active() == SystemMode::Gaming {
                        SystemMode::Normal
                    } else {
                        SystemMode::Gaming
                    };
                    cb(next);
                }
            });
            let weak_panel = panel.downgrade();
            self.modes.subscribe(move |mode| {
                if weak_panel.upgrade().is_none() {
                    return false;
                }
                let lp = *mode == SystemMode::LowPower;
                let gm = *mode == SystemMode::Gaming;
                set_active_class(&low_pwr_btn, lp);
                low_pwr_sub.set_text(if lp { "Active" } else { "Off" });
                set_active_class(&gaming_btn, gm);
                gaming_sub.set_text(if gm { "Active" } else { "Off" });
                true
            });
        }

        {
            let update_theme = {
                let theme_btn = theme_btn.clone();
                let theme_sub = theme_sub.clone();
                move |mode: ThemeMode, is_dark: bool| {
                    let pol = if is_dark { "Dark" } else { "Light" };
                    let text = match mode {
                        ThemeMode::System => format!("System · {pol}"),
                        ThemeMode::Auto => format!("Auto · {pol}"),
                        ThemeMode::Dark => "Dark".into(),
                        ThemeMode::Light => "Light".into(),
                    };
                    theme_sub.set_text(&text);
                    set_active_class(&theme_btn, is_dark);
                }
            };
            update_theme(self.config.borrow().theme.mode, self.resolved_is_dark.get());
            let weak = Rc::downgrade(self);
            theme_btn.connect_clicked(move |_| {
                if let Some(cc) = weak.upgrade()
                    && let Some(cb) = cc.on_cycle_theme_mode.borrow().clone()
                {
                    let (mode, is_dark) = cb();
                    update_theme(mode, is_dark);
                }
            });
        }

        {
            let weak = panel.downgrade();
            let nl_btn_sub = nl_btn.clone();
            night_light::get().subscribe(move |st| {
                if weak.upgrade().is_none() {
                    return false;
                }
                set_active_class(&nl_btn_sub, st.enabled && st.paused_reason.is_none());
                nl_sub.set_text(&st.summary());
                true
            });
            nl_btn.connect_clicked(|_| {
                let path = cls_config::config_path();
                if let Ok((mut cfg, _)) = Config::load(&path) {
                    cfg.night_light.enabled = !cfg.night_light.enabled;
                    let _ = cfg.save(&path);
                    night_light::get().apply_config(&cfg.night_light);
                }
            });
        }
        panel.append(&grid);

        // Wire quick toggles
        wifi_btn.connect_clicked(|_| {
            let cur = network::get().current();
            network::get().set_wifi_enabled(!cur.wifi_enabled);
        });
        {
            let weak = panel.downgrade();
            network::get().subscribe(move |n| {
                if weak.upgrade().is_none() {
                    return false;
                }
                wifi_btn.set_sensitive(n.available);
                set_active_class(&wifi_btn, n.wifi_enabled);
                wifi_sub.set_text(&n.describe());
                true
            });
        }

        bt_btn.connect_clicked(|_| {
            let cur = bluetooth::get().current();
            bluetooth::get().set_powered(!cur.powered);
        });
        {
            let weak = panel.downgrade();
            bluetooth::get().subscribe(move |b| {
                if weak.upgrade().is_none() {
                    return false;
                }
                bt_btn.set_sensitive(b.available);
                set_active_class(&bt_btn, b.powered);
                bt_sub.set_text(&b.describe());
                true
            });
        }

        {
            let n = self.notifications.clone();
            let update_dnd = Rc::new({
                let dnd_btn = dnd_btn.clone();
                let dnd_sub = dnd_sub.clone();
                let n = n.clone();
                move || {
                    let on = n.dnd();
                    set_active_class(&dnd_btn, on);
                    dnd_sub.set_text(if on { "On" } else { "Off" });
                }
            });
            update_dnd();
            dnd_btn.connect_clicked(move |_| {
                n.set_dnd(!n.dnd());
                update_dnd();
            });
        }

        {
            let osd = Rc::downgrade(&self.osd);
            prof_btn.connect_clicked(move |_| {
                if let Some(next) = power::get().cycle_profile()
                    && let Some(o) = osd.upgrade()
                {
                    o.show_power_profile(&next);
                }
            });
        }
        {
            let weak = panel.downgrade();
            let awake_btn = awake_btn.clone();
            power::get().subscribe(move |p| {
                if weak.upgrade().is_none() {
                    return false;
                }
                prof_btn.set_sensitive(p.available);
                set_active_class(&prof_btn, p.available && p.active_profile != "balanced");
                prof_sub.set_text(if p.available {
                    power::PowerState::label(&p.active_profile)
                } else {
                    "Unavailable"
                });

                set_active_class(&awake_btn, p.inhibited);
                awake_sub.set_text(if p.inhibited { "Inhibited" } else { "Off" });
                true
            });
        }
        awake_btn.connect_clicked(|_| {
            let cur = power::get().current().inhibited;
            power::get().set_inhibited(!cur);
        });

        // Volume slider
        let max_vol = self.config.borrow().widgets.audio.max_volume;
        let vol_card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).css_classes(["cc-card"]).build();
        let vol_row = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
        let mute_btn = gtk::Button::builder().css_classes(["cc-icon-btn"]).build();
        let mute_icon = gtk::Image::from_icon_name("audio-volume-high-symbolic");
        mute_icon.set_pixel_size(18);
        mute_btn.set_child(Some(&mute_icon));
        let vol_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, f64::from(max_vol.max(100)), 1.0);
        vol_scale.set_hexpand(true);
        vol_scale.set_draw_value(false);
        let vol_pct = gtk::Label::builder().width_chars(4).xalign(1.0).css_classes(["flyout-muted"]).build();
        vol_row.append(&mute_btn);
        vol_row.append(&vol_scale);
        vol_row.append(&vol_pct);
        vol_card.append(&vol_row);

        let sink_label = gtk::Label::builder()
            .css_classes(["flyout-muted"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        vol_card.append(&sink_label);

        if let Some(svc) = audio::get() {
            let s = Rc::downgrade(&svc);
            mute_btn.connect_clicked(move |_| {
                if let Some(s) = s.upgrade() {
                    s.toggle_mute();
                }
            });
            let syncing = Rc::new(Cell::new(false));
            {
                let s = Rc::downgrade(&svc);
                let syncing = syncing.clone();
                vol_scale.connect_value_changed(move |sc| {
                    if !syncing.get()
                        && let Some(s) = s.upgrade()
                    {
                        s.set_volume(sc.value().round() as u32, max_vol);
                    }
                });
            }
            let weak = panel.downgrade();
            let vol_card = vol_card.clone();
            svc.subscribe(move |a| {
                if weak.upgrade().is_none() {
                    return false;
                }
                vol_card.set_visible(a.available);
                syncing.set(true);
                vol_scale.set_value(f64::from(a.volume));
                syncing.set(false);
                vol_pct.set_text(&if a.muted { "Mute".into() } else { format!("{}%", a.volume) });
                sink_label.set_text(&a.description);
                mute_icon.set_from_gicon(&gtk4::gio::ThemedIcon::from_names(&a.icon_names()));
                true
            });
        } else {
            vol_card.set_visible(false);
        }
        panel.append(&vol_card);

        // Brightness slider (auto-hidden when no backlight device exists)
        let br_card = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).css_classes(["cc-card"]).build();
        let br_icon = gtk::Image::from_icon_name("display-brightness-symbolic");
        br_icon.set_pixel_size(18);
        let br_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 1.0, 100.0, 1.0);
        br_scale.set_hexpand(true);
        br_scale.set_draw_value(false);
        let br_pct = gtk::Label::builder().width_chars(4).xalign(1.0).css_classes(["flyout-muted"]).build();
        br_card.append(&br_icon);
        br_card.append(&br_scale);
        br_card.append(&br_pct);
        {
            let syncing = Rc::new(Cell::new(false));
            {
                let syncing = syncing.clone();
                br_scale.connect_value_changed(move |sc| {
                    if !syncing.get() {
                        brightness::get().set_percent(sc.value().round() as u32);
                    }
                });
            }
            let weak = panel.downgrade();
            let br_card = br_card.clone();
            brightness::get().subscribe(move |b| {
                if weak.upgrade().is_none() {
                    return false;
                }
                br_card.set_visible(b.available);
                syncing.set(true);
                br_scale.set_value(f64::from(b.percent));
                syncing.set(false);
                br_pct.set_text(&format!("{}%", b.percent));
                true
            });
        }
        panel.append(&br_card);

        // Mini Media Card
        let media_card = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).css_classes(["cc-card"]).visible(false).build();
        let media_info = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).build();
        let media_title = gtk::Label::builder()
            .css_classes(["cc-media-title"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let media_artist = gtk::Label::builder()
            .css_classes(["flyout-muted"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        media_info.append(&media_title);
        media_info.append(&media_artist);
        let m_prev = gtk::Button::builder().icon_name("media-skip-backward-symbolic").css_classes(["cc-icon-btn"]).build();
        let m_play = gtk::Button::builder().icon_name("media-playback-start-symbolic").css_classes(["cc-icon-btn"]).build();
        let m_next = gtk::Button::builder().icon_name("media-skip-forward-symbolic").css_classes(["cc-icon-btn"]).build();
        media_card.append(&media_info);
        media_card.append(&m_prev);
        media_card.append(&m_play);
        media_card.append(&m_next);
        {
            let mpris_svc = mpris::get();
            for (b, f) in [
                (&m_prev, (|s: &mpris::Service| s.previous()) as fn(&mpris::Service)),
                (&m_play, |s| s.play_pause()),
                (&m_next, |s| s.next()),
            ] {
                let s = Rc::downgrade(&mpris_svc);
                b.connect_clicked(move |_| {
                    if let Some(s) = s.upgrade() {
                        f(&s);
                    }
                });
            }
            let weak = panel.downgrade();
            let media_card = media_card.clone();
            mpris_svc.subscribe(move |m| {
                if weak.upgrade().is_none() {
                    return false;
                }
                let Some(p) = &m.current else {
                    media_card.set_visible(false);
                    return true;
                };
                media_card.set_visible(true);
                media_title.set_text(&p.label());
                media_artist.set_text(&p.identity);
                m_play.set_icon_name(if p.playback == mpris::Playback::Playing {
                    "media-playback-pause-symbolic"
                } else {
                    "media-playback-start-symbolic"
                });
                true
            });
        }
        panel.append(&media_card);

        // Bottom Status Strip (clickable CPU, RAM, Battery pills)
        let status_row = gtk::Box::builder().spacing(6).build();
        let mem = read_mem_snapshot();
        let mem_pct = if mem.total_kb > 0 {
            100.0 * mem.used_kb as f64 / mem.total_kb as f64
        } else {
            0.0
        };
        let cpu_pill = gtk::Button::builder().label("System").css_classes(["cc-pill"]).hexpand(true).build();
        let ram_pill = gtk::Button::builder()
            .label(format!("RAM {mem_pct:.0}%"))
            .css_classes(["cc-pill"])
            .hexpand(true)
            .build();
        let bat_pill = gtk::Button::builder().css_classes(["cc-pill"]).hexpand(true).visible(false).build();
        {
            let weak = Rc::downgrade(self);
            let mon = mon_name.clone();
            cpu_pill.connect_clicked(move |_| {
                if let Some(cc) = weak.upgrade() {
                    let flyout = cc.flyout.clone();
                    cc.close();
                    system::open_flyout(&flyout, &mon, cls_config::Edge::Top, SystemTab::Cpu);
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            let mon = mon_name.clone();
            ram_pill.connect_clicked(move |_| {
                if let Some(cc) = weak.upgrade() {
                    let flyout = cc.flyout.clone();
                    cc.close();
                    system::open_flyout(&flyout, &mon, cls_config::Edge::Top, SystemTab::Memory);
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            let mon = mon_name.clone();
            bat_pill.connect_clicked(move |_| {
                if let Some(cc) = weak.upgrade() {
                    let flyout = cc.flyout.clone();
                    let osd = Rc::downgrade(&cc.osd);
                    cc.close();
                    crate::widgets::battery::open_flyout(&flyout, osd, &mon, cls_config::Edge::Top);
                }
            });
        }
        {
            let weak = panel.downgrade();
            let bat_pill = bat_pill.clone();
            battery::get().subscribe(move |b| {
                if weak.upgrade().is_none() {
                    return false;
                }
                bat_pill.set_visible(b.present);
                if b.present {
                    bat_pill.set_label(&format!("Bat {:.0}%", b.percent));
                }
                true
            });
        }
        status_row.append(&cpu_pill);
        status_row.append(&ram_pill);
        status_row.append(&bat_pill);
        panel.append(&status_row);

        window.set_child(Some(&panel));

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(cc) = weak.upgrade() {
                    cc.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);

        window.present();
        let w_weak = window.downgrade();
        glib::timeout_add_local_once(std::time::Duration::from_millis(16), move || {
            if let Some(w) = w_weak.upgrade() {
                w.remove_css_class("entering");
                w.queue_draw();
            }
        });
        *self.window.borrow_mut() = Some(window);
    }
}

fn quick_toggle(icon_name: &str, title: &str) -> (gtk::Button, gtk::Label) {
    let btn = gtk::Button::builder().css_classes(["cc-toggle"]).build();
    let row = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
    let icon = gtk::Image::from_icon_name(icon_name);
    icon.set_pixel_size(18);
    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(1).hexpand(true).build();
    let title_lbl = gtk::Label::builder()
        .label(title)
        .css_classes(["cc-toggle-title"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let sub_lbl = gtk::Label::builder()
        .css_classes(["cc-toggle-sub"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    col.append(&title_lbl);
    col.append(&sub_lbl);
    row.append(&icon);
    row.append(&col);
    btn.set_child(Some(&row));
    (btn, sub_lbl)
}

fn set_active_class(w: &impl IsA<gtk::Widget>, active: bool) {
    if active {
        w.add_css_class("active");
    } else {
        w.remove_css_class("active");
    }
}
