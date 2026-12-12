//! Standalone Process Monitor overlay (`SUPER + M` / `cls ipc processes`).
//! Live CPU/RAM summary + searchable/sortable process table with two-click Terminate.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use cls_config::{Config, NAMESPACE_PREFIX};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use crate::backdrop::Backdrop;
use crate::proc_stats::{ProcessSampler, format_mib, format_uptime, terminate_process};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortBy {
    Cpu,
    Memory,
    Vram,
    Name,
}

pub struct ProcessMonitor {
    app: gtk::Application,
    config: RefCell<Config>,
    backdrop: Backdrop,
    window: RefCell<Option<gtk::Window>>,
}

impl ProcessMonitor {
    pub fn new(app: &gtk::Application, config: &Config) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            config: RefCell::new(config.clone()),
            backdrop: Backdrop::default(),
            window: RefCell::new(None),
        })
    }

    pub fn set_config(&self, config: &Config) {
        *self.config.borrow_mut() = config.clone();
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
        let dim = self.config.borrow().theme.modal_darken_background;
        let weak = Rc::downgrade(self);
        self.backdrop.show_with_dim(&self.app, dim, move || {
            if let Some(pm) = weak.upgrade() {
                pm.close();
            }
        });

        let (mut width, mut height) = (740, 540);
        if let Some((mw, mh)) = crate::switcher::focused_monitor_size() {
            width = width.min((mw - 32).max(320));
            height = height.min((mh - 32).max(260));
        }

        let window = gtk::Window::builder()
            .application(&self.app)
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("cls-processes");
        window.add_css_class("from-center");
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-processes")));
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(-1);

        if let Some(mon) = cls_hypr::monitors()
            .ok()
            .and_then(|ms| ms.into_iter().find(|m| m.focused).map(|m| m.name))
            && let Some(m) = crate::switcher::gdk_monitor(&mon)
        {
            window.set_monitor(Some(&m));
        }

        let stage = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["process-stage"])
            .build();
        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .width_request(width)
            .height_request(height)
            .css_classes(["process-monitor"])
            .build();

        let close_btn = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flyout-icon-btn"])
            .tooltip_text("Close (Esc)")
            .build();
        {
            let weak = Rc::downgrade(self);
            close_btn.connect_clicked(move |_| {
                if let Some(pm) = weak.upgrade() {
                    pm.close();
                }
            });
        }
        let (header, _, _, subtitle) = crate::flyout::header(
            "utilities-system-monitor-symbolic",
            "Process Monitor",
            Some("Sampling…"),
            Some(&close_btn.upcast()),
        );
        panel.append(&header);

        // Summary cards: CPU, System RAM, and GPU VRAM (kept strictly separate)
        let cards = gtk::Box::builder().spacing(8).homogeneous(true).build();
        let cpu_card = crate::flyout::card();
        let cpu_lbl = gtk::Label::builder().label("CPU —%").css_classes(["flyout-title"]).xalign(0.0).build();
        let cpu_bar = gtk::ProgressBar::builder().css_classes(["flyout-bar"]).build();
        let cpu_sub = gtk::Label::builder()
            .css_classes(["flyout-muted"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        cpu_card.append(&cpu_lbl);
        cpu_card.append(&cpu_bar);
        cpu_card.append(&cpu_sub);

        let mem_card = crate::flyout::card();
        let mem_lbl = gtk::Label::builder().label("RAM —%").css_classes(["flyout-title"]).xalign(0.0).build();
        let mem_bar = gtk::ProgressBar::builder().css_classes(["flyout-bar", "accent-secondary"]).build();
        let mem_sub = gtk::Label::builder()
            .css_classes(["flyout-muted"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        mem_card.append(&mem_lbl);
        mem_card.append(&mem_bar);
        mem_card.append(&mem_sub);

        let vram_card = crate::flyout::card();
        let vram_lbl = gtk::Label::builder().label("VRAM —%").css_classes(["flyout-title"]).xalign(0.0).build();
        let vram_bar = gtk::ProgressBar::builder().css_classes(["flyout-bar", "accent-tertiary"]).build();
        let vram_sub = gtk::Label::builder()
            .css_classes(["flyout-muted"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        vram_card.append(&vram_lbl);
        vram_card.append(&vram_bar);
        vram_card.append(&vram_sub);

        cards.append(&cpu_card);
        cards.append(&mem_card);
        cards.append(&vram_card);
        panel.append(&cards);

        // Filter + Sort toolbar
        let toolbar = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Filter processes by name or PID…")
            .hexpand(true)
            .build();
        let cpu_sort = gtk::ToggleButton::builder().label("CPU").active(true).css_classes(["flyout-tab"]).build();
        let mem_sort = gtk::ToggleButton::builder().label("RAM").css_classes(["flyout-tab"]).group(&cpu_sort).build();
        let vram_sort = gtk::ToggleButton::builder().label("VRAM").css_classes(["flyout-tab"]).group(&cpu_sort).build();
        let name_sort = gtk::ToggleButton::builder().label("Name").css_classes(["flyout-tab"]).group(&cpu_sort).build();
        toolbar.append(&search);
        toolbar.append(&cpu_sort);
        toolbar.append(&mem_sort);
        toolbar.append(&vram_sort);
        toolbar.append(&name_sort);
        panel.append(&toolbar);

        // Column header row
        let col_hdr = gtk::Box::builder().spacing(8).margin_start(8).margin_end(8).build();
        col_hdr.append(&gtk::Label::builder().label("Process").css_classes(["flyout-section"]).xalign(0.0).hexpand(true).build());
        col_hdr.append(&gtk::Label::builder().label("PID").css_classes(["flyout-section"]).width_chars(7).xalign(1.0).build());
        col_hdr.append(&gtk::Label::builder().label("CPU").css_classes(["flyout-section"]).width_chars(7).xalign(1.0).build());
        col_hdr.append(&gtk::Label::builder().label("RAM").css_classes(["flyout-section"]).width_chars(9).xalign(1.0).build());
        col_hdr.append(&gtk::Label::builder().label("VRAM").css_classes(["flyout-section"]).width_chars(9).xalign(1.0).build());
        col_hdr.append(&gtk::Label::builder().label("").width_chars(7).build());
        panel.append(&col_hdr);

        // Process rows list
        let rows_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&rows_box)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        panel.append(&scrolled);

        stage.append(&panel);
        window.set_child(Some(&stage));

        let sampler = Rc::new(RefCell::new(ProcessSampler::new()));
        let sort_by = Rc::new(Cell::new(SortBy::Cpu));
        let armed_pid: Rc<Cell<Option<u32>>> = Rc::new(Cell::new(None));

        let refresh_ui = Rc::new({
            let sampler = sampler.clone();
            let sort_by = sort_by.clone();
            let armed_pid = armed_pid.clone();
            let search = search.clone();
            let rows_box = rows_box.clone();
            let subtitle = subtitle.clone();
            let cpu_lbl = cpu_lbl.clone();
            let cpu_bar = cpu_bar.clone();
            let cpu_sub = cpu_sub.clone();
            let mem_lbl = mem_lbl.clone();
            let mem_bar = mem_bar.clone();
            let mem_sub = mem_sub.clone();
            let vram_card = vram_card.clone();
            let vram_lbl = vram_lbl.clone();
            let vram_bar = vram_bar.clone();
            let vram_sub = vram_sub.clone();
            move || {
                let (cpu, mem, vram, mut procs) = sampler.borrow_mut().sample_all();
                subtitle.set_text(&format!(
                    "{} processes  ·  load {:.2} {:.2}  ·  up {}",
                    procs.len(),
                    cpu.load_avg.0,
                    cpu.load_avg.1,
                    format_uptime(cpu.uptime_secs)
                ));
                cpu_lbl.set_text(&format!("CPU {:.1}%", cpu.overall_pct));
                cpu_bar.set_fraction((cpu.overall_pct / 100.0).clamp(0.0, 1.0));
                cpu_sub.set_text(if cpu.model.is_empty() { "All cores" } else { &cpu.model });

                let used_g = mem.used_kb as f64 / 1024.0 / 1024.0;
                let total_g = mem.total_kb as f64 / 1024.0 / 1024.0;
                let mem_ratio = if mem.total_kb > 0 { mem.used_kb as f64 / mem.total_kb as f64 } else { 0.0 };
                mem_lbl.set_text(&format!("System RAM {:.0}%", mem_ratio * 100.0));
                mem_bar.set_fraction(mem_ratio.clamp(0.0, 1.0));
                if mem.apps_kb > 0 {
                    mem_sub.set_text(&format!(
                        "{used_g:.1} / {total_g:.1} GiB · Apps {} · Kern {}",
                        format_mib(mem.apps_kb as f64 / 1024.0),
                        format_mib(mem.kernel_kb as f64 / 1024.0),
                    ));
                } else {
                    mem_sub.set_text(&format!("{used_g:.1} / {total_g:.1} GiB"));
                }
                if mem.gpu_gtt_kb > 0 || mem.gpu_reclaim_kb > 0 {
                    mem_sub.set_tooltip_text(Some(&format!(
                        "Excludes {} GPU GTT and {} reclaimable GPU pool",
                        format_mib(mem.gpu_gtt_kb as f64 / 1024.0),
                        format_mib(mem.gpu_reclaim_kb as f64 / 1024.0),
                    )));
                } else {
                    mem_sub.set_tooltip_text(None);
                }

                vram_card.set_visible(vram.available());
                if vram.available() {
                    let ratio = vram.ratio();
                    let busy_suffix = vram.busy_pct.map(|b| format!(" · GPU {b}%")).unwrap_or_default();
                    vram_lbl.set_text(&format!("VRAM {:.0}%{busy_suffix}", ratio * 100.0));
                    vram_bar.set_fraction(ratio);
                    if vram.is_apu() {
                        vram_sub.set_text(&format!(
                            "{} VRAM · {} GTT",
                            format_mib(vram.dedicated_used_kb as f64 / 1024.0),
                            format_mib(vram.gtt_used_kb as f64 / 1024.0),
                        ));
                    } else {
                        vram_sub.set_text(&format!(
                            "{} / {}",
                            format_mib(vram.used_kb as f64 / 1024.0),
                            format_mib(vram.total_kb as f64 / 1024.0),
                        ));
                    }
                }

                let q = search.text().trim().to_lowercase();
                if !q.is_empty() {
                    procs.retain(|p| p.name.to_lowercase().contains(&q) || p.pid.to_string().contains(&q));
                }
                match sort_by.get() {
                    SortBy::Cpu => procs.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct).then(b.mem_mib.total_cmp(&a.mem_mib))),
                    SortBy::Memory => procs.sort_by(|a, b| b.mem_mib.total_cmp(&a.mem_mib).then(b.vram_mib.total_cmp(&a.vram_mib))),
                    SortBy::Vram => procs.sort_by(|a, b| b.vram_mib.total_cmp(&a.vram_mib).then(b.mem_mib.total_cmp(&a.mem_mib))),
                    SortBy::Name => procs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
                }
                procs.truncate(60);

                while let Some(c) = rows_box.first_child() {
                    rows_box.remove(&c);
                }
                for p in procs {
                    let row = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).css_classes(["proc-row"]).build();
                    let name = gtk::Label::builder()
                        .label(&p.name)
                        .xalign(0.0)
                        .hexpand(true)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .build();
                    let pid_lbl = gtk::Label::builder()
                        .label(format!("{}", p.pid))
                        .css_classes(["flyout-muted"])
                        .width_chars(7)
                        .xalign(1.0)
                        .build();
                    let cpu_col = gtk::Label::builder()
                        .label(format!("{:>5.1}%", p.cpu_pct))
                        .css_classes(["flyout-muted"])
                        .width_chars(7)
                        .xalign(1.0)
                        .build();
                    let ram_col = gtk::Label::builder()
                        .label(format_mib(p.mem_mib))
                        .css_classes(["flyout-muted"])
                        .width_chars(9)
                        .xalign(1.0)
                        .build();
                    let vram_text = if p.vram_mib >= 0.5 { format_mib(p.vram_mib) } else { "—".to_owned() };
                    let vram_col = gtk::Label::builder()
                        .label(vram_text)
                        .css_classes(["flyout-muted"])
                        .width_chars(9)
                        .xalign(1.0)
                        .build();
                    let is_armed = armed_pid.get() == Some(p.pid);
                    let kill_btn = gtk::Button::builder()
                        .label(if is_armed { "Confirm" } else { "End" })
                        .css_classes(if is_armed { vec!["proc-kill-btn", "confirm"] } else { vec!["proc-kill-btn"] })
                        .focusable(false)
                        .build();
                    let pid = p.pid;
                    let armed_pid = armed_pid.clone();
                    kill_btn.connect_clicked(move |btn| {
                        if armed_pid.get() == Some(pid) {
                            armed_pid.set(None);
                            if terminate_process(pid) {
                                btn.set_label("Sent");
                                btn.set_sensitive(false);
                                btn.remove_css_class("confirm");
                            }
                        } else {
                            armed_pid.set(Some(pid));
                            btn.set_label("Confirm");
                            btn.add_css_class("confirm");
                        }
                    });
                    row.append(&name);
                    row.append(&pid_lbl);
                    row.append(&cpu_col);
                    row.append(&ram_col);
                    row.append(&vram_col);
                    row.append(&kill_btn);
                    rows_box.append(&row);
                }
            }
        });

        for (btn, mode) in [
            (&cpu_sort, SortBy::Cpu),
            (&mem_sort, SortBy::Memory),
            (&vram_sort, SortBy::Vram),
            (&name_sort, SortBy::Name),
        ] {
            let sort_by = sort_by.clone();
            // Weak: `refresh_ui` holds the widgets, so a strong handler would keep them
            // (and the process tables) alive after the window closes. The 1.5 s timer
            // owns it and stops once the window is gone.
            let r = Rc::downgrade(&refresh_ui);
            btn.connect_toggled(move |b| {
                if b.is_active() {
                    sort_by.set(mode);
                    if let Some(r) = r.upgrade() {
                        r();
                    }
                }
            });
        }
        {
            let r = Rc::downgrade(&refresh_ui);
            search.connect_search_changed(move |_| {
                if let Some(r) = r.upgrade() {
                    r();
                }
            });
        }

        refresh_ui();
        let w_weak = window.downgrade();
        let r2 = refresh_ui.clone();
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            if w_weak.upgrade().is_some() {
                r2();
            }
        });
        let w_weak = window.downgrade();
        glib::timeout_add_local(Duration::from_millis(1500), move || match w_weak.upgrade() {
            Some(_) => {
                refresh_ui();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(pm) = weak.upgrade() {
                    pm.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);

        window.present();
        search.grab_focus();
        let w_weak = window.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(16), move || {
            if let Some(w) = w_weak.upgrade() {
                w.remove_css_class("entering");
                w.queue_draw();
            }
        });
        *self.window.borrow_mut() = Some(window);
    }
}
