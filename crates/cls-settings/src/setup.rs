//! First-time setup wizard (`cls setup` / `cls-settings --setup`).
//!
//! Guides users through CLS's features and lets them configure their wallpaper, colour
//! scheme (or Matugen), rounding & transparency, bar & dock, desktop essentials, and
//! Hyprland integration on a draft `Config` with a live desktop preview. Nothing is written
//! to disk until the user clicks **Finish & Apply**.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use cls_config::presets::{self, THEMES};
use cls_config::{
    AnimationEffect, Bar, BarStyle, Config, Density, Dock, DockHide, Edge, MatugenScheme, OverviewPreviewMode,
    Renderer, ThemeMode, WallpaperTransition, WidgetKind, WidgetStyle, WorkspaceAnimation, bundled_wallpapers,
};
use gio_unix::DesktopAppInfo;
use gtk4 as gtk;
use gtk4::{gdk, gdk_pixbuf::Pixbuf, gio, glib};

use crate::appearance::{draw_preview, parse_rgba, rounded_rect, title_case};
use crate::pages::sibling;
use crate::theme_mode;

const SETUP_APP_ID: &str = "dev.cls.Setup";
const TOTAL_STEPS: usize = 6;
const PREVIEW_H: i32 = 175;

const STEP_TITLES: [&str; TOTAL_STEPS] = [
    "Welcome to CLS",
    "Wallpaper and Colours",
    "Style and Motion",
    "Bar and Dock",
    "Desktop and Hyprland",
    "Ready to Go",
];

const BROWSER_MIMES: &[&str] = &["x-scheme-handler/http", "x-scheme-handler/https", "text/html", "application/xhtml+xml"];
const FILE_MGR_MIMES: &[&str] = &["inode/directory"];

/// Marker written to `$XDG_STATE_HOME/cls/setup-done` once the user finishes or skips setup.
pub fn setup_done_path() -> PathBuf {
    cls_config::state_dir().join("setup-done")
}

fn mark_setup_done() {
    let path = setup_done_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, format!("{}\n", env!("CARGO_PKG_VERSION")));
}

/// Launch the standalone Setup Wizard window (`cls-settings --setup` / `cls setup`).
pub fn run() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(SETUP_APP_ID).build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        build_window(app);
    });
    app.run_with_args::<&str>(&[])
}

/// Shared mutable wizard state (held in memory until Finish).
#[derive(Clone)]
struct WizardState {
    inner: Rc<WizardInner>,
}

struct WizardInner {
    config: RefCell<Config>,
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    /// Optional default-app changes to write on Finish.
    pending_terminal: RefCell<Option<(String, String)>>, // (desktop_id, terminal_prefix)
    pending_browser: RefCell<Option<gio::AppInfo>>,
    pending_file_mgr: RefCell<Option<gio::AppInfo>>,
    auto_link_themes: Cell<bool>,
    open_settings_after: Cell<bool>,
    /// Preview redraw callbacks registered by steps.
    listeners: RefCell<Vec<Box<dyn Fn() -> bool>>>,
    /// Cached wallpaper pixbuf shared across all live preview areas.
    cached_wall: Rc<RefCell<(Option<PathBuf>, Option<Pixbuf>)>>,
}

impl WizardState {
    fn get<T>(&self, f: impl FnOnce(&Config) -> T) -> T {
        f(&self.inner.config.borrow())
    }

    fn edit(&self, f: impl FnOnce(&mut Config)) {
        {
            let mut cfg = self.inner.config.borrow_mut();
            f(&mut cfg);
            theme_mode::apply_theme(&cfg);
        }
        self.notify();
    }

    fn on_change(&self, f: impl Fn() -> bool + 'static) {
        self.inner.listeners.borrow_mut().push(Box::new(f));
    }

    fn notify(&self) {
        self.inner.listeners.borrow_mut().retain(|f| f());
    }

    fn toast(&self, msg: &str) {
        self.inner.toasts.add_toast(adw::Toast::new(msg));
    }

    fn make_preview(&self) -> gtk::DrawingArea {
        let area = gtk::DrawingArea::builder()
            .content_height(PREVIEW_H)
            .hexpand(true)
            .css_classes(["card"])
            .build();
        let st = self.clone();
        area.set_draw_func(move |_, cr, w, h| {
            let cfg = st.get(|c| c.clone());
            draw_preview(cr, w, h, &cfg, &st.inner.cached_wall);
        });
        let weak = area.downgrade();
        self.on_change(move || {
            let Some(a) = weak.upgrade() else { return false };
            a.queue_draw();
            true
        });
        area
    }
}

fn build_window(app: &adw::Application) {
    let path = cls_config::config_path();
    let mut config = Config::load(&path).map(|(c, _)| c).unwrap_or_default();
    if config.bars.is_empty() {
        config.bars.push(Bar::default());
    }
    // Pre-select the first bundled starter wallpaper if none is set yet so the preview & Matugen
    // have a concrete path ready.
    if config.wallpaper.default.trim().is_empty()
        && let Some(first) = cls_config::default_bundled_wallpaper()
    {
        config.wallpaper.default = first.to_string_lossy().into_owned();
    }
    theme_mode::apply_theme(&config);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("CLS Setup")
        .default_width(860)
        .default_height(680)
        .width_request(360)
        .build();

    let toasts = adw::ToastOverlay::new();
    let state = WizardState {
        inner: Rc::new(WizardInner {
            config: RefCell::new(config),
            window: window.clone(),
            toasts: toasts.clone(),
            pending_terminal: RefCell::new(None),
            pending_browser: RefCell::new(None),
            pending_file_mgr: RefCell::new(None),
            auto_link_themes: Cell::new(true),
            open_settings_after: Cell::new(false),
            listeners: RefCell::new(Vec::new()),
            cached_wall: Rc::new(RefCell::new((None, None))),
        }),
    };

    let root = adw::ToolbarView::new();

    // Header bar with dynamic step title + progress label
    let title_widget = adw::WindowTitle::new(STEP_TITLES[0], "Step 1 of 6");
    let header = adw::HeaderBar::builder().title_widget(&title_widget).build();
    let skip_btn = gtk::Button::builder().label("Skip").css_classes(["flat"]).build();
    {
        let win = window.downgrade();
        skip_btn.connect_clicked(move |_| {
            mark_setup_done();
            if let Some(w) = win.upgrade() {
                w.close();
            }
        });
    }
    header.pack_end(&skip_btn);
    root.add_top_bar(&header);

    // Thin progress bar below header
    let progress = gtk::ProgressBar::builder()
        .fraction(1.0 / TOTAL_STEPS as f64)
        .css_classes(["osd"])
        .build();
    root.add_top_bar(&progress);

    // Main page stack
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::SlideLeftRight)
        .transition_duration(220)
        .hexpand(true)
        .vexpand(true)
        .build();

    let summary_refresh: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    stack.add_named(&step_welcome(), Some("step-0"));
    stack.add_named(&step_wallpaper_colors(&state), Some("step-1"));
    stack.add_named(&step_style(&state), Some("step-2"));
    stack.add_named(&step_bar_dock(&state), Some("step-3"));
    stack.add_named(&step_essentials(&state), Some("step-4"));
    let (summary_page, refresh_summary) = step_summary(&state);
    *summary_refresh.borrow_mut() = Some(refresh_summary);
    stack.add_named(&summary_page, Some("step-5"));

    // Bottom navigation bar
    let footer = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .margin_top(10)
        .margin_bottom(12)
        .margin_start(18)
        .margin_end(18)
        .build();
    let back_btn = gtk::Button::builder().label("Back").sensitive(false).build();
    let step_dots = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    let mut dot_labels = Vec::new();
    for i in 0..TOTAL_STEPS {
        let dot = gtk::Button::builder()
            .label(format!("{}", i + 1))
            .css_classes(if i == 0 { &["circular", "suggested-action"][..] } else { &["circular", "flat"][..] })
            .tooltip_text(STEP_TITLES[i])
            .build();
        dot.set_width_request(28);
        dot.set_height_request(28);
        step_dots.append(&dot);
        dot_labels.push(dot);
    }
    let next_btn = gtk::Button::builder()
        .label("Next")
        .css_classes(["suggested-action"])
        .build();

    footer.append(&back_btn);
    footer.append(&step_dots);
    footer.append(&next_btn);
    root.add_bottom_bar(&footer);

    let current_step = Rc::new(Cell::new(0usize));
    let go_to_step: Rc<dyn Fn(usize)> = {
        let current_step = current_step.clone();
        let stack = stack.clone();
        let title_widget = title_widget.clone();
        let progress = progress.clone();
        let back_btn = back_btn.clone();
        let next_btn = next_btn.clone();
        let dot_labels = dot_labels.clone();
        let summary_refresh = summary_refresh.clone();
        Rc::new(move |target: usize| {
            let target = target.min(TOTAL_STEPS - 1);
            current_step.set(target);
            if target == TOTAL_STEPS - 1
                && let Some(rf) = summary_refresh.borrow().as_ref()
            {
                rf();
            }
            stack.set_visible_child_name(&format!("step-{target}"));
            title_widget.set_title(STEP_TITLES[target]);
            title_widget.set_subtitle(&format!("Step {} of {TOTAL_STEPS}", target + 1));
            progress.set_fraction((target + 1) as f64 / TOTAL_STEPS as f64);
            back_btn.set_sensitive(target > 0);
            next_btn.set_label(if target == TOTAL_STEPS - 1 { "Finish & Apply" } else { "Next" });
            for (i, dot) in dot_labels.iter().enumerate() {
                if i == target {
                    dot.add_css_class("suggested-action");
                    dot.remove_css_class("flat");
                } else {
                    dot.remove_css_class("suggested-action");
                    dot.add_css_class("flat");
                }
            }
        })
    };

    for (i, dot) in dot_labels.iter().enumerate() {
        let go = go_to_step.clone();
        dot.connect_clicked(move |_| go(i));
    }
    {
        let current = current_step.clone();
        let go = go_to_step.clone();
        back_btn.connect_clicked(move |_| {
            let cur = current.get();
            if cur > 0 {
                go(cur - 1);
            }
        });
    }
    {
        let current = current_step.clone();
        let go = go_to_step.clone();
        let state = state.clone();
        next_btn.connect_clicked(move |_| {
            let cur = current.get();
            if cur + 1 < TOTAL_STEPS {
                go(cur + 1);
            } else {
                finish_and_apply(&state);
            }
        });
    }

    root.set_content(Some(&stack));
    toasts.set_child(Some(&root));
    window.set_content(Some(&toasts));
    window.present();
}

// ---------------------------------------------------------------------------------------
// Step 1: Welcome, Features & Environment Check
// ---------------------------------------------------------------------------------------

fn step_welcome() -> gtk::ScrolledWindow {
    let page = adw::PreferencesPage::new();

    // Hero banner
    let hero = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(6)
        .margin_bottom(8)
        .halign(gtk::Align::Center)
        .build();
    let icon = gtk::Image::builder()
        .icon_name("preferences-desktop-display-symbolic")
        .pixel_size(48)
        .build();
    let heading = gtk::Label::builder()
        .label("Welcome to CLS")
        .css_classes(["title-1"])
        .build();
    let sub = gtk::Label::builder()
        .label(
            "Coasting Larp Shell — a fast, low-memory Hyprland desktop shell written in Rust + GTK4.\n\
             Let's set up your wallpaper, colours, bar, dock, and desktop essentials in a minute.\n\
             You can re-run this wizard anytime with `cls setup`.",
        )
        .justify(gtk::Justification::Center)
        .wrap(true)
        .css_classes(["dim-label"])
        .build();
    hero.append(&icon);
    hero.append(&heading);
    hero.append(&sub);
    let hero_group = adw::PreferencesGroup::new();
    hero_group.add(&hero);
    page.add(&hero_group);

    // Feature tour
    let feat_group = adw::PreferencesGroup::builder()
        .title("What's included")
        .description("Everything works out of the box and can be customized anytime in CLS Settings (SUPER + ,).")
        .build();
    let features = [
        ("view-grid-symbolic", "App Launcher (SUPER + Space)", "Fuzzy app search, inline math calculator (= 2+2), shell runner (&gt; cmd), and quick actions (? query)."),
        ("preferences-desktop-multitasking-symbolic", "Workspace Overview (SUPER + Tab) and Workspaces (SUPER + 1–9)", "Live window previews with drag-and-drop between workspaces, niri-style per-monitor 1–9 workspaces, spring animations, and Alt-Tab switcher."),
        ("focus-top-bar-symbolic", "Modular Bars, Dock and Live Flyouts", "Bars on any edge, optional intellihide dock, Control Center, and theme-matched Clock, CPU/RAM/VRAM, Audio, Network, Bluetooth and Battery flyouts."),
        ("preferences-system-notifications-symbolic", "Notifications, Clipboard, Screenshots and Notepad", "Built-in notification daemon (SUPER + N), lazy disk-backed clipboard history (SUPER + V), instant screenshots to clipboard (SUPER + Shift + S / Print), and scratch notepad (SUPER + Shift + N)."),
        ("preferences-desktop-wallpaper-symbolic", "Wallpaper Transitions, Process Monitor and Hardware OSDs", "Content-aware GPU wallpaper transitions, Wallpaper Dash (SUPER + Y), separated RAM/VRAM Process Monitor (SUPER + M), Audio and Network settings, and OSDs for volume, brightness, kbd backlight, camera, airplane mode, touchpad, Caps Lock and Fn Lock."),
    ];
    for (ico, title, desc) in features {
        let row = adw::ActionRow::builder().title(title).subtitle(desc).build();
        row.add_prefix(&gtk::Image::from_icon_name(ico));
        feat_group.add(&row);
    }
    page.add(&feat_group);

    // Environment readiness check
    let check_group = adw::PreferencesGroup::builder()
        .title("System check")
        .description("Detected Hyprland and desktop services on this machine.")
        .build();
    for (title, detail, ok) in run_system_checks() {
        let row = adw::ActionRow::builder().title(&title).subtitle(&detail).build();
        let status_icon = gtk::Image::from_icon_name(if ok {
            "emblem-ok-symbolic"
        } else {
            "dialog-information-symbolic"
        });
        status_icon.add_css_class(if ok { "success" } else { "dim-label" });
        row.add_suffix(&status_icon);
        check_group.add(&row);
    }
    page.add(&check_group);

    scrolled(&page)
}

fn run_system_checks() -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    let hypr_loaded = cls_hypr::request("repl return _G.cls ~= nil").ok().map(|r| r.trim() == "true");
    match hypr_loaded {
        Some(true) => out.push(("Hyprland Lua IPC".into(), "Connected and cls.lua is loaded".into(), true)),
        Some(false) => out.push((
            "Hyprland Lua IPC".into(),
            "Connected — add the cls.lua loader in Step 5 to enable keybinds and blur".into(),
            false,
        )),
        None => out.push((
            "Hyprland Lua IPC".into(),
            "Hyprland not detected right now (you can still finish setup now)".into(),
            false,
        )),
    }
    let has_matugen = cmd_exists("matugen");
    out.push((
        "Matugen (dynamic wallpaper colours)".into(),
        if has_matugen {
            "Installed — wallpaper colour extraction is ready".into()
        } else {
            "Optional — install `matugen` to derive colours from your wallpaper".into()
        },
        has_matugen,
    ));
    let has_nm = service_active("NetworkManager") || cmd_exists("nmcli");
    let has_pw = cmd_exists("pactl") || cmd_exists("pipewire");
    let has_bt = cmd_exists("bluetoothctl");
    let has_br = cmd_exists("brightnessctl");
    out.push((
        "Desktop services".into(),
        format!(
            "Audio: {} · NetworkManager: {} · Bluetooth: {} · Brightness: {}",
            yes_no(has_pw),
            yes_no(has_nm),
            yes_no(has_bt),
            yes_no(has_br)
        ),
        has_pw && has_nm,
    ));
    let locker = ["hyprlock", "swaylock", "gtklock"].into_iter().find(|b| cmd_exists(b));
    out.push((
        "Screen locker".into(),
        match locker {
            Some(l) => format!("Found `{l}`"),
            None => "Optional — install `hyprlock` for screen locking".into(),
        },
        locker.is_some(),
    ));
    let polkit = detect_polkit_agent();
    out.push((
        "Polkit authentication agent".into(),
        match polkit {
            Some(p) => format!("Detected ({p})"),
            None => "Not running yet — cls.lua auto-starts polkit-gnome automatically on Hyprland reload".into(),
        },
        polkit.is_some(),
    ));
    let has_greeter = std::path::Path::new("/usr/local/bin/cls-greeter").exists() || cmd_exists("cls-greeter");
    out.push((
        "Login greeter (cls-greeter)".into(),
        if has_greeter {
            "Installed — boot login screen theme syncs automatically with your CLS palette".into()
        } else {
            "Optional — install via install.sh or `cls greeter config` for a CLS boot login screen".into()
        },
        has_greeter,
    ));
    out
}

fn yes_no(b: bool) -> &'static str {
    if b { "ok" } else { "optional" }
}

fn cmd_exists(bin: &str) -> bool {
    glib::find_program_in_path(bin).is_some()
}

fn service_active(unit: &str) -> bool {
    std::process::Command::new("systemctl")
        .args(["is-active", "--quiet", unit])
        .status()
        .is_ok_and(|s| s.success())
}

fn detect_polkit_agent() -> Option<&'static str> {
    const AGENTS: [&str; 5] = [
        "polkit-gnome-authentication-agent-1",
        "hyprpolkitagent",
        "polkit-kde-authentication-agent-1",
        "lxpolkit",
        "xfce-polkit",
    ];
    for agent in AGENTS {
        if std::process::Command::new("pgrep")
            .args(["-f", agent])
            .status()
            .is_ok_and(|s| s.success())
        {
            return Some(agent);
        }
    }
    None
}

// ---------------------------------------------------------------------------------------
// Step 2: Wallpaper & Colours (4 preset wallpapers, Matugen toggle, Preset colour schemes)
// ---------------------------------------------------------------------------------------

fn step_wallpaper_colors(state: &WizardState) -> gtk::ScrolledWindow {
    let page = adw::PreferencesPage::new();

    // Live preview
    let prev_group = adw::PreferencesGroup::builder()
        .title("Wallpaper")
        .description("Pick one of the four bundled starter wallpapers or choose your own image.")
        .build();
    prev_group.add(&state.make_preview());

    let bundled = bundled_wallpapers();
    let thumbs_btns: Rc<RefCell<Vec<(PathBuf, gtk::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    if !bundled.is_empty() {
        let strip = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(false)
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(4)
            .column_spacing(10)
            .row_spacing(10)
            .margin_top(10)
            .build();
        let active_path = theme_mode::active_wallpaper_path(&state.get(|c| c.clone()));
        for path in &bundled {
            let btn = gtk::Button::builder().css_classes(["flat"]).build();
            let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
            let pic = gtk::Picture::builder()
                .content_fit(gtk::ContentFit::Cover)
                .can_shrink(true)
                .width_request(140)
                .height_request(78)
                .build();
            if let Ok(pb) = Pixbuf::from_file_at_scale(path, 280, 156, true) {
                pic.set_paintable(Some(&gdk::Texture::for_pixbuf(&pb)));
            }
            let frame = gtk::Frame::builder().child(&pic).build();
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Wallpaper").replace('-', " ");
            let lbl = gtk::Label::builder()
                .label(title_case(&stem))
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["caption"])
                .build();
            col.append(&frame);
            col.append(&lbl);
            btn.set_child(Some(&col));
            if active_path.as_ref() == Some(path) {
                btn.add_css_class("suggested-action");
            }
            thumbs_btns.borrow_mut().push((path.clone(), btn.clone()));
            let child = gtk::FlowBoxChild::builder().focusable(false).child(&btn).build();
            strip.insert(&child, -1);
        }
        for (path, btn) in thumbs_btns.borrow().iter() {
            let path = path.clone();
            let state = state.clone();
            let all = thumbs_btns.clone();
            btn.connect_clicked(move |_| {
                let p_str = path.to_string_lossy().into_owned();
                state.edit(|c| c.wallpaper.default = p_str.clone());
                for (op, ob) in all.borrow().iter() {
                    if *op == path {
                        ob.add_css_class("suggested-action");
                    } else {
                        ob.remove_css_class("suggested-action");
                    }
                }
            });
        }
        prev_group.add(&strip);
    }

    // Custom wallpaper picker
    let custom_row = adw::ActionRow::builder()
        .title("Custom wallpaper")
        .subtitle(state.get(|c| {
            if c.wallpaper.default.is_empty() {
                "Using bundled default".into()
            } else {
                c.wallpaper.default.clone()
            }
        }))
        .build();
    let pick_btn = gtk::Button::builder().label("Browse…").valign(gtk::Align::Center).build();
    {
        let state = state.clone();
        let custom_row = custom_row.clone();
        let thumbs = thumbs_btns.clone();
        pick_btn.connect_clicked(move |_| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Images"));
            filter.add_mime_type("image/*");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            let dialog = gtk::FileDialog::builder().title("Choose a wallpaper").filters(&filters).build();
            let state2 = state.clone();
            let row2 = custom_row.clone();
            let thumbs2 = thumbs.clone();
            dialog.open(Some(&state.inner.window), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res
                    && let Some(path) = file.path()
                {
                    let p_str = path.to_string_lossy().into_owned();
                    state2.edit(|c| c.wallpaper.default = p_str.clone());
                    row2.set_subtitle(&p_str);
                    for (op, ob) in thumbs2.borrow().iter() {
                        if *op == path {
                            ob.add_css_class("suggested-action");
                        } else {
                            ob.remove_css_class("suggested-action");
                        }
                    }
                }
            });
        });
    }
    custom_row.add_suffix(&pick_btn);
    {
        let state_w = state.clone();
        let row_w = custom_row.downgrade();
        state.on_change(move || {
            let Some(r) = row_w.upgrade() else { return false };
            let cur = state_w.get(|c| c.wallpaper.default.clone());
            if !cur.is_empty() {
                r.set_subtitle(&cur);
            }
            true
        });
    }
    prev_group.add(&custom_row);

    const WALL_TRANS: [(WallpaperTransition, &str); 5] = [
        (WallpaperTransition::FocusBloom, "Focus bloom (content-aware)"),
        (WallpaperTransition::FocusMorph, "Focus morph (pan and blur)"),
        (WallpaperTransition::FocusWipe, "Focus wipe (directional)"),
        (WallpaperTransition::Crossfade, "Crossfade"),
        (WallpaperTransition::None, "None (instant)"),
    ];
    let wt_labels: Vec<&str> = WALL_TRANS.iter().map(|(_, l)| *l).collect();
    let cur_wt = WALL_TRANS
        .iter()
        .position(|(t, _)| *t == state.get(|c| c.wallpaper.transition))
        .unwrap_or(0);
    let wt_row = adw::ComboRow::builder()
        .title("Wallpaper transition")
        .subtitle("Content-aware transitions track each image's visual focal point")
        .model(&gtk::StringList::new(&wt_labels))
        .selected(cur_wt as u32)
        .build();
    {
        let state = state.clone();
        wt_row.connect_selected_notify(move |r| {
            if let Some((t, _)) = WALL_TRANS.get(r.selected() as usize) {
                state.edit(|c| c.wallpaper.transition = *t);
            }
        });
    }
    prev_group.add(&wt_row);
    page.add(&prev_group);

    // Theme mode + Matugen
    let col_group = adw::PreferencesGroup::builder()
        .title("Colour mode and Matugen")
        .description("Extract Material You colours automatically from your wallpaper, or choose a built-in colour scheme below.")
        .build();

    let mode_row = adw::ActionRow::builder()
        .title("Theme mode")
        .subtitle(theme_mode::mode_status_label(&state.get(|c| c.clone())))
        .build();
    let linked = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .hexpand(true)
        .margin_top(6)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .css_classes(["linked"])
        .build();
    let cur_mode = state.get(|c| c.theme.mode);
    let mut first_btn: Option<gtk::ToggleButton> = None;
    for (m, label) in ThemeMode::ALL {
        let btn = gtk::ToggleButton::builder().label(label).hexpand(true).active(m == cur_mode).build();
        if let Some(first) = first_btn.as_ref() {
            btn.set_group(Some(first));
        } else {
            first_btn = Some(btn.clone());
        }
        let state = state.clone();
        let mode_row = mode_row.clone();
        btn.connect_toggled(move |b| {
            if b.is_active() {
                state.edit(|c| c.theme.mode = m);
                mode_row.set_subtitle(&theme_mode::mode_status_label(&state.get(|c| c.clone())));
            }
        });
        linked.append(&btn);
    }
    let mode_btns_row = adw::PreferencesRow::builder().activatable(false).focusable(false).build();
    mode_btns_row.set_child(Some(&linked));
    col_group.add(&mode_row);
    col_group.add(&mode_btns_row);

    let has_matugen = cmd_exists("matugen");
    let matugen_switch = adw::SwitchRow::builder()
        .title("Extract colours from wallpaper (Matugen)")
        .subtitle(if has_matugen {
            "Automatically updates CLS palette and Hyprland borders whenever your wallpaper changes"
        } else {
            "`matugen` is not installed on PATH — install it later, or pick a static scheme below"
        })
        .active(state.get(|c| c.matugen.enabled))
        .build();
    let matugen_opts_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .visible(state.get(|c| c.matugen.enabled))
        .build();

    let scheme_labels: Vec<&str> = MatugenScheme::ALL.iter().map(|(_, l)| *l).collect();
    let cur_scheme = MatugenScheme::ALL
        .iter()
        .position(|(s, _)| *s == state.get(|c| c.matugen.scheme))
        .unwrap_or(0);
    let scheme_row = adw::ComboRow::builder()
        .title("Matugen palette style")
        .model(&gtk::StringList::new(&scheme_labels))
        .selected(cur_scheme as u32)
        .build();
    {
        let state = state.clone();
        scheme_row.connect_selected_notify(move |r| {
            if let Some((s, _)) = MatugenScheme::ALL.get(r.selected() as usize) {
                state.edit(|c| c.matugen.scheme = *s);
            }
        });
    }
    let borders_row = adw::SwitchRow::builder()
        .title("Tint Hyprland window borders")
        .subtitle("Apply Matugen accent colours to active and inactive window borders")
        .active(state.get(|c| c.matugen.hyprland_borders))
        .build();
    {
        let state = state.clone();
        borders_row.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| c.matugen.hyprland_borders = v);
        });
    }
    matugen_opts_box.append(&scheme_row);
    matugen_opts_box.append(&borders_row);

    col_group.add(&matugen_switch);
    col_group.add(&matugen_opts_box);
    page.add(&col_group);

    // Built-in colour schemes (when not using Matugen, or to pick a fallback)
    let schemes_group = adw::PreferencesGroup::builder()
        .title("Built-in colour schemes")
        .description("Used when Matugen is off (clicking a scheme switches Matugen off and previews it live).")
        .build();
    let scheme_flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .activate_on_single_click(false)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(4)
        .column_spacing(8)
        .row_spacing(8)
        .margin_top(6)
        .build();
    let scheme_btns: Rc<RefCell<Vec<(&'static str, gtk::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for theme in THEMES {
        let btn = gtk::Button::builder().css_classes(["card"]).build();
        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(10)
            .margin_end(10)
            .valign(gtk::Align::Center)
            .build();
        let swatch = gtk::DrawingArea::builder().content_width(36).content_height(24).build();
        let surf = parse_rgba(theme.surface);
        let prim = parse_rgba(theme.primary);
        swatch.set_draw_func(move |_, cr, w, h| {
            let (wf, hf) = (f64::from(w), f64::from(h));
            rounded_rect(cr, 1.0, 1.0, wf - 2.0, hf - 2.0, 6.0);
            cr.set_source_rgba(surf.red().into(), surf.green().into(), surf.blue().into(), 1.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(prim.red().into(), prim.green().into(), prim.blue().into(), 0.7);
            cr.set_line_width(1.2);
            let _ = cr.stroke();
            cr.arc(wf * 0.68, hf * 0.5, 6.5, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(prim.red().into(), prim.green().into(), prim.blue().into(), 1.0);
            let _ = cr.fill();
        });
        let name = gtk::Label::builder()
            .label(theme.name)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .hexpand(true)
            .build();
        row.append(&swatch);
        row.append(&name);
        btn.set_child(Some(&row));

        let is_active = state.get(|c| !c.matugen.enabled && c.theme.primary == theme.primary && c.theme.surface == theme.surface);
        if is_active {
            btn.add_css_class("suggested-action");
        }
        scheme_btns.borrow_mut().push((theme.id, btn.clone()));
        let child = gtk::FlowBoxChild::builder().focusable(false).child(&btn).build();
        scheme_flow.insert(&child, -1);
    }

    for (theme, (_, btn)) in THEMES.iter().zip(scheme_btns.borrow().iter()) {
        let theme = *theme;
        let state = state.clone();
        let matugen_switch = matugen_switch.clone();
        let matugen_opts_box = matugen_opts_box.clone();
        let all = scheme_btns.clone();
        btn.connect_clicked(move |_| {
            state.edit(|c| {
                presets::apply_theme(c, &theme);
                c.matugen.enabled = false;
                if theme.id == "light" {
                    c.theme.mode = ThemeMode::Light;
                } else if c.theme.mode == ThemeMode::Light {
                    c.theme.mode = ThemeMode::Dark;
                }
            });
            matugen_switch.set_active(false);
            matugen_opts_box.set_visible(false);
            for (id, b) in all.borrow().iter() {
                if *id == theme.id {
                    b.add_css_class("suggested-action");
                } else {
                    b.remove_css_class("suggested-action");
                }
            }
        });
    }

    {
        let state = state.clone();
        let matugen_opts_box = matugen_opts_box.clone();
        let all = scheme_btns.clone();
        matugen_switch.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| c.matugen.enabled = v);
            matugen_opts_box.set_visible(v);
            if v {
                for (_, b) in all.borrow().iter() {
                    b.remove_css_class("suggested-action");
                }
            }
        });
    }

    schemes_group.add(&scheme_flow);
    page.add(&schemes_group);

    scrolled(&page)
}

// ---------------------------------------------------------------------------------------
// Step 3: Rounding & Transparency (plus Blur, Shadows, Density, Animations)
// ---------------------------------------------------------------------------------------

fn step_style(state: &WizardState) -> gtk::ScrolledWindow {
    let page = adw::PreferencesPage::new();

    let prev_group = adw::PreferencesGroup::builder()
        .title("Rounding and transparency")
        .description("Adjust corners, translucency, blur, and motion. Changes preview live on the card and this window.")
        .build();
    prev_group.add(&state.make_preview());
    page.add(&prev_group);

    // Rounding
    let round_group = adw::PreferencesGroup::builder().title("Corners and rounding").build();
    let radius_adj = gtk::Adjustment::new(f64::from(state.get(|c| c.theme.radius)), 0.0, 28.0, 1.0, 4.0, 0.0);
    let radius_row = adw::SpinRow::builder()
        .title("Corner radius")
        .subtitle("Pixels for bars, panels, flyouts and cards (0 = sharp, 14 = default)")
        .adjustment(&radius_adj)
        .digits(0)
        .build();
    {
        let state = state.clone();
        radius_row.connect_value_notify(move |r| {
            let v = r.value().round() as u32;
            state.edit(|c| {
                c.theme.radius = v;
                c.greeter.square_corners = v == 0;
                for b in &mut c.bars {
                    b.square_corners = v == 0;
                }
            });
        });
    }
    // Quick rounding presets
    let round_presets = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .margin_top(6)
        .margin_bottom(8)
        .margin_start(10)
        .margin_end(10)
        .homogeneous(true)
        .build();
    for (label, px) in [("Sharp (0)", 0u32), ("Subtle (8)", 8), ("Rounded (14)", 14), ("Soft (20)", 20)] {
        let btn = gtk::Button::builder().label(label).build();
        let radius_row = radius_row.clone();
        btn.connect_clicked(move |_| radius_row.set_value(f64::from(px)));
        round_presets.append(&btn);
    }
    let round_preset_row = adw::PreferencesRow::builder().activatable(false).focusable(false).build();
    round_preset_row.set_child(Some(&round_presets));

    let pill_switch = adw::SwitchRow::builder()
        .title("Full pill chips")
        .subtitle("Round workspace indicators and badges into full capsules")
        .active(state.get(|c| c.theme.pill_radius >= 900))
        .build();
    {
        let state = state.clone();
        pill_switch.connect_active_notify(move |s| {
            let pill = s.is_active();
            state.edit(|c| c.theme.pill_radius = if pill { 999 } else { c.theme.radius.min(12) });
        });
    }
    round_group.add(&radius_row);
    round_group.add(&round_preset_row);
    round_group.add(&pill_switch);
    page.add(&round_group);

    // Transparency & blur
    let trans_group = adw::PreferencesGroup::builder().title("Transparency and blur").build();

    let bar_op_val = state.get(|c| c.bars.first().map(|b| f64::from(b.opacity)).unwrap_or(0.55));
    let bar_op_row = slider_row(
        "Bar opacity",
        "Lower values let more wallpaper blur show through the bar",
        bar_op_val,
        (0.0, 1.0, 0.05),
        {
            let state = state.clone();
            move |v| {
                state.edit(|c| {
                    for b in &mut c.bars {
                        b.opacity = v as f32;
                    }
                });
            }
        },
    );
    let panel_op_row = slider_row(
        "Panel and overlay opacity",
        "Control center, launcher, flyouts, notifications and settings window",
        f64::from(state.get(|c| c.theme.panel_opacity)),
        (0.30, 1.0, 0.05),
        {
            let state = state.clone();
            move |v| state.edit(|c| c.theme.panel_opacity = v as f32)
        },
    );

    let blur_switch = adw::SwitchRow::builder()
        .title("Blur behind CLS surfaces")
        .subtitle("Generates Hyprland layer blur rules for bars, docks, launcher and flyouts")
        .active(state.get(|c| c.hyprland.blur))
        .build();
    {
        let state = state.clone();
        blur_switch.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| c.hyprland.blur = v);
        });
    }
    let shadow_switch = adw::SwitchRow::builder()
        .title("Drop shadows")
        .subtitle("Soft shadows behind floating panels, OSD and flyouts")
        .active(state.get(|c| c.theme.shadow))
        .build();
    {
        let state = state.clone();
        shadow_switch.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| c.theme.shadow = v);
        });
    }

    trans_group.add(&bar_op_row);
    trans_group.add(&panel_op_row);
    trans_group.add(&blur_switch);
    trans_group.add(&shadow_switch);
    page.add(&trans_group);

    // Density, motion & renderer
    let motion_group = adw::PreferencesGroup::builder().title("Density, motion and renderer").build();
    let density_labels: Vec<&str> = Density::ALL.iter().map(|(_, l)| *l).collect();
    let cur_density = Density::ALL.iter().position(|(d, _)| *d == state.get(|c| c.theme.density)).unwrap_or(1);
    let density_row = adw::ComboRow::builder()
        .title("Interface density")
        .model(&gtk::StringList::new(&density_labels))
        .selected(cur_density as u32)
        .build();
    {
        let state = state.clone();
        density_row.connect_selected_notify(move |r| {
            if let Some((d, _)) = Density::ALL.get(r.selected() as usize) {
                state.edit(|c| c.theme.density = *d);
            }
        });
    }
    let anim_labels: Vec<&str> = AnimationEffect::ALL.iter().map(|(_, l)| *l).collect();
    let cur_anim = AnimationEffect::ALL
        .iter()
        .position(|(a, _)| *a == state.get(|c| c.theme.animation_effect))
        .unwrap_or(0);
    let anim_row = adw::ComboRow::builder()
        .title("Animation style")
        .model(&gtk::StringList::new(&anim_labels))
        .selected(cur_anim as u32)
        .build();
    {
        let state = state.clone();
        anim_row.connect_selected_notify(move |r| {
            if let Some((a, _)) = AnimationEffect::ALL.get(r.selected() as usize) {
                state.edit(|c| c.theme.animation_effect = *a);
            }
        });
    }
    let reduce_motion = adw::SwitchRow::builder()
        .title("Reduce motion")
        .subtitle("Disable transitions for instant opening and minimal CPU use")
        .active(state.get(|c| c.theme.reduce_motion))
        .build();
    {
        let state = state.clone();
        reduce_motion.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| c.theme.reduce_motion = v);
        });
    }
    let ws_anim_labels: Vec<&str> = WorkspaceAnimation::ALL.iter().map(|(_, l)| *l).collect();
    let cur_ws_anim = WorkspaceAnimation::ALL
        .iter()
        .position(|(a, _)| *a == state.get(|c| c.hyprland.workspace_animation))
        .unwrap_or(0);
    let ws_anim_row = adw::ComboRow::builder()
        .title("Workspace switch animation")
        .subtitle("Hyprland spring and bezier transitions when switching workspaces")
        .model(&gtk::StringList::new(&ws_anim_labels))
        .selected(cur_ws_anim as u32)
        .build();
    {
        let state = state.clone();
        ws_anim_row.connect_selected_notify(move |r| {
            if let Some((a, _)) = WorkspaceAnimation::ALL.get(r.selected() as usize) {
                state.edit(|c| c.hyprland.workspace_animation = *a);
            }
        });
    }

    const RENDERERS: [(Renderer, &str); 3] = [
        (Renderer::Vulkan, "Vulkan (smoothest animations, ~64 MB PSS)"),
        (Renderer::Gl, "OpenGL (GPU accelerated, lighter)"),
        (Renderer::Cairo, "Cairo software (lightest RAM, basic animations)"),
    ];
    let rend_labels: Vec<&str> = RENDERERS.iter().map(|(_, l)| *l).collect();
    let cur_rend = RENDERERS
        .iter()
        .position(|(r, _)| *r == state.get(|c| c.performance.renderer))
        .unwrap_or(2);
    let rend_row = adw::ComboRow::builder()
        .title("Graphics renderer")
        .subtitle("Vulkan enables silky 120 Hz wallpaper transitions; Cairo minimizes RAM")
        .model(&gtk::StringList::new(&rend_labels))
        .selected(cur_rend as u32)
        .build();
    {
        let state = state.clone();
        rend_row.connect_selected_notify(move |r| {
            if let Some((rend, _)) = RENDERERS.get(r.selected() as usize) {
                state.edit(|c| c.performance.renderer = *rend);
            }
        });
    }

    motion_group.add(&density_row);
    motion_group.add(&anim_row);
    motion_group.add(&ws_anim_row);
    motion_group.add(&reduce_motion);
    motion_group.add(&rend_row);
    page.add(&motion_group);

    scrolled(&page)
}

fn slider_row(
    title: &str,
    subtitle: &str,
    initial: f64,
    (min, max, step): (f64, f64, f64),
    on_change: impl Fn(f64) + 'static,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).subtitle(subtitle).build();
    let box_ = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
    scale.set_width_request(150);
    scale.set_draw_value(false);
    scale.set_value(initial);
    let pct = gtk::Label::builder()
        .label(format!("{}%", (initial * 100.0).round() as i32))
        .width_chars(4)
        .xalign(1.0)
        .css_classes(["dim-label", "monospace"])
        .build();
    {
        let pct = pct.clone();
        scale.connect_value_changed(move |sc| {
            let v = sc.value();
            pct.set_text(&format!("{}%", (v * 100.0).round() as i32));
            on_change(v);
        });
    }
    box_.append(&scale);
    box_.append(&pct);
    row.add_suffix(&box_);
    row
}

// ---------------------------------------------------------------------------------------
// Step 4: Bar & Dock Setup
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarPresetId {
    FloatingTop,
    PillsTop,
    FullTop,
    Bottom,
    Left,
    Minimal,
}

const BAR_PRESETS: [(BarPresetId, &str, &str); 6] = [
    (BarPresetId::FloatingTop, "Floating top", "Balanced floating bar with blur"),
    (BarPresetId::PillsTop, "Pills top", "Individual rounded widget pills"),
    (BarPresetId::FullTop, "Full-width top", "Edge-to-edge classic panel"),
    (BarPresetId::Bottom, "Bottom bar", "Floating bar along the bottom"),
    (BarPresetId::Left, "Vertical left", "Slim full-height sidebar"),
    (BarPresetId::Minimal, "Minimal", "Workspaces and clock, transparent"),
];

pub(crate) fn apply_bar_preset(cfg: &mut Config, preset: BarPresetId) {
    let opacity = cfg.bars.first().map(|b| b.opacity).unwrap_or(0.55);
    let mut bar = match preset {
        BarPresetId::FloatingTop => Bar::default(),
        BarPresetId::PillsTop => {
            let mut b = Bar::default();
            b.widget_style = WidgetStyle::Pills;
            b.spacing = 6;
            b
        }
        BarPresetId::FullTop => {
            let mut b = Bar::default();
            b.style = BarStyle::Full;
            b.margin = 0;
            b
        }
        BarPresetId::Bottom => Bar::new("main", Edge::Bottom),
        BarPresetId::Left => {
            let mut b = Bar::new("main", Edge::Left);
            b.style = BarStyle::Full;
            b
        }
        BarPresetId::Minimal => {
            let mut b = Bar::default();
            b.no_background = true;
            b.start = vec![WidgetKind::Workspaces];
            b.center = Vec::new();
            b.end = vec![WidgetKind::Clock, WidgetKind::ControlCenter];
            b
        }
    };
    if preset != BarPresetId::Minimal {
        bar.opacity = opacity;
    }
    bar.square_corners = cfg.theme.radius == 0;
    cfg.bars = vec![bar];
}

pub(crate) fn bar_has_widget(bar: &Bar, kind: &WidgetKind) -> bool {
    bar.start.contains(kind) || bar.center.contains(kind) || bar.end.contains(kind)
}

pub(crate) fn set_bar_widget(bar: &mut Bar, kind: WidgetKind, enabled: bool) {
    if !enabled {
        bar.start.retain(|w| w != &kind);
        bar.center.retain(|w| w != &kind);
        bar.end.retain(|w| w != &kind);
        return;
    }
    if bar_has_widget(bar, &kind) {
        return;
    }
    // Insert optional widgets neatly in the end section before ControlCenter/Notifications when present.
    let insert_at = bar
        .end
        .iter()
        .position(|w| matches!(w, WidgetKind::Notifications | WidgetKind::ControlCenter))
        .unwrap_or(bar.end.len());
    match kind {
        WidgetKind::ControlCenter => bar.end.push(kind),
        WidgetKind::WindowTitle => bar.start.push(kind),
        _ => bar.end.insert(insert_at, kind),
    }
}

pub(crate) fn set_dock_enabled(cfg: &mut Config, enabled: bool) {
    if enabled {
        if cfg.docks.is_empty() {
            let mut dock = Dock::default();
            dock.pinned = crate::docks::default_pins();
            cfg.docks.push(dock);
        } else {
            for d in &mut cfg.docks {
                d.enabled = true;
                if d.pinned.is_empty() {
                    d.pinned = crate::docks::default_pins();
                }
            }
        }
    } else {
        cfg.docks.clear();
    }
}

fn step_bar_dock(state: &WizardState) -> gtk::ScrolledWindow {
    let page = adw::PreferencesPage::new();

    let prev_group = adw::PreferencesGroup::builder()
        .title("Bar starter layout")
        .description("Pick a starting bar layout and fine-tune it below. You can add multiple bars or reorder widgets anytime in Settings → Bars.")
        .build();
    prev_group.add(&state.make_preview());

    let preset_flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .activate_on_single_click(false)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(3)
        .column_spacing(8)
        .row_spacing(8)
        .margin_top(10)
        .build();
    let preset_btns: Rc<RefCell<Vec<(BarPresetId, gtk::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for (id, title, desc) in BAR_PRESETS {
        let btn = gtk::Button::builder().css_classes(["card"]).build();
        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(10)
            .margin_end(10)
            .build();
        col.append(&gtk::Label::builder().label(title).xalign(0.0).css_classes(["heading"]).build());
        col.append(&gtk::Label::builder().label(desc).xalign(0.0).wrap(true).css_classes(["caption", "dim-label"]).build());
        btn.set_child(Some(&col));
        preset_btns.borrow_mut().push((id, btn.clone()));
        let child = gtk::FlowBoxChild::builder().focusable(false).child(&btn).build();
        preset_flow.insert(&child, -1);
    }
    prev_group.add(&preset_flow);
    page.add(&prev_group);

    // Bar customization controls
    let bar_group = adw::PreferencesGroup::builder()
        .title("Customize your bar")
        .description("Quick settings for your main bar (everything remains editable later in Settings → Bars).")
        .build();

    let syncing_bar = Rc::new(Cell::new(false));
    let edge_row = adw::ComboRow::builder()
        .title("Bar edge")
        .model(&gtk::StringList::new(&["Top", "Bottom", "Left", "Right"]))
        .selected(
            Edge::ALL
                .iter()
                .position(|e| *e == state.get(|c| c.bars.first().map(|b| b.edge).unwrap_or(Edge::Top)))
                .unwrap_or(0) as u32,
        )
        .build();
    let style_row = adw::ComboRow::builder()
        .title("Bar style")
        .model(&gtk::StringList::new(&["Floating", "Full width (attached)"]))
        .selected(usize::from(state.get(|c| c.bars.first().is_some_and(|b| b.style == BarStyle::Full))) as u32)
        .build();
    let widget_style_row = adw::ComboRow::builder()
        .title("Widget style")
        .model(&gtk::StringList::new(&["Plain", "Pills"]))
        .selected(usize::from(state.get(|c| c.bars.first().is_some_and(|b| b.widget_style == WidgetStyle::Pills))) as u32)
        .build();
    let size_adj = gtk::Adjustment::new(
        f64::from(state.get(|c| c.bars.first().map(|b| b.size).unwrap_or(38))),
        24.0,
        72.0,
        2.0,
        4.0,
        0.0,
    );
    let size_row = adw::SpinRow::builder()
        .title("Bar thickness")
        .subtitle("Height (or width on side edges) in pixels")
        .adjustment(&size_adj)
        .digits(0)
        .build();

    {
        let state = state.clone();
        let syncing = syncing_bar.clone();
        edge_row.connect_selected_notify(move |r| {
            if syncing.get() {
                return;
            }
            if let Some(&edge) = Edge::ALL.get(r.selected() as usize) {
                state.edit(|c| {
                    if let Some(b) = c.bars.first_mut() {
                        let was_vert = b.edge.is_vertical();
                        b.edge = edge;
                        if edge.is_vertical() && !was_vert && b.size < 42 {
                            b.size = 44;
                        }
                    }
                });
            }
        });
    }
    {
        let state = state.clone();
        let syncing = syncing_bar.clone();
        style_row.connect_selected_notify(move |r| {
            if syncing.get() {
                return;
            }
            let st = if r.selected() == 0 { BarStyle::Floating } else { BarStyle::Full };
            state.edit(|c| {
                if let Some(b) = c.bars.first_mut() {
                    b.style = st;
                }
            });
        });
    }
    {
        let state = state.clone();
        let syncing = syncing_bar.clone();
        widget_style_row.connect_selected_notify(move |r| {
            if syncing.get() {
                return;
            }
            let ws = if r.selected() == 0 { WidgetStyle::Plain } else { WidgetStyle::Pills };
            state.edit(|c| {
                if let Some(b) = c.bars.first_mut() {
                    b.widget_style = ws;
                }
            });
        });
    }
    {
        let state = state.clone();
        let syncing = syncing_bar.clone();
        size_row.connect_value_notify(move |r| {
            if syncing.get() {
                return;
            }
            let v = r.value().round() as u32;
            state.edit(|c| {
                if let Some(b) = c.bars.first_mut() {
                    b.size = v;
                }
            });
        });
    }

    bar_group.add(&edge_row);
    bar_group.add(&style_row);
    bar_group.add(&widget_style_row);
    bar_group.add(&size_row);

    // Quick bar module toggles
    let modules_exp = adw::ExpanderRow::builder()
        .title("Bar modules")
        .subtitle("Toggle optional widgets on your bar")
        .expanded(false)
        .build();
    let quick_widgets: [(WidgetKind, &str, &str); 8] = [
        (WidgetKind::WindowTitle, "Active window title", "Shows the focused window title"),
        (WidgetKind::Media, "Media player", "Now playing track with rotating title and play/pause controls"),
        (WidgetKind::Cpu, "CPU and RAM monitors", "Live usage meters with separated System RAM and VRAM flyout"),
        (WidgetKind::Vram, "VRAM monitor (optional)", "Live GPU VRAM usage in the bar (disabled by default)"),
        (WidgetKind::Bluetooth, "Bluetooth", "BlueZ adapter status and paired devices flyout"),
        (WidgetKind::Clipboard, "Clipboard button", "Quick button for clipboard history (SUPER + V)"),
        (WidgetKind::Updates, "Package updates", "Counts pending system, AUR and Flatpak updates"),
        (WidgetKind::ControlCenter, "Control Center button", "Quick toggles, volume/brightness sliders, and power"),
    ];
    let module_switches: Rc<RefCell<Vec<(WidgetKind, adw::SwitchRow)>>> = Rc::new(RefCell::new(Vec::new()));
    for (kind, title, sub) in quick_widgets {
        let active = state.get(|c| c.bars.first().is_some_and(|b| bar_has_widget(b, &kind)));
        let sw = adw::SwitchRow::builder().title(title).subtitle(sub).active(active).build();
        let state = state.clone();
        let syncing = syncing_bar.clone();
        let kind_cb = kind.clone();
        sw.connect_active_notify(move |s| {
            if syncing.get() {
                return;
            }
            let on = s.is_active();
            state.edit(|c| {
                if let Some(b) = c.bars.first_mut() {
                    set_bar_widget(b, kind_cb.clone(), on);
                    if kind_cb == WidgetKind::Cpu {
                        set_bar_widget(b, WidgetKind::Memory, on);
                    }
                }
            });
        });
        modules_exp.add_row(&sw);
        module_switches.borrow_mut().push((kind, sw));
    }
    bar_group.add(&modules_exp);
    page.add(&bar_group);

    // Wire preset cards so they sync the bar rows cleanly
    for (id, btn) in preset_btns.borrow().iter() {
        let id = *id;
        let state = state.clone();
        let all = preset_btns.clone();
        let syncing = syncing_bar.clone();
        let edge_row = edge_row.clone();
        let style_row = style_row.clone();
        let widget_style_row = widget_style_row.clone();
        let size_row = size_row.clone();
        let module_switches = module_switches.clone();
        btn.connect_clicked(move |_| {
            state.edit(|c| apply_bar_preset(c, id));
            for (oid, ob) in all.borrow().iter() {
                if *oid == id {
                    ob.add_css_class("suggested-action");
                } else {
                    ob.remove_css_class("suggested-action");
                }
            }
            syncing.set(true);
            state.get(|c| {
                if let Some(b) = c.bars.first() {
                    edge_row.set_selected(Edge::ALL.iter().position(|e| *e == b.edge).unwrap_or(0) as u32);
                    style_row.set_selected(usize::from(b.style == BarStyle::Full) as u32);
                    widget_style_row.set_selected(usize::from(b.widget_style == WidgetStyle::Pills) as u32);
                    size_row.set_value(f64::from(b.size));
                    for (k, sw) in module_switches.borrow().iter() {
                        sw.set_active(bar_has_widget(b, k));
                    }
                }
            });
            syncing.set(false);
        });
    }

    // Dock section
    let dock_group = adw::PreferencesGroup::builder()
        .title("Dock")
        .description("Optional app dock populated with your browser, file manager and terminal.")
        .build();
    let dock_on = state.get(|c| c.docks.iter().any(|d| d.enabled));
    let dock_switch = adw::SwitchRow::builder()
        .title("Enable dock")
        .subtitle("Shows pinned and running apps with hover magnification")
        .active(dock_on)
        .build();
    let dock_opts = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .visible(dock_on)
        .build();

    let dock_edge = adw::ComboRow::builder()
        .title("Dock edge")
        .model(&gtk::StringList::new(&["Top", "Bottom", "Left", "Right"]))
        .selected(
            Edge::ALL
                .iter()
                .position(|e| *e == state.get(|c| c.docks.first().map(|d| d.edge).unwrap_or(Edge::Bottom)))
                .unwrap_or(1) as u32,
        )
        .build();
    const HIDES: [DockHide; 3] = [DockHide::Intellihide, DockHide::Never, DockHide::Auto];
    let cur_hide = HIDES
        .iter()
        .position(|h| *h == state.get(|c| c.docks.first().map(|d| d.hide).unwrap_or(DockHide::Intellihide)))
        .unwrap_or(0);
    let dock_hide = adw::ComboRow::builder()
        .title("Hiding behaviour")
        .subtitle("Intellihide gets out of the way only when a window touches it")
        .model(&gtk::StringList::new(&["Intellihide", "Always visible", "Auto-hide"]))
        .selected(cur_hide as u32)
        .build();
    let dock_mag = adw::SwitchRow::builder()
        .title("Magnify on hover")
        .active(state.get(|c| c.docks.first().map(|d| d.magnify).unwrap_or(true)))
        .build();
    let dock_size_adj = gtk::Adjustment::new(
        f64::from(state.get(|c| c.docks.first().map(|d| d.icon_size).unwrap_or(44))),
        28.0,
        68.0,
        2.0,
        4.0,
        0.0,
    );
    let dock_size = adw::SpinRow::builder()
        .title("Icon size")
        .subtitle("Pixels")
        .adjustment(&dock_size_adj)
        .digits(0)
        .build();

    {
        let state = state.clone();
        let dock_opts = dock_opts.clone();
        dock_switch.connect_active_notify(move |s| {
            let on = s.is_active();
            state.edit(|c| set_dock_enabled(c, on));
            dock_opts.set_visible(on);
        });
    }
    {
        let state = state.clone();
        dock_edge.connect_selected_notify(move |r| {
            if let Some(&e) = Edge::ALL.get(r.selected() as usize) {
                state.edit(|c| {
                    if let Some(d) = c.docks.first_mut() {
                        d.edge = e;
                    }
                });
            }
        });
    }
    {
        let state = state.clone();
        dock_hide.connect_selected_notify(move |r| {
            if let Some(&h) = HIDES.get(r.selected() as usize) {
                state.edit(|c| {
                    if let Some(d) = c.docks.first_mut() {
                        d.hide = h;
                        d.exclusive = h == DockHide::Never;
                    }
                });
            }
        });
    }
    {
        let state = state.clone();
        dock_mag.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| {
                if let Some(d) = c.docks.first_mut() {
                    d.magnify = v;
                }
            });
        });
    }
    {
        let state = state.clone();
        dock_size.connect_value_notify(move |r| {
            let v = r.value().round() as u32;
            state.edit(|c| {
                if let Some(d) = c.docks.first_mut() {
                    d.icon_size = v;
                }
            });
        });
    }

    dock_opts.append(&dock_edge);
    dock_opts.append(&dock_hide);
    dock_opts.append(&dock_mag);
    dock_opts.append(&dock_size);
    dock_group.add(&dock_switch);
    dock_group.add(&dock_opts);
    page.add(&dock_group);

    scrolled(&page)
}

// ---------------------------------------------------------------------------------------
// Step 5: Desktop Essentials (Default Apps, Workspaces/Zones/Night Light & Hyprland Loader)
// ---------------------------------------------------------------------------------------

fn step_essentials(state: &WizardState) -> gtk::ScrolledWindow {
    let page = adw::PreferencesPage::new();

    // Default apps & automatic app theming
    let apps_group = adw::PreferencesGroup::builder()
        .title("Default applications and app theming")
        .description("Applied on Finish so links, folders, terminal apps and dock pins use your preferred tools, and GTK/terminal apps wear CLS's palette.")
        .build();
    apps_group.add(&setup_terminal_row(state));
    apps_group.add(&setup_mime_row(state, "Web browser", BROWSER_MIMES, true));
    apps_group.add(&setup_mime_row(state, "File manager", FILE_MGR_MIMES, false));
    let link_themes_sw = adw::SwitchRow::builder()
        .title("Auto-theme GTK4, GTK3 and terminal apps")
        .subtitle("Links Nautilus, Loupe, polkit-gnome, Ghostty/Kitty/Foot, Fastfetch, btop and Hyprlock to CLS colours on Finish")
        .active(state.inner.auto_link_themes.get())
        .build();
    {
        let state = state.clone();
        link_themes_sw.connect_active_notify(move |s| {
            let on = s.is_active();
            state.inner.auto_link_themes.set(on);
            state.edit(|c| {
                c.matugen.gtk_colors = on;
                c.theme.sync_gtk_color_scheme = on;
            });
        });
    }
    apps_group.add(&link_themes_sw);
    page.add(&apps_group);

    // Desktop & Hyprland features
    let feat_group = adw::PreferencesGroup::builder()
        .title("Desktop behaviour")
        .description("Toggle core Hyprland and shell features.")
        .build();

    let per_mon = adw::SwitchRow::builder()
        .title("Per-monitor workspaces")
        .subtitle("Every display gets its own 1–9 workspaces (SUPER + 1–9 never jumps screens)")
        .active(state.get(|c| c.workspaces.per_monitor))
        .build();
    {
        let state = state.clone();
        per_mon.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| c.workspaces.per_monitor = v);
        });
    }
    let alt_tab = adw::SwitchRow::builder()
        .title("Alt-Tab window switcher")
        .subtitle("Reaches windows across workspaces, groups, and behind fullscreen apps")
        .active(state.get(|c| c.switcher.enabled))
        .build();
    {
        let state = state.clone();
        alt_tab.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| c.switcher.enabled = v);
        });
    }
    const OV_MODES: [(OverviewPreviewMode, &str); 3] = [
        (OverviewPreviewMode::Live, "Live window previews"),
        (OverviewPreviewMode::Simplified, "Simplified mini-maps (lighter)"),
        (OverviewPreviewMode::Icons, "App icons only (lightest)"),
    ];
    let ov_labels: Vec<&str> = OV_MODES.iter().map(|(_, l)| *l).collect();
    let cur_ov_mode = OV_MODES
        .iter()
        .position(|(m, _)| *m == state.get(|c| c.overview.preview_mode))
        .unwrap_or(0);
    let overview_sw = adw::SwitchRow::builder()
        .title("Workspace Overview (SUPER + Tab)")
        .subtitle("Grid of workspaces with window previews and drag-and-drop window moving")
        .active(state.get(|c| c.overview.enabled))
        .build();
    let overview_mode_row = adw::ComboRow::builder()
        .title("Overview preview style")
        .model(&gtk::StringList::new(&ov_labels))
        .selected(cur_ov_mode as u32)
        .visible(state.get(|c| c.overview.enabled))
        .build();
    {
        let state = state.clone();
        let mode_row = overview_mode_row.clone();
        overview_sw.connect_active_notify(move |s| {
            let v = s.is_active();
            mode_row.set_visible(v);
            state.edit(|c| c.overview.enabled = v);
        });
    }
    {
        let state = state.clone();
        overview_mode_row.connect_selected_notify(move |r| {
            if let Some((m, _)) = OV_MODES.get(r.selected() as usize) {
                state.edit(|c| c.overview.preview_mode = *m);
            }
        });
    }
    let zones_sw = adw::SwitchRow::builder()
        .title("Window zones and Drag-to-snap")
        .subtitle("Hold Shift while SUPER + dragging a window to snap it into screen zones")
        .active(state.get(|c| c.zones.enabled && c.zones.drag_snap))
        .build();
    {
        let state = state.clone();
        zones_sw.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| {
                c.zones.enabled = v;
                c.zones.drag_snap = v;
            });
        });
    }
    let night_light_sw = adw::SwitchRow::builder()
        .title("Night light")
        .subtitle("Built-in warm colour filter via Wayland gamma control (no external daemon needed)")
        .active(state.get(|c| c.night_light.enabled))
        .build();
    {
        let state = state.clone();
        night_light_sw.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| c.night_light.enabled = v);
        });
    }
    let manage_look_sw = adw::SwitchRow::builder()
        .title("Manage Hyprland window look with CLS")
        .subtitle("Writes window gaps, rounding (matching your CLS rounding) and blur into cls.lua")
        .active(state.get(|c| c.hyprland.manage_look))
        .build();
    {
        let state = state.clone();
        manage_look_sw.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| {
                c.hyprland.manage_look = v;
                if v {
                    c.hyprland.rounding = c.theme.radius.min(32);
                }
            });
        });
    }
    let replace_binds_sw = adw::SwitchRow::builder()
        .title("Take over conflicting Hyprland binds")
        .subtitle("Unbinds keys CLS uses (SUPER + Space, SUPER + 1–9, ALT + Tab) before binding them")
        .active(state.get(|c| c.hyprland.replace_binds))
        .build();
    {
        let state = state.clone();
        replace_binds_sw.connect_active_notify(move |s| {
            let v = s.is_active();
            state.edit(|c| c.hyprland.replace_binds = v);
        });
    }

    feat_group.add(&per_mon);
    feat_group.add(&overview_sw);
    feat_group.add(&overview_mode_row);
    feat_group.add(&alt_tab);
    feat_group.add(&zones_sw);
    feat_group.add(&night_light_sw);
    feat_group.add(&manage_look_sw);
    feat_group.add(&replace_binds_sw);
    page.add(&feat_group);

    // Hyprland loader snippet
    let hypr_group = adw::PreferencesGroup::builder()
        .title("Connect CLS to Hyprland")
        .description("Make sure your ~/.config/hypr/hyprland.lua ends with this loader snippet (CLS never edits hyprland.lua automatically).")
        .build();
    let code = gtk::Label::builder()
        .label(cls_hypr::lua::LOADER.trim_end())
        .selectable(true)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(10)
        .margin_end(10)
        .css_classes(["monospace"])
        .build();
    let frame = gtk::Frame::builder().child(&code).css_classes(["view"]).build();
    hypr_group.add(&frame);

    let status_row = adw::ActionRow::builder()
        .title("Hyprland loader status")
        .subtitle(hypr_status_text())
        .build();
    let copy_btn = gtk::Button::builder().label("Copy snippet").valign(gtk::Align::Center).build();
    {
        let state = state.clone();
        copy_btn.connect_clicked(move |_| {
            state.inner.window.clipboard().set_text(cls_hypr::lua::LOADER);
            state.toast("Loader snippet copied to clipboard");
        });
    }
    let reload_btn = gtk::Button::builder().label("Generate & Reload").valign(gtk::Align::Center).build();
    {
        let state = state.clone();
        let status_row = status_row.clone();
        reload_btn.connect_clicked(move |_| {
            let cls = sibling("cls");
            let _ = std::process::Command::new("sh").args(["-c", &format!("{cls} gen")]).status();
            let _ = cls_hypr::request("reload");
            status_row.set_subtitle(hypr_status_text());
            state.toast("Generated cls.lua and reloaded Hyprland");
        });
    }
    let btn_box = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
    btn_box.append(&copy_btn);
    btn_box.append(&reload_btn);
    status_row.add_suffix(&btn_box);
    hypr_group.add(&status_row);
    page.add(&hypr_group);

    scrolled(&page)
}

fn hypr_status_text() -> &'static str {
    match cls_hypr::request("repl return _G.cls ~= nil").ok().map(|r| r.trim() == "true") {
        Some(true) => "Loaded — Hyprland is running cls.lua",
        Some(false) => "Not loaded yet — paste the snippet into ~/.config/hypr/hyprland.lua and reload",
        None => "Hyprland not reachable",
    }
}

fn setup_terminal_row(state: &WizardState) -> adw::ComboRow {
    let mut apps: Vec<DesktopAppInfo> = gio::AppInfo::all()
        .into_iter()
        .filter_map(|a| a.downcast::<DesktopAppInfo>().ok())
        .filter(|a| a.categories().is_some_and(|c| c.split(';').any(|c| c == "TerminalEmulator")))
        .collect();
    apps.sort_by_key(|a| a.display_name().to_lowercase());
    let listed: Option<String> = std::fs::read_to_string(crate::apps::terminals_list())
        .ok()
        .and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned));
    let configured = state.get(|c| c.launcher.terminal.clone());
    let current = apps
        .iter()
        .position(|a| {
            let id = a.id().map(|s| s.to_string()).unwrap_or_default();
            let exe = a.executable().and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned())).unwrap_or_default();
            listed.as_deref() == Some(id.as_str())
                || (!configured.trim().is_empty() && configured.split_whitespace().next() == Some(exe.as_str()))
        })
        .or_else(|| {
            // Prefer Ghostty by default when installed and no terminal was chosen yet.
            apps.iter().position(|a| {
                a.executable()
                    .and_then(|p| p.file_name().map(|f| f.to_string_lossy().eq_ignore_ascii_case("ghostty")))
                    .unwrap_or(false)
            })
        });
    let mut labels = vec!["Automatic".to_owned()];
    labels.extend(apps.iter().map(|a| a.display_name().to_string()));
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title("Terminal")
        .subtitle("Used for terminal apps and package updates")
        .model(&gtk::StringList::new(&label_refs))
        .selected(current.map_or(0, |i| i + 1) as u32)
        .build();
    let state = state.clone();
    row.connect_selected_notify(move |r| {
        let Some(app) = (r.selected() as usize).checked_sub(1).and_then(|i| apps.get(i)) else {
            *state.inner.pending_terminal.borrow_mut() = None;
            state.edit(|c| c.launcher.terminal.clear());
            return;
        };
        let id = app.id().map(|s| s.to_string()).unwrap_or_default();
        let exe = app.executable().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let prefix = cls_config::terminal_prefix(&exe);
        *state.inner.pending_terminal.borrow_mut() = Some((id, prefix.clone()));
        state.edit(|c| c.launcher.terminal = prefix);
    });
    row
}

fn setup_mime_row(state: &WizardState, title: &str, mimes: &'static [&'static str], is_browser: bool) -> adw::ComboRow {
    let apps = crate::apps::candidates(mimes);
    let current = gio::AppInfo::default_for_type(mimes[0], false).and_then(|a| a.id());
    let mut labels = vec!["Keep current".to_owned()];
    labels.extend(apps.iter().map(|a| a.display_name().to_string()));
    let selected = current
        .as_ref()
        .and_then(|id| apps.iter().position(|a| a.id().as_ref() == Some(id)))
        .or_else(|| {
            // Prefer Nautilus (GNOME Files) by default for file manager when installed and unset.
            (!is_browser).then(|| {
                apps.iter().position(|a| {
                    a.id().is_some_and(|id| id.as_str().to_ascii_lowercase().contains("nautilus"))
                })
            }).flatten()
        })
        .map_or(0, |i| i + 1);
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&label_refs))
        .selected(selected as u32)
        .sensitive(!apps.is_empty())
        .build();
    if apps.is_empty() {
        row.set_subtitle("No installed app detected");
    }
    let state = state.clone();
    row.connect_selected_notify(move |r| {
        let picked = (r.selected() as usize).checked_sub(1).and_then(|i| apps.get(i)).cloned();
        if is_browser {
            *state.inner.pending_browser.borrow_mut() = picked;
        } else {
            *state.inner.pending_file_mgr.borrow_mut() = picked;
        }
    });
    row
}

// ---------------------------------------------------------------------------------------
// Step 6: Summary & Finish
// ---------------------------------------------------------------------------------------

fn step_summary(state: &WizardState) -> (gtk::ScrolledWindow, Rc<dyn Fn()>) {
    let page = adw::PreferencesPage::new();

    let sum_group = adw::PreferencesGroup::builder()
        .title("Your CLS configuration")
        .description("Review your choices below, then click Finish and Apply to save and activate them.")
        .build();
    let wall_row = adw::ActionRow::builder().title("Wallpaper").build();
    let color_row = adw::ActionRow::builder().title("Colours and theme").build();
    let style_row = adw::ActionRow::builder().title("Rounding, transparency and renderer").build();
    let bar_row = adw::ActionRow::builder().title("Bar").build();
    let dock_row = adw::ActionRow::builder().title("Dock").build();
    let extras_row = adw::ActionRow::builder().title("Desktop features").build();

    for r in [&wall_row, &color_row, &style_row, &bar_row, &dock_row, &extras_row] {
        sum_group.add(r);
    }
    page.add(&sum_group);

    let keys_group = adw::PreferencesGroup::builder()
        .title("Handy shortcuts")
        .description("All bindings can be changed anytime under Settings → Keybinds.")
        .build();
    for (combo, what) in [
        ("SUPER + Space", "App launcher (math, commands, actions)"),
        ("SUPER + Tab", "Workspace overview (live previews, drag-and-drop)"),
        ("SUPER + ,", "CLS Settings (Appearance, Audio, Network, Overview…)"),
        ("SUPER + 1–9", "Per-monitor workspaces"),
        ("ALT + Tab", "Window switcher"),
        ("SUPER + Shift + S / Print", "Screenshot to clipboard (Save or Discard)"),
        ("SUPER + N / SUPER + V", "Notifications / Clipboard history"),
        ("SUPER + X / SUPER + M", "Power menu / Process monitor (RAM and VRAM)"),
        ("SUPER + Y / SUPER + Shift + N", "Wallpaper and Media Dash / Notepad"),
    ] {
        let row = adw::ActionRow::builder().title(what).build();
        let pill = gtk::Label::builder().label(combo).css_classes(["monospace", "dim-label"]).build();
        row.add_suffix(&pill);
        keys_group.add(&row);
    }
    page.add(&keys_group);

    let after_group = adw::PreferencesGroup::new();
    let open_settings = adw::SwitchRow::builder()
        .title("Open CLS Settings after finishing")
        .subtitle("Jump straight into fine-tuning bars, widgets, displays and keybinds")
        .active(false)
        .build();
    {
        let state = state.clone();
        open_settings.connect_active_notify(move |s| state.inner.open_settings_after.set(s.is_active()));
    }
    after_group.add(&open_settings);
    page.add(&after_group);

    let refresh: Rc<dyn Fn()> = {
        let state = state.clone();
        Rc::new(move || {
            let summary = state.get(summarize_config);
            wall_row.set_subtitle(&summary.wallpaper);
            color_row.set_subtitle(&summary.colors);
            style_row.set_subtitle(&summary.style);
            bar_row.set_subtitle(&summary.bar);
            dock_row.set_subtitle(&summary.dock);
            extras_row.set_subtitle(&summary.extras);
        })
    };
    refresh();
    (scrolled(&page), refresh)
}

pub(crate) struct ConfigSummary {
    pub wallpaper: String,
    pub colors: String,
    pub style: String,
    pub bar: String,
    pub dock: String,
    pub extras: String,
}

pub(crate) fn summarize_config(c: &Config) -> ConfigSummary {
    let wall = if c.wallpaper.default.is_empty() {
        "Bundled default".into()
    } else {
        std::path::Path::new(&c.wallpaper.default)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| c.wallpaper.default.clone())
    };
    let scheme_name = THEMES
        .iter()
        .find(|t| t.surface == c.theme.surface && t.primary == c.theme.primary)
        .map(|t| t.name)
        .unwrap_or("Custom palette");
    let colors = if c.matugen.enabled {
        let sc = MatugenScheme::ALL
            .iter()
            .find(|(s, _)| *s == c.matugen.scheme)
            .map(|(_, l)| *l)
            .unwrap_or("Tonal spot");
        format!("{} mode · Matugen ({sc})", c.theme.mode.label())
    } else {
        format!("{} mode · {scheme_name}", c.theme.mode.label())
    };
    let bar_op = c.bars.first().map(|b| (b.opacity * 100.0).round() as u32).unwrap_or(55);
    let panel_op = (c.theme.panel_opacity * 100.0).round() as u32;
    let renderer_name = match c.performance.renderer {
        Renderer::Vulkan => "Vulkan",
        Renderer::Gl => "OpenGL",
        Renderer::Cairo => "Cairo",
        Renderer::Auto => "Auto",
    };
    let style = format!(
        "Radius {} px · Bar {bar_op}% · Panels {panel_op}% · Blur {} · {renderer_name}",
        c.theme.radius,
        if c.hyprland.blur { "on" } else { "off" }
    );
    let bar = match c.bars.first() {
        Some(b) if b.enabled => format!(
            "{} {} bar ({} px, {})",
            if b.no_background {
                "Minimal"
            } else if b.style == BarStyle::Full {
                "Full-width"
            } else {
                "Floating"
            },
            b.edge.as_str(),
            b.size,
            if b.widget_style == WidgetStyle::Pills { "pills" } else { "plain" }
        ),
        _ => "Disabled".into(),
    };
    let dock = match c.docks.first() {
        Some(d) if d.enabled => format!(
            "Enabled ({}, {}, {} px icons)",
            d.edge.as_str(),
            match d.hide {
                DockHide::Intellihide => "intellihide",
                DockHide::Never => "always visible",
                DockHide::Auto => "auto-hide",
            },
            d.icon_size
        ),
        _ => "Disabled".into(),
    };
    let mut feats = Vec::new();
    if c.workspaces.per_monitor {
        feats.push("Per-monitor workspaces");
    }
    if c.overview.enabled {
        feats.push("Overview");
    }
    if c.switcher.enabled {
        feats.push("Alt-Tab");
    }
    if c.zones.enabled {
        feats.push("Zones");
    }
    if c.night_light.enabled {
        feats.push("Night light");
    }
    if c.hyprland.manage_look {
        feats.push("Managed Hyprland look");
    }
    let extras = if feats.is_empty() { "Minimal".into() } else { feats.join(" · ") };
    ConfigSummary { wallpaper: wall, colors, style, bar, dock, extras }
}

fn finish_and_apply(state: &WizardState) {
    let cfg = state.get(|c| c.clone());
    let path = cls_config::config_path();
    if let Err(e) = cfg.save(&path) {
        state.toast(&format!("Could not save config: {e}"));
        return;
    }
    mark_setup_done();

    // Apply default app changes only if the user explicitly picked them.
    if let Some((id, _)) = state.inner.pending_terminal.borrow().as_ref()
        && !id.is_empty()
    {
        let _ = crate::apps::put_first(&crate::apps::terminals_list(), id);
    }
    if let Some(app) = state.inner.pending_browser.borrow().as_ref() {
        let _ = crate::apps::set_default(app, BROWSER_MIMES);
    }
    if let Some(app) = state.inner.pending_file_mgr.borrow().as_ref() {
        let _ = crate::apps::set_default(app, FILE_MGR_MIMES);
    }

    // Regenerate cls.lua, link app themes if enabled, and tell the running shell / Hyprland.
    let cls = sibling("cls");
    let _ = std::process::Command::new("sh").args(["-c", &format!("{cls} gen >/dev/null 2>&1")]).status();
    if state.inner.auto_link_themes.get() {
        let _ = std::process::Command::new("sh").args(["-c", &format!("{cls} theme link >/dev/null 2>&1")]).status();
    }
    // Sync cls-greeter automatically when the boot greeter cache is present and writable.
    if std::path::Path::new("/var/cache/cls-greeter").exists() {
        let _ = std::process::Command::new("sh").args(["-c", &format!("{cls} greeter sync >/dev/null 2>&1")]).spawn();
    }
    let _ = std::process::Command::new("sh").args(["-c", &format!("{cls} ipc reload >/dev/null 2>&1")]).spawn();
    if cfg.matugen.enabled {
        let _ = std::process::Command::new("sh").args(["-c", &format!("{cls} ipc theme matugen >/dev/null 2>&1")]).spawn();
    }
    if cls_hypr::request("repl return _G.cls ~= nil").is_ok_and(|r| r.trim() == "true") {
        let _ = cls_hypr::request("reload");
    }

    let open_settings = state.inner.open_settings_after.get();
    state.inner.window.close();
    if open_settings {
        let settings_bin = sibling("cls-settings");
        let _ = std::process::Command::new("sh").args(["-c", &format!("{settings_bin} >/dev/null 2>&1 &")]).spawn();
    }
}

fn scrolled(page: &adw::PreferencesPage) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(page)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_presets_and_widget_toggles_produce_valid_configs() {
        for (preset, _, _) in BAR_PRESETS {
            let mut cfg = Config::default();
            apply_bar_preset(&mut cfg, preset);
            assert!(cfg.validate().is_empty(), "preset validation failed: {:?}", cfg.validate());
        }
        let mut bar = Bar::default();
        set_bar_widget(&mut bar, WidgetKind::Updates, true);
        assert!(bar_has_widget(&bar, &WidgetKind::Updates));
        set_bar_widget(&mut bar, WidgetKind::Updates, false);
        assert!(!bar_has_widget(&bar, &WidgetKind::Updates));
    }

    #[test]
    fn dock_toggle_and_summary_work() {
        let mut cfg = Config::default();
        cfg.docks = vec![Dock::default()];
        let s1 = summarize_config(&cfg);
        assert!(s1.dock.starts_with("Enabled"));
        assert!(s1.colors.contains("Ocean"));

        set_dock_enabled(&mut cfg, false);
        assert!(cfg.docks.is_empty());
        let s2 = summarize_config(&cfg);
        assert_eq!(s2.dock, "Disabled");

        cfg.matugen.enabled = true;
        let s3 = summarize_config(&cfg);
        assert!(s3.colors.contains("Matugen"));
    }
}
