//! Workspace Overview (`SUPER + Tab`): centered visual grid of workspaces with live
//! Wayland window previews (`Live`), stylized desktop mini-maps (`Simplified`), or clean
//! app icon tiles (`Icons`), drag-and-drop window moving between workspaces, and keyboard
//! navigation.

mod capture;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use cls_config::{Config, NAMESPACE_PREFIX, OverviewPreviewMode};
use cls_hypr::{Client, Monitor, Rect};
use gtk4 as gtk;
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use crate::apps;
use crate::backdrop::Backdrop;
use crate::state::HyprState;

#[derive(Clone)]
enum PendingSwitch {
    Workspace { ws_id: i64, monitor: String, per_monitor: bool },
    Window { address: String },
}

pub struct Overview {
    app: gtk::Application,
    config: RefCell<Config>,
    state: RefCell<HyprState>,
    backdrop: Backdrop,
    ui: RefCell<Option<Ui>>,
    generation: Rc<Cell<u64>>,
    pending_switch: RefCell<Option<PendingSwitch>>,
    /// Cached small wallpaper thumbnail so workspace backdrops cost almost zero RAM.
    wall_cache: RefCell<Option<(PathBuf, gdk::Texture)>>,
}

struct LiveTarget {
    address: String,
    stable_id: String,
    class: String,
    title: String,
    picture: glib::WeakRef<gtk::Picture>,
    placeholder: glib::WeakRef<gtk::Widget>,
}

struct WsEntry {
    ws_id: i64,
    label: String,
    monitor: String,
    mon_rect: Rect,
    active: bool,
    clients: Vec<Client>,
}

struct Ui {
    window: gtk::Window,
    grid: gtk::FlowBox,
    subtitle: gtk::Label,
    ws_cards: RefCell<Vec<(i64, String, gtk::Box)>>,
    selected_idx: Cell<usize>,
    live_targets: Rc<RefCell<Vec<LiveTarget>>>,
    /// Last received live texture per client address so rebuilding tiles while open doesn't flicker.
    textures: Rc<RefCell<HashMap<String, gdk::Texture>>>,
    _worker: RefCell<Option<capture::CaptureWorker>>,
    cols: Cell<u32>,
}

impl Overview {
    pub fn new(app: &gtk::Application, config: &Config) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            config: RefCell::new(config.clone()),
            state: RefCell::new(HyprState::empty(&config.workspaces)),
            backdrop: Backdrop::default(),
            ui: RefCell::new(None),
            generation: Rc::new(Cell::new(0)),
            pending_switch: RefCell::new(None),
            wall_cache: RefCell::new(None),
        })
    }

    pub fn set_config(self: &Rc<Self>, config: &Config) {
        let prev_mode = self.config.borrow().overview.preview_mode;
        let prev_scale = self.config.borrow().overview.scale;
        let prev_cols = self.config.borrow().overview.columns;
        let prev_wall = self.config.borrow().wallpaper.default.clone();
        *self.config.borrow_mut() = config.clone();
        if prev_wall != config.wallpaper.default {
            *self.wall_cache.borrow_mut() = None;
        }
        if !config.overview.enabled {
            self.close();
            return;
        }
        if self.is_open()
            && (prev_mode != config.overview.preview_mode
                || (prev_scale - config.overview.scale).abs() > 0.005
                || prev_cols != config.overview.columns)
        {
            // Rebuild live when settings change while open.
            self.rebuild_grid_if_open();
        }
    }

    pub fn update_state(self: &Rc<Self>, state: &HyprState) {
        *self.state.borrow_mut() = state.clone();
        if self.is_open() {
            self.rebuild_grid_if_open();
        }
    }

    pub fn is_open(&self) -> bool {
        self.ui.borrow().is_some()
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.is_open() {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn open(self: &Rc<Self>) {
        if self.is_open() {
            return;
        }
        let cfg = self.config.borrow().clone();
        if !cfg.overview.enabled {
            return;
        }

        // Pull a fresh snapshot right as we open so window positions & workspaces are exact.
        let st = HyprState::fetch(&cfg.workspaces, Default::default(), true)
            .unwrap_or_else(|_| self.state.borrow().clone());
        *self.state.borrow_mut() = st.clone();

        let (mon_w, mon_h) = crate::switcher::focused_monitor_size().unwrap_or((1920, 1080));
        let scale = cfg.overview.scale.clamp(0.45, 0.95);
        let modal_w = ((mon_w as f32) * scale).round() as i32;
        let modal_max_h = ((mon_h as f32) * 0.84).round() as i32;

        let window = gtk::Window::builder()
            .application(&self.app)
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("cls-overview");
        window.add_css_class("from-center");
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-overview")));
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(-1);
        if let Some(m) = focused_monitor(&st).and_then(|m| crate::switcher::gdk_monitor(&m.name)) {
            window.set_monitor(Some(&m));
        }

        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .width_request(modal_w.clamp(480, mon_w - 40))
            .css_classes(["overview"])
            .build();

        // ---- Header Bar: Title + Live Preview Mode Switcher + Settings Button ----
        let mode_bar = gtk::Box::builder().spacing(4).valign(gtk::Align::Center).build();
        let make_mode_btn = |label: &str, mode: OverviewPreviewMode, group: Option<&gtk::ToggleButton>| {
            let mut b = gtk::ToggleButton::builder()
                .label(label)
                .active(cfg.overview.preview_mode == mode)
                .css_classes(["flyout-tab"])
                .focusable(false);
            if let Some(g) = group {
                b = b.group(g);
            }
            let btn = b.build();
            let weak = Rc::downgrade(self);
            btn.connect_toggled(move |tb| {
                if !tb.is_active() {
                    return;
                }
                let Some(ov) = weak.upgrade() else { return };
                if ov.config.borrow().overview.preview_mode == mode {
                    return;
                }
                {
                    let mut c = ov.config.borrow_mut();
                    c.overview.preview_mode = mode;
                    let _ = c.save(&cls_config::config_path());
                }
                ov.restart_capture_if_needed();
                ov.rebuild_grid_if_open();
            });
            btn
        };
        let btn_live = make_mode_btn("Live", OverviewPreviewMode::Live, None);
        let btn_simple = make_mode_btn("Simple", OverviewPreviewMode::Simplified, Some(&btn_live));
        let btn_icons = make_mode_btn("Icons", OverviewPreviewMode::Icons, Some(&btn_live));
        mode_bar.append(&btn_live);
        mode_bar.append(&btn_simple);
        mode_bar.append(&btn_icons);

        let settings_btn = gtk::Button::builder()
            .icon_name("preferences-system-symbolic")
            .tooltip_text("Overview settings")
            .css_classes(["flyout-icon-btn"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .margin_start(6)
            .build();
        {
            let weak = Rc::downgrade(self);
            settings_btn.connect_clicked(move |_| {
                if let Some(ov) = weak.upgrade() {
                    ov.close();
                }
                crate::spawn_settings(Some("overview"));
            });
        }
        mode_bar.append(&settings_btn);

        let (header, _, _, subtitle) = crate::flyout::header(
            "preferences-desktop-multitasking-symbolic",
            "Workspaces",
            Some("Overview"),
            Some(&mode_bar.upcast()),
        );
        panel.append(&header);

        // ---- Workspace Grid ----
        let cols = cfg.overview.columns.clamp(2, 6);
        let grid = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(false)
            .homogeneous(true)
            .min_children_per_line(cols)
            .max_children_per_line(cols)
            .column_spacing(14)
            .row_spacing(14)
            .valign(gtk::Align::Start)
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&grid)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height((modal_max_h - 96).max(260))
            .build();
        panel.append(&scrolled);

        let footer = gtk::Label::builder()
            .label("Click window to focus  ·  Drag window to move workspace  ·  1–9 jump  ·  Arrows + Enter  ·  Esc close")
            .css_classes(["overview-footer"])
            .halign(gtk::Align::Center)
            .build();
        panel.append(&footer);

        let stage = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["overview-stage"])
            .build();
        stage.append(&panel);
        window.set_child(Some(&stage));

        // Keyboard controller
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let weak = Rc::downgrade(self);
            keys.connect_key_pressed(move |_, key, _, mods| {
                let Some(ov) = weak.upgrade() else { return glib::Propagation::Proceed };
                match key {
                    gdk::Key::Escape => {
                        ov.close();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Tab if mods.contains(gdk::ModifierType::SUPER_MASK) => {
                        ov.close();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Right => {
                        ov.move_selection(1);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Left => {
                        ov.move_selection(-1);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Down => {
                        let cols = ov.ui.borrow().as_ref().map_or(3, |u| u.cols.get() as isize);
                        ov.move_selection(cols);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Up => {
                        let cols = ov.ui.borrow().as_ref().map_or(3, |u| u.cols.get() as isize);
                        ov.move_selection(-cols);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                        ov.activate_selected();
                        return glib::Propagation::Stop;
                    }
                    k => {
                        if let Some(ch) = k.to_unicode()
                            && ('1'..='9').contains(&ch)
                        {
                            let num = (ch as u8 - b'0') as i64;
                            ov.jump_to_number(num);
                            return glib::Propagation::Stop;
                        }
                    }
                }
                glib::Propagation::Proceed
            });
        }
        window.add_controller(keys);

        let dim = cfg.theme.modal_darken_background;
        {
            let weak = Rc::downgrade(self);
            self.backdrop.show_with_dim(&self.app, dim, move || {
                if let Some(ov) = weak.upgrade() {
                    ov.close();
                }
            });
        }

        let ui = Ui {
            window: window.clone(),
            grid,
            subtitle,
            ws_cards: RefCell::new(Vec::new()),
            selected_idx: Cell::new(0),
            live_targets: Rc::new(RefCell::new(Vec::new())),
            textures: Rc::new(RefCell::new(HashMap::new())),
            _worker: RefCell::new(None),
            cols: Cell::new(cols),
        };
        *self.ui.borrow_mut() = Some(ui);
        self.rebuild_grid_if_open();
        self.restart_capture_if_needed();

        window.present();
        let w_weak = window.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(16), move || {
            if let Some(w) = w_weak.upgrade() {
                w.remove_css_class("entering");
                w.queue_draw();
            }
        });
    }

    pub fn close(&self) {
        self.close_with_delay(185);
    }

    fn select_and_close(&self, target: PendingSwitch, close_on_select: bool) {
        *self.pending_switch.borrow_mut() = Some(target.clone());
        if close_on_select {
            // Fast fade-out, then destroy the exclusive layer surface and dispatch the switch
            // strictly afterwards so Hyprland's layer-unmap focus restore never snaps back.
            self.close_with_delay(100);
        } else {
            run_switch(&target);
        }
    }

    fn close_with_delay(&self, leave_ms: u64) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.backdrop.hide();
        let pending = self.pending_switch.borrow_mut().take();
        if let Some(ui) = self.ui.borrow_mut().take() {
            // Stop the live capture thread and release cached backdrop immediately on close.
            ui._worker.borrow_mut().take();
            ui.textures.borrow_mut().clear();
            self.wall_cache.borrow_mut().take();
            ui.window.set_keyboard_mode(KeyboardMode::None);
            ui.window.remove_css_class("entering");
            ui.window.add_css_class("leaving");
            ui.window.queue_draw();
            let weak = ui.window.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(leave_ms), move || {
                if let Some(w) = weak.upgrade() {
                    let display = gtk::prelude::WidgetExt::display(&w);
                    w.destroy();
                    display.flush();
                    crate::memory::trim_later();
                }
                if let Some(target) = pending {
                    // Wait one compositor frame after wl_surface::destroy so Hyprland finishes
                    // releasing the exclusive layer grab before switching workspace/window.
                    glib::timeout_add_local_once(Duration::from_millis(25), move || {
                        run_switch(&target);
                    });
                }
            });
        } else if let Some(target) = pending {
            run_switch(&target);
        }
    }

    fn restart_capture_if_needed(&self) {
        let gen_id = self.generation.get().wrapping_add(1);
        self.generation.set(gen_id);
        let cfg = self.config.borrow().overview.clone();
        let ui_borrow = self.ui.borrow();
        let Some(ui) = ui_borrow.as_ref() else { return };

        // Stop any previous worker first.
        ui._worker.borrow_mut().take();
        if cfg.preview_mode != OverviewPreviewMode::Live {
            return;
        }

        let (mon_w, _) = crate::switcher::focused_monitor_size().unwrap_or((1920, 1080));
        let cols = cfg.columns.clamp(2, 6) as f32;
        let max_dim = (((mon_w as f32 * cfg.scale.clamp(0.45, 0.95)) / cols) * 1.15).round() as u32;
        let (worker, rx) = capture::start(max_dim.clamp(240, 640), cfg.live_fps);
        *ui._worker.borrow_mut() = Some(worker);

        let targets = ui.live_targets.clone();
        let textures = ui.textures.clone();
        let gen_cell = self.generation.clone();
        glib::spawn_future_local(async move {
            while let Ok(frame) = rx.recv().await {
                if gen_cell.get() != gen_id {
                    break;
                }
                let capture::CapturedFrame { identifier, app_id, title, width, height, rgba } = frame;
                let bytes = glib::Bytes::from_owned(rgba);
                let tex = gdk::MemoryTexture::new(
                    width as i32,
                    height as i32,
                    gdk::MemoryFormat::R8g8b8a8,
                    &bytes,
                    (width * 4) as usize,
                );
                let tex: gdk::Texture = tex.upcast();
                apply_captured_frame(&targets.borrow(), &mut textures.borrow_mut(), &identifier, &app_id, &title, &tex);
            }
        });
    }

    fn wallpaper_thumb(&self) -> Option<gdk::Texture> {
        let cfg = self.config.borrow();
        if !cfg.overview.show_wallpaper {
            return None;
        }
        let path = crate::matugen::source_wallpaper(&cfg)?;
        if let Some((cached_path, tex)) = self.wall_cache.borrow().as_ref()
            && *cached_path == path
        {
            return Some(tex.clone());
        }
        let pb = Pixbuf::from_file_at_scale(&path, 480, 300, true).ok()?;
        let tex = gdk::Texture::for_pixbuf(&pb);
        *self.wall_cache.borrow_mut() = Some((path, tex.clone()));
        Some(tex)
    }

    fn rebuild_grid_if_open(self: &Rc<Self>) {
        let cfg = self.config.borrow().clone();
        let st = self.state.borrow().clone();
        let wall_tex = self.wallpaper_thumb();

        let ui_borrow = self.ui.borrow();
        let Some(ui) = ui_borrow.as_ref() else { return };

        let cols = cfg.overview.columns.clamp(2, 6);
        ui.cols.set(cols);
        ui.grid.set_min_children_per_line(cols);
        ui.grid.set_max_children_per_line(cols);

        let (mon_w, mon_h) = crate::switcher::focused_monitor_size().unwrap_or((1920, 1080));
        let modal_w = ((mon_w as f32) * cfg.overview.scale.clamp(0.45, 0.95)).round() as i32;
        let inner_w = (modal_w - 48 - (cols as i32 - 1) * 14).max(200);
        let tile_w = (inner_w / cols as i32).clamp(180, 620);
        let aspect = (mon_h as f32 / mon_w.max(1) as f32).clamp(0.45, 0.85);
        let tile_h = ((tile_w as f32) * aspect).round() as i32;

        let entries = collect_workspaces(&st, &cfg);
        let total_wins: usize = entries.iter().map(|e| e.clients.len()).sum();
        let mode_str = match cfg.overview.preview_mode {
            OverviewPreviewMode::Live => "Live previews",
            OverviewPreviewMode::Simplified => "Simplified layout",
            OverviewPreviewMode::Icons => "App icons",
        };
        ui.subtitle.set_text(&format!(
            "{} workspace{} · {} window{} · {mode_str}",
            entries.len(),
            if entries.len() == 1 { "" } else { "s" },
            total_wins,
            if total_wins == 1 { "" } else { "s" },
        ));

        ui.grid.remove_all();
        ui.ws_cards.borrow_mut().clear();
        ui.live_targets.borrow_mut().clear();

        let active_client_addr = st
            .clients
            .iter()
            .filter(|c| c.mapped)
            .min_by_key(|c| c.focus_history_id)
            .map(|c| c.address.clone())
            .unwrap_or_default();

        let close_on_select = cfg.overview.close_on_select;
        let show_titles = cfg.overview.show_window_titles;
        let preview_mode = cfg.overview.preview_mode;
        let cached_tex = ui.textures.borrow();

        for (idx, entry) in entries.iter().enumerate() {
            let card = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(6)
                .css_classes(if entry.active {
                    vec!["overview-ws", "active"]
                } else {
                    vec!["overview-ws"]
                })
                .build();

            // Header strip: Workspace label + window count pill
            let top = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
            let ws_title = if cfg.overview.all_monitors && !entry.monitor.is_empty() {
                format!("Workspace {} · {}", entry.label, entry.monitor)
            } else {
                format!("Workspace {}", entry.label)
            };
            top.append(
                &gtk::Label::builder()
                    .label(&ws_title)
                    .css_classes(["overview-ws-title"])
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build(),
            );
            let count_txt = match entry.clients.len() {
                0 => "Empty".to_owned(),
                1 => "1 window".to_owned(),
                n => format!("{n} windows"),
            };
            top.append(&gtk::Label::builder().label(&count_txt).css_classes(["flyout-stat-pill"]).build());
            card.append(&top);

            // Preview canvas
            let overlay = gtk::Overlay::builder()
                .width_request(tile_w)
                .height_request(tile_h)
                .overflow(gtk::Overflow::Hidden)
                .css_classes(["overview-canvas"])
                .build();

            // Optional wallpaper backdrop
            if let Some(ref tex) = wall_tex {
                let bg = gtk::Picture::builder()
                    .paintable(tex)
                    .content_fit(gtk::ContentFit::Cover)
                    .can_shrink(true)
                    .width_request(tile_w)
                    .height_request(tile_h)
                    .css_classes(["overview-wallpaper"])
                    .build();
                overlay.set_child(Some(&bg));
            } else {
                let bg = gtk::Box::builder()
                    .width_request(tile_w)
                    .height_request(tile_h)
                    .css_classes(["overview-wallpaper-empty"])
                    .build();
                overlay.set_child(Some(&bg));
            }

            if entry.clients.is_empty() {
                let empty_box = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(4)
                    .halign(gtk::Align::Center)
                    .valign(gtk::Align::Center)
                    .build();
                let plus = gtk::Image::from_icon_name("list-add-symbolic");
                plus.set_pixel_size(24);
                plus.add_css_class("overview-empty-icon");
                empty_box.append(&plus);
                empty_box.append(&gtk::Label::builder().label("Empty").css_classes(["flyout-muted"]).build());
                overlay.add_overlay(&empty_box);
            } else if preview_mode == OverviewPreviewMode::Icons {
                let icons_flow = gtk::FlowBox::builder()
                    .selection_mode(gtk::SelectionMode::None)
                    .homogeneous(true)
                    .max_children_per_line(4)
                    .column_spacing(8)
                    .row_spacing(8)
                    .halign(gtk::Align::Center)
                    .valign(gtk::Align::Center)
                    .margin_start(10)
                    .margin_end(10)
                    .margin_top(10)
                    .margin_bottom(10)
                    .build();
                for client in &entry.clients {
                    let is_focused = client.address == active_client_addr;
                    let item = build_icon_window_tile(
                        client,
                        is_focused,
                        show_titles,
                        close_on_select,
                        Rc::downgrade(self),
                    );
                    icons_flow.insert(&gtk::FlowBoxChild::builder().focusable(false).child(&item).build(), -1);
                }
                overlay.add_overlay(&icons_flow);
            } else {
                // Live or Simplified: proportional mini desktop layout!
                let fixed = gtk::Fixed::builder()
                    .width_request(tile_w)
                    .height_request(tile_h)
                    .build();
                // Draw tiled windows first, floating windows on top (matching Hyprland z-order).
                let mut sorted: Vec<&Client> = entry.clients.iter().collect();
                sorted.sort_by_key(|c| (c.floating, -c.focus_history_id));

                for client in sorted {
                    let (wx, wy, ww, wh) = project_window_rect(client, entry.mon_rect, tile_w, tile_h);
                    let is_focused = client.address == active_client_addr;
                    let existing_tex = cached_tex.get(&client.address);
                    let (win_widget, maybe_target) = build_spatial_window_card(
                        client,
                        ww,
                        wh,
                        is_focused,
                        preview_mode,
                        show_titles,
                        close_on_select,
                        existing_tex,
                        Rc::downgrade(self),
                    );
                    if let Some(target) = maybe_target {
                        ui.live_targets.borrow_mut().push(target);
                    }
                    fixed.put(&win_widget, f64::from(wx), f64::from(wy));
                }
                overlay.add_overlay(&fixed);
            }

            card.append(&overlay);

            // Click on workspace card background -> switch to this workspace
            let click = gtk::GestureClick::builder().button(1).build();
            let ws_id = entry.ws_id;
            let mon_name = entry.monitor.clone();
            let per_monitor = cfg.workspaces.per_monitor;
            let ov_weak = Rc::downgrade(self);
            click.connect_released(move |_, _, _, _| {
                let target = PendingSwitch::Workspace {
                    ws_id,
                    monitor: mon_name.clone(),
                    per_monitor,
                };
                if let Some(ov) = ov_weak.upgrade() {
                    ov.select_and_close(target, close_on_select);
                } else {
                    run_switch(&target);
                }
            });
            card.add_controller(click);

            // Drop target: drop any dragged window card onto this workspace to move it here!
            let drop_target = gtk::DropTarget::new(String::static_type(), gdk::DragAction::MOVE | gdk::DragAction::COPY);
            {
                let card_w = card.downgrade();
                drop_target.connect_enter(move |_, _, _| {
                    if let Some(c) = card_w.upgrade() {
                        c.add_css_class("drop-hover");
                    }
                    gdk::DragAction::MOVE
                });
            }
            {
                let card_w = card.downgrade();
                drop_target.connect_leave(move |_| {
                    if let Some(c) = card_w.upgrade() {
                        c.remove_css_class("drop-hover");
                    }
                });
            }
            {
                let card_w = card.downgrade();
                drop_target.connect_drop(move |_, val, _, _| {
                    if let Some(c) = card_w.upgrade() {
                        c.remove_css_class("drop-hover");
                    }
                    let Ok(addr) = val.get::<String>() else { return false };
                    move_window_to_workspace(&addr, ws_id);
                    true
                });
            }
            card.add_controller(drop_target);

            if entry.active {
                ui.selected_idx.set(idx);
            }
            ui.ws_cards.borrow_mut().push((ws_id, entry.monitor.clone(), card.clone()));
            let child = gtk::FlowBoxChild::builder().focusable(false).child(&card).build();
            ui.grid.insert(&child, -1);
        }

        drop(cached_tex);
        self.apply_selection_css(ui);
    }

    fn apply_selection_css(&self, ui: &Ui) {
        let cards = ui.ws_cards.borrow();
        if cards.is_empty() {
            return;
        }
        let sel = ui.selected_idx.get().min(cards.len() - 1);
        ui.selected_idx.set(sel);
        for (i, (_, _, card)) in cards.iter().enumerate() {
            if i == sel {
                card.add_css_class("selected");
            } else {
                card.remove_css_class("selected");
            }
        }
    }

    fn move_selection(&self, delta: isize) {
        let ui_borrow = self.ui.borrow();
        let Some(ui) = ui_borrow.as_ref() else { return };
        let len = ui.ws_cards.borrow().len();
        if len == 0 {
            return;
        }
        let cur = ui.selected_idx.get() as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        ui.selected_idx.set(next);
        self.apply_selection_css(ui);
    }

    fn activate_selected(&self) {
        let target = {
            let ui_borrow = self.ui.borrow();
            let Some(ui) = ui_borrow.as_ref() else { return };
            let cards = ui.ws_cards.borrow();
            cards.get(ui.selected_idx.get()).map(|(id, mon, _)| (*id, mon.clone()))
        };
        if let Some((ws_id, monitor)) = target {
            let per_monitor = self.config.borrow().workspaces.per_monitor;
            let close_on_select = self.config.borrow().overview.close_on_select;
            self.select_and_close(PendingSwitch::Workspace { ws_id, monitor, per_monitor }, close_on_select);
        }
    }

    fn jump_to_number(&self, num: i64) {
        let (ws_id, monitor) = {
            let ui_borrow = self.ui.borrow();
            let Some(ui) = ui_borrow.as_ref() else { return };
            let cards = ui.ws_cards.borrow();
            cards
                .get((num - 1).max(0) as usize)
                .map(|(id, m, _)| (*id, m.clone()))
                .unwrap_or_else(|| (num, String::new()))
        };
        let per_monitor = self.config.borrow().workspaces.per_monitor;
        let close_on_select = self.config.borrow().overview.close_on_select;
        self.select_and_close(PendingSwitch::Workspace { ws_id, monitor, per_monitor }, close_on_select);
    }
}

fn focused_monitor(state: &HyprState) -> Option<&Monitor> {
    state.monitors.iter().find(|m| m.focused).or_else(|| state.monitors.first())
}

fn collect_workspaces(state: &HyprState, config: &Config) -> Vec<WsEntry> {
    let focused_mon = focused_monitor(state).cloned();
    let monitors: Vec<&Monitor> = if config.overview.all_monitors {
        state.monitors.iter().collect()
    } else {
        focused_mon.iter().collect()
    };

    let mut out = Vec::new();
    let ws_cfg = &config.workspaces;
    let count = i64::from(ws_cfg.count.clamp(1, 20));
    let block = i64::from(ws_cfg.block_size.max(1));
    let order = cls_hypr::workspaces::monitor_order(
        &ws_cfg.monitor_order,
        state.monitors.iter().map(|m| m.name.as_str()),
    );

    for mon in monitors {
        let mon_rect = mon.logical_rect();
        // Group mapped clients on this monitor by workspace id.
        let mut by_ws: BTreeMap<i64, Vec<Client>> = BTreeMap::new();
        for c in &state.clients {
            if !c.mapped || c.workspace.id <= 0 {
                continue;
            }
            if c.monitor != mon.id {
                continue;
            }
            by_ws.entry(c.workspace.id).or_default().push(c.clone());
        }

        let base_id = if ws_cfg.per_monitor {
            let idx = order.iter().position(|n| n == &mon.name).unwrap_or(0);
            (idx as i64) * block
        } else {
            0
        };

        // Determine highest workspace slot to display on this monitor.
        let mut ws_ids: Vec<i64> = by_ws.keys().copied().collect();
        if mon.active_workspace.id > 0 && !ws_ids.contains(&mon.active_workspace.id) {
            ws_ids.push(mon.active_workspace.id);
        }

        if config.overview.show_empty_workspaces {
            let highest_local = ws_ids
                .iter()
                .filter_map(|&id| {
                    let local = id - base_id;
                    (1..=count).contains(&local).then_some(local)
                })
                .max()
                .unwrap_or(1);
            let show_up_to = (highest_local + 1).max(i64::from(config.overview.columns.clamp(2, 6))).min(count);
            for local in 1..=show_up_to {
                let id = base_id + local;
                if !ws_ids.contains(&id) {
                    ws_ids.push(id);
                }
            }
        }
        ws_ids.sort_unstable();
        ws_ids.dedup();

        for id in ws_ids {
            let local = if ws_cfg.per_monitor && id > base_id && id <= base_id + count {
                id - base_id
            } else {
                id
            };
            let clients = by_ws.remove(&id).unwrap_or_default();
            out.push(WsEntry {
                ws_id: id,
                label: local.to_string(),
                monitor: mon.name.clone(),
                mon_rect,
                active: id == mon.active_workspace.id,
                clients,
            });
        }
    }
    out
}

/// Project a client's screen rect into exact proportional `(x, y, w, h)` inside a workspace tile.
fn project_window_rect(client: &Client, mon: Rect, tile_w: i32, tile_h: i32) -> (i32, i32, i32, i32) {
    let pad = 4.0f64;
    let usable_w = (f64::from(tile_w) - pad * 2.0).max(20.0);
    let usable_h = (f64::from(tile_h) - pad * 2.0).max(20.0);
    let mw = mon.w.max(1) as f64;
    let mh = mon.h.max(1) as f64;

    let rx = ((client.at[0] - mon.x) as f64 / mw).clamp(0.0, 0.95);
    let ry = ((client.at[1] - mon.y) as f64 / mh).clamp(0.0, 0.95);
    let rw = (client.size[0].max(40) as f64 / mw).clamp(0.10, 1.0 - rx);
    let rh = (client.size[1].max(40) as f64 / mh).clamp(0.12, 1.0 - ry);

    let x = (pad + rx * usable_w).round() as i32;
    let y = (pad + ry * usable_h).round() as i32;
    let w = ((rw * usable_w).round() as i32).clamp(32, tile_w - x - 2);
    let h = ((rh * usable_h).round() as i32).clamp(26, tile_h - y - 2);
    (x, y, w, h)
}

#[allow(clippy::too_many_arguments)]
fn build_spatial_window_card(
    client: &Client,
    w: i32,
    h: i32,
    is_focused: bool,
    mode: OverviewPreviewMode,
    show_titles: bool,
    close_on_select: bool,
    cached_tex: Option<&gdk::Texture>,
    ov_weak: std::rc::Weak<Overview>,
) -> (gtk::Widget, Option<LiveTarget>) {
    let classes = if is_focused {
        vec!["overview-win", "focused"]
    } else {
        vec!["overview-win"]
    };
    let overlay = gtk::Overlay::builder()
        .width_request(w)
        .height_request(h)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(classes)
        .tooltip_text(format!("{}\nClick: focus · Drag: move workspace · Middle-click: close", window_label(client)))
        .build();

    let app_icon = window_gicon(client);
    let mut live_target = None;

    // Stylized simplified placeholder (shown permanently in Simplified mode, and while live
    // frames load in Live mode).
    let placeholder = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .width_request(w)
        .height_request(h)
        .css_classes(["overview-win-simple"])
        .build();
    let center_icon = gtk::Image::from_gicon(&app_icon);
    center_icon.set_pixel_size((w.min(h) / 3).clamp(18, 44));
    center_icon.set_vexpand(true);
    center_icon.set_halign(gtk::Align::Center);
    center_icon.set_valign(gtk::Align::Center);
    placeholder.append(&center_icon);

    if mode == OverviewPreviewMode::Live {
        let pic = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .width_request(w)
            .height_request(h)
            .visible(cached_tex.is_some())
            .build();
        if let Some(tex) = cached_tex {
            pic.set_paintable(Some(tex));
            placeholder.set_visible(false);
        }
        let body = gtk::Overlay::new();
        body.set_child(Some(&placeholder));
        body.add_overlay(&pic);
        overlay.set_child(Some(&body));

        live_target = Some(LiveTarget {
            address: client.address.clone(),
            stable_id: client.stable_id.clone(),
            class: client.class.clone(),
            title: client.title.clone(),
            picture: pic.downgrade(),
            placeholder: placeholder.upcast::<gtk::Widget>().downgrade(),
        });
    } else {
        overlay.set_child(Some(&placeholder));
    }

    // Compact bottom title & app icon pill
    if show_titles && h >= 42 {
        let badge = gtk::Box::builder()
            .spacing(5)
            .valign(gtk::Align::End)
            .halign(gtk::Align::Fill)
            .css_classes(["overview-win-bar"])
            .build();
        let mini = gtk::Image::from_gicon(&app_icon);
        mini.set_pixel_size(14);
        let lbl = gtk::Label::builder()
            .label(window_label(client))
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .single_line_mode(true)
            .css_classes(["overview-win-title"])
            .build();
        badge.append(&mini);
        badge.append(&lbl);
        overlay.add_overlay(&badge);
    }

    // Subtle close button on top-right
    if w >= 60 && h >= 44 {
        let close_btn = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Close window")
            .css_classes(["overview-win-close"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_top(4)
            .margin_end(4)
            .focusable(false)
            .build();
        let addr = client.address.clone();
        close_btn.connect_clicked(move |_| {
            close_window(&addr);
        });
        overlay.add_overlay(&close_btn);
    }

    attach_window_interactions(&overlay, client, close_on_select, ov_weak);
    (overlay.upcast(), live_target)
}

fn build_icon_window_tile(
    client: &Client,
    is_focused: bool,
    show_titles: bool,
    close_on_select: bool,
    ov_weak: std::rc::Weak<Overview>,
) -> gtk::Widget {
    let classes = if is_focused {
        vec!["overview-icon-card", "focused"]
    } else {
        vec!["overview-icon-card"]
    };
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(classes)
        .tooltip_text(format!("{}\nClick: focus · Drag: move workspace · Middle-click: close", window_label(client)))
        .build();
    let img = gtk::Image::from_gicon(&window_gicon(client));
    img.set_pixel_size(40);
    card.append(&img);
    if show_titles {
        let lbl = gtk::Label::builder()
            .label(window_label(client))
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(12)
            .single_line_mode(true)
            .css_classes(["overview-win-title"])
            .build();
        card.append(&lbl);
    }
    attach_window_interactions(&card, client, close_on_select, ov_weak);
    card.upcast()
}

fn attach_window_interactions(
    widget: &impl IsA<gtk::Widget>,
    client: &Client,
    close_on_select: bool,
    ov_weak: std::rc::Weak<Overview>,
) {
    // Left-click: focus window; Middle-click: close window
    let click = gtk::GestureClick::builder().button(0).build();
    let addr = client.address.clone();
    click.connect_released(move |g, _, _, _| match g.current_button() {
        1 => {
            g.set_state(gtk::EventSequenceState::Claimed);
            let target = PendingSwitch::Window { address: addr.clone() };
            if let Some(ov) = ov_weak.upgrade() {
                ov.select_and_close(target, close_on_select);
            } else {
                run_switch(&target);
            }
        }
        2 => {
            g.set_state(gtk::EventSequenceState::Claimed);
            close_window(&addr);
        }
        _ => {}
    });
    widget.add_controller(click);

    // Drag source: drag window card to another workspace tile!
    let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
    let addr_drag = client.address.clone();
    drag.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&addr_drag.to_value())));
    widget.add_controller(drag);
}

fn apply_captured_frame(
    targets: &[LiveTarget],
    cache: &mut HashMap<String, gdk::Texture>,
    identifier: &str,
    app_id: &str,
    title: &str,
    tex: &gdk::Texture,
) {
    let norm = |s: &str| s.trim().trim_start_matches("0x").to_ascii_lowercase();
    let fid = norm(identifier);

    // 1. Exact identifier match (stable_id or address)
    let matched = if !fid.is_empty() {
        targets.iter().find(|t| norm(&t.stable_id) == fid || norm(&t.address) == fid)
    } else {
        None
    };

    // 2. Fallback match by (app_id + title)
    let matched = matched.or_else(|| {
        targets
            .iter()
            .find(|t| t.class.eq_ignore_ascii_case(app_id) && t.title == title)
    });

    // 3. Last-resort unique app_id match
    let matched = matched.or_else(|| {
        let mut iter = targets.iter().filter(|t| t.class.eq_ignore_ascii_case(app_id));
        let first = iter.next()?;
        if iter.next().is_none() { Some(first) } else { None }
    });

    if let Some(target) = matched {
        cache.insert(target.address.clone(), tex.clone());
        if let Some(pic) = target.picture.upgrade() {
            pic.set_paintable(Some(tex));
            pic.set_visible(true);
        }
        if let Some(ph) = target.placeholder.upgrade() {
            ph.set_visible(false);
        }
    }
}

fn window_gicon(client: &Client) -> gio::Icon {
    apps::app_for_class(&client.class)
        .and_then(|a| a.icon())
        .unwrap_or_else(|| gio::ThemedIcon::from_names(&["application-x-executable-symbolic"]).upcast())
}

fn window_label(client: &Client) -> String {
    if !client.title.trim().is_empty() {
        client.title.clone()
    } else if !client.class.trim().is_empty() {
        client.class.clone()
    } else {
        "Window".into()
    }
}

fn run_switch(target: &PendingSwitch) {
    match target {
        PendingSwitch::Workspace { ws_id, monitor, per_monitor } => switch_workspace(*ws_id, monitor, *per_monitor),
        PendingSwitch::Window { address } => focus_window(address),
    }
}

fn switch_workspace(ws_id: i64, monitor: &str, per_monitor: bool) {
    let ws = cls_hypr::lua_string(&ws_id.to_string());
    let code = if monitor.is_empty() {
        format!("hl.dispatch(hl.dsp.focus({{ workspace = {ws}, on_current_monitor = {per_monitor} }}))")
    } else {
        let mon = cls_hypr::lua_string(monitor);
        format!(
            "hl.dispatch(hl.dsp.focus({{ monitor = {mon} }})) \
             hl.dispatch(hl.dsp.focus({{ workspace = {ws}, on_current_monitor = {per_monitor} }}))"
        )
    };
    if let Err(e) = cls_hypr::eval(&code) {
        eprintln!("cls: overview switch_workspace failed: {e}");
    }
}

fn focus_window(address: &str) {
    let sel = cls_hypr::lua_string(&format!("address:{address}"));
    let code = format!(
        "local sel = {sel} \
         hl.dispatch(hl.dsp.focus({{ window = sel }})) \
         hl.dispatch(hl.dsp.window.alter_zorder({{ mode = \"top\", window = sel }}))"
    );
    if let Err(e) = cls_hypr::eval(&code) {
        eprintln!("cls: overview focus_window failed: {e}");
    }
}

fn close_window(address: &str) {
    let sel = cls_hypr::lua_string(&format!("address:{address}"));
    if let Err(e) = cls_hypr::dispatch(&format!("hl.dsp.window.close({{ window = {sel} }})")) {
        eprintln!("cls: overview close_window failed: {e}");
    }
}

fn move_window_to_workspace(address: &str, ws_id: i64) {
    let sel = cls_hypr::lua_string(&format!("address:{address}"));
    let ws = cls_hypr::lua_string(&ws_id.to_string());
    let code = format!("hl.dispatch(hl.dsp.window.move({{ workspace = {ws}, window = {sel}, follow = false }}))");
    if let Err(e) = cls_hypr::eval(&code) {
        eprintln!("cls: overview move_window_to_workspace failed: {e}");
    }
}
