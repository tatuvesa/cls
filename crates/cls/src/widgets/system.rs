//! CPU and memory usage from /proc. These are the only widgets that poll, because Linux
//! has no event for "CPU usage changed"; the interval is configurable and a timer only
//! exists while such a widget is on a bar.
//!
//! Clicking CPU or Memory opens a live System Monitor flyout showing per-core CPU bars,
//! load/uptime, memory/swap breakdown, and the top processes by CPU or memory.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{cairo, glib};
use gtk4::prelude::*;

use cls_config::MemoryFormat;

use crate::flyout::FlyoutHost;
use crate::proc_stats::{ProcessSampler, format_mib, format_uptime, read_mem_snapshot, read_vram_snapshot};

use super::{BarContext, Widget};

thread_local! {
    /// Most recent CPU usage, shared by every CPU widget.
    static LAST_CPU: Cell<Option<f64>> = const { Cell::new(None) };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemTab {
    Cpu,
    Memory,
    Vram,
}

/// Percentage busy from total and idle jiffies.
fn usage(total: u64, idle: u64) -> Option<f64> {
    (total > 0).then(|| 100.0 * (1.0 - idle as f64 / total as f64))
}

pub struct System {
    button: gtk::Button,
}

impl System {
    pub fn cpu(ctx: &BarContext) -> Self {
        let label = Self::label("cpu", ctx);
        let prefix = if ctx.vertical { "" } else { "CPU " };
        let first = read_cpu();
        let initial = LAST_CPU.get().or_else(|| first.and_then(|(total, idle)| usage(total, idle)));
        if let Some(pct) = initial {
            set_text(&label, &format!("{prefix}{pct:.0}%"));
        }
        let last = Rc::new(Cell::new(first));
        Self::every(ctx, &label, move |label| {
            let now = read_cpu();
            let (Some(prev), Some(cur)) = (last.get(), now) else { return };
            let total = cur.0.saturating_sub(prev.0);
            if total < 10 {
                return;
            }
            if let Some(pct) = usage(total, cur.1.saturating_sub(prev.1)) {
                LAST_CPU.set(Some(pct));
                set_text(label, &format!("{prefix}{pct:.0}%"));
            }
            last.set(now);
        });
        let button = Self::wrap_button(&label, "cpu", "CPU usage — click for live processes", ctx, SystemTab::Cpu);
        Self { button }
    }

    pub fn memory(ctx: &BarContext) -> Self {
        let label = Self::label("memory", ctx);
        let format = ctx.config.widgets.system.memory_format;
        let prefix = if ctx.vertical { "" } else { "RAM " };
        Self::every(ctx, &label, move |label| {
            let mem = read_mem_snapshot();
            if mem.total_kb > 0 {
                let text = match format {
                    MemoryFormat::Percent => format!("{prefix}{:.0}%", 100.0 * mem.used_kb as f64 / mem.total_kb as f64),
                    MemoryFormat::Used => format!("{prefix}{:.1}G", mem.used_kb as f64 / 1024.0 / 1024.0),
                };
                set_text(label, &text);
            }
        });
        let button = Self::wrap_button(&label, "memory", "System RAM usage — click for top apps", ctx, SystemTab::Memory);
        Self { button }
    }

    pub fn vram(ctx: &BarContext) -> Self {
        let label = Self::label("vram", ctx);
        let format = ctx.config.widgets.system.memory_format;
        let prefix = if ctx.vertical { "" } else { "VRAM " };
        Self::every(ctx, &label, move |label| {
            let vram = read_vram_snapshot();
            let text = if vram.available() {
                match format {
                    MemoryFormat::Percent => format!("{prefix}{:.0}%", vram.ratio() * 100.0),
                    MemoryFormat::Used => {
                        let mib = vram.used_kb as f64 / 1024.0;
                        if mib >= 1024.0 {
                            format!("{prefix}{:.1}G", mib / 1024.0)
                        } else {
                            format!("{prefix}{:.0}M", mib)
                        }
                    }
                }
            } else {
                format!("{prefix}—")
            };
            set_text(label, &text);
        });
        let button = Self::wrap_button(&label, "vram", "GPU VRAM usage — click for GPU breakdown", ctx, SystemTab::Vram);
        Self { button }
    }

    fn wrap_button(
        label: &gtk::Label,
        class: &str,
        tooltip: &str,
        ctx: &BarContext,
        tab: SystemTab,
    ) -> gtk::Button {
        let button = gtk::Button::builder()
            .child(label)
            .css_classes(["bar-button", class])
            .focusable(false)
            .tooltip_text(tooltip)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();
        let flyout = Rc::downgrade(ctx.flyout);
        let monitor = ctx.monitor.clone();
        let edge = ctx.bar.edge;
        let section = ctx.section;
        let id = format!("system-{class}");
        button.connect_clicked(move |btn| {
            let Some(flyout) = flyout.upgrade() else { return };
            flyout.toggle_anchored(&id, &monitor, edge, section, Some(btn.upcast_ref()), |host| {
                build_flyout(host, tab)
            });
        });
        button
    }

    fn label(class: &str, ctx: &BarContext) -> gtk::Label {
        let label = gtk::Label::builder().css_classes([class]).justify(gtk::Justification::Center).build();
        if ctx.vertical {
            label.set_width_chars(3);
        }
        label
    }

    /// Run `tick` now and then every `interval_secs`, until the label is destroyed.
    fn every(ctx: &BarContext, label: &gtk::Label, tick: impl Fn(&gtk::Label) + 'static) {
        let secs = ctx.config.widgets.system.interval_secs.max(1);
        tick(label);
        let weak = label.downgrade();
        glib::timeout_add_local(Duration::from_secs(secs as u64), move || match weak.upgrade() {
            Some(label) => {
                if !crate::modes::is_background_paused() {
                    tick(&label);
                }
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }
}

impl Widget for System {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}

pub fn open_flyout(flyout: &Rc<FlyoutHost>, monitor: &str, edge: cls_config::Edge, tab: SystemTab) {
    let id = match tab {
        SystemTab::Cpu => "system-cpu",
        SystemTab::Memory => "system-memory",
        SystemTab::Vram => "system-vram",
    };
    flyout.toggle(id, monitor, edge, crate::flyout::FlyoutAlign::End, |host| build_flyout(host, tab));
}

pub fn build_flyout(host: &Rc<FlyoutHost>, initial_tab: SystemTab) -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(356)
        .css_classes(["flyout-system"])
        .build();

    let tabs = gtk::Box::builder().spacing(4).valign(gtk::Align::Center).build();
    let cpu_tab = gtk::ToggleButton::builder()
        .label("CPU")
        .active(initial_tab == SystemTab::Cpu)
        .css_classes(["flyout-tab"])
        .build();
    let mem_tab = gtk::ToggleButton::builder()
        .label("RAM")
        .active(initial_tab == SystemTab::Memory)
        .css_classes(["flyout-tab"])
        .group(&cpu_tab)
        .build();
    let vram_tab = gtk::ToggleButton::builder()
        .label("VRAM")
        .active(initial_tab == SystemTab::Vram)
        .css_classes(["flyout-tab"])
        .group(&cpu_tab)
        .build();
    tabs.append(&cpu_tab);
    tabs.append(&mem_tab);
    tabs.append(&vram_tab);
    let (header, _, _, _) = crate::flyout::header(
        "utilities-system-monitor-symbolic",
        "System monitor",
        Some("CPU, RAM & GPU VRAM"),
        Some(&tabs.upcast()),
    );
    root.append(&header);

    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .hhomogeneous(true)
        .vhomogeneous(false)
        .build();

    // CPU page
    let cpu_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    let cpu_card = crate::flyout::card();
    let cpu_hdr = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
    let cpu_pct = gtk::Label::builder().css_classes(["flyout-big"]).xalign(0.0).hexpand(true).build();
    let cpu_uptime_pill = gtk::Label::builder().css_classes(["flyout-stat-pill"]).build();
    cpu_hdr.append(&cpu_pct);
    cpu_hdr.append(&cpu_uptime_pill);
    let cpu_meta = gtk::Label::builder()
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();

    let cpu_history: Rc<RefCell<VecDeque<f64>>> = Rc::new(RefCell::new(VecDeque::with_capacity(40)));
    let pulse_phase = Rc::new(Cell::new(0.0f64));
    let cpu_graph = gtk::DrawingArea::builder()
        .content_height(66)
        .hexpand(true)
        .build();
    {
        let hist = cpu_history.clone();
        let phase = pulse_phase.clone();
        cpu_graph.set_draw_func(move |area, cr, w, h| {
            let c = area.color();
            let pal = crate::style::active_palette();
            draw_sparkline(
                cr,
                f64::from(w),
                f64::from(h),
                &hist.borrow(),
                phase.get(),
                pal.primary,
                (c.red(), c.green(), c.blue()),
                pal.square_corners,
            );
        });
    }

    let cores_flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(4)
        .max_children_per_line(8)
        .column_spacing(6)
        .row_spacing(4)
        .homogeneous(true)
        .build();
    cpu_card.append(&cpu_hdr);
    cpu_card.append(&cpu_meta);
    cpu_card.append(&cpu_graph);
    cpu_card.append(&cores_flow);

    let cpu_procs_card = crate::flyout::card();
    let cpu_procs_title = gtk::Label::builder().label("Top apps (CPU)").css_classes(["flyout-section"]).xalign(0.0).build();
    let cpu_procs = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    cpu_procs_card.append(&cpu_procs_title);
    cpu_procs_card.append(&cpu_procs);
    cpu_box.append(&cpu_card);
    cpu_box.append(&cpu_procs_card);

    // Memory page
    let mem_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    let mem_card = crate::flyout::card();
    let mem_hdr = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
    let mem_pct = gtk::Label::builder().css_classes(["flyout-big"]).xalign(0.0).hexpand(true).build();
    let mem_cached_pill = gtk::Label::builder().css_classes(["flyout-stat-pill"]).build();
    mem_hdr.append(&mem_pct);
    mem_hdr.append(&mem_cached_pill);
    let mem_meta = gtk::Label::builder()
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();

    let mem_history: Rc<RefCell<VecDeque<f64>>> = Rc::new(RefCell::new(VecDeque::with_capacity(40)));
    let mem_graph = gtk::DrawingArea::builder()
        .content_height(66)
        .hexpand(true)
        .build();
    {
        let hist = mem_history.clone();
        let phase = pulse_phase.clone();
        mem_graph.set_draw_func(move |area, cr, w, h| {
            let c = area.color();
            let pal = crate::style::active_palette();
            draw_sparkline(
                cr,
                f64::from(w),
                f64::from(h),
                &hist.borrow(),
                phase.get(),
                pal.secondary,
                (c.red(), c.green(), c.blue()),
                pal.square_corners,
            );
        });
    }

    let swap_meta = gtk::Label::builder()
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let swap_bar = gtk::ProgressBar::builder().css_classes(["flyout-bar", "accent-secondary"]).build();
    mem_card.append(&mem_hdr);
    mem_card.append(&mem_meta);
    mem_card.append(&mem_graph);
    mem_card.append(&swap_meta);
    mem_card.append(&swap_bar);

    let mem_procs_card = crate::flyout::card();
    let mem_procs_title = gtk::Label::builder().label("Top apps (System RAM)").css_classes(["flyout-section"]).xalign(0.0).build();
    let mem_procs = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    mem_procs_card.append(&mem_procs_title);
    mem_procs_card.append(&mem_procs);
    mem_box.append(&mem_card);
    mem_box.append(&mem_procs_card);

    // VRAM page
    let vram_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    let vram_card = crate::flyout::card();
    let vram_hdr = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
    let vram_pct = gtk::Label::builder().css_classes(["flyout-big"]).xalign(0.0).hexpand(true).build();
    let vram_busy_pill = gtk::Label::builder().css_classes(["flyout-stat-pill"]).visible(false).build();
    vram_hdr.append(&vram_pct);
    vram_hdr.append(&vram_busy_pill);
    let vram_meta = gtk::Label::builder()
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();

    let vram_history: Rc<RefCell<VecDeque<f64>>> = Rc::new(RefCell::new(VecDeque::with_capacity(40)));
    let vram_graph = gtk::DrawingArea::builder()
        .content_height(66)
        .hexpand(true)
        .build();
    {
        let hist = vram_history.clone();
        let phase = pulse_phase.clone();
        vram_graph.set_draw_func(move |area, cr, w, h| {
            let c = area.color();
            let pal = crate::style::active_palette();
            draw_sparkline(
                cr,
                f64::from(w),
                f64::from(h),
                &hist.borrow(),
                phase.get(),
                pal.tertiary,
                (c.red(), c.green(), c.blue()),
                pal.square_corners,
            );
        });
    }

    let vram_ded_meta = gtk::Label::builder()
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .visible(false)
        .build();
    let vram_ded_bar = gtk::ProgressBar::builder().css_classes(["flyout-bar", "accent-tertiary"]).visible(false).build();
    let vram_gtt_meta = gtk::Label::builder()
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .visible(false)
        .build();
    let vram_gtt_bar = gtk::ProgressBar::builder().css_classes(["flyout-bar", "accent-tertiary"]).visible(false).build();
    vram_card.append(&vram_hdr);
    vram_card.append(&vram_meta);
    vram_card.append(&vram_graph);
    vram_card.append(&vram_ded_meta);
    vram_card.append(&vram_ded_bar);
    vram_card.append(&vram_gtt_meta);
    vram_card.append(&vram_gtt_bar);

    let vram_procs_card = crate::flyout::card();
    let vram_procs_title = gtk::Label::builder().label("Top apps (VRAM)").css_classes(["flyout-section"]).xalign(0.0).build();
    let vram_procs = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    vram_procs_card.append(&vram_procs_title);
    vram_procs_card.append(&vram_procs);
    vram_box.append(&vram_card);
    vram_box.append(&vram_procs_card);

    stack.add_named(&cpu_box, Some("cpu"));
    stack.add_named(&mem_box, Some("mem"));
    stack.add_named(&vram_box, Some("vram"));
    stack.set_visible_child_name(match initial_tab {
        SystemTab::Cpu => "cpu",
        SystemTab::Memory => "mem",
        SystemTab::Vram => "vram",
    });
    root.append(&stack);

    // Subtle live beacon pulse on the sparkline tip — stops automatically on unmap.
    let anim_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let phase = pulse_phase.clone();
        let cpu_g = cpu_graph.downgrade();
        let mem_g = mem_graph.downgrade();
        let vram_g = vram_graph.downgrade();
        let timer_slot = anim_timer.clone();
        root.connect_map(move |_| {
            if timer_slot.borrow().is_some() {
                return;
            }
            let phase = phase.clone();
            let cpu_g = cpu_g.clone();
            let mem_g = mem_g.clone();
            let vram_g = vram_g.clone();
            let id = glib::timeout_add_local(Duration::from_millis(50), move || {
                let (Some(cg), Some(mg), Some(vg)) = (cpu_g.upgrade(), mem_g.upgrade(), vram_g.upgrade()) else {
                    return glib::ControlFlow::Break;
                };
                phase.set(phase.get() + 0.14);
                if cg.is_mapped() {
                    cg.queue_draw();
                }
                if mg.is_mapped() {
                    mg.queue_draw();
                }
                if vg.is_mapped() {
                    vg.queue_draw();
                }
                glib::ControlFlow::Continue
            });
            *timer_slot.borrow_mut() = Some(id);
        });
    }
    {
        let timer_slot = anim_timer.clone();
        root.connect_unmap(move |_| {
            if let Some(id) = timer_slot.borrow_mut().take() {
                id.remove();
            }
        });
    }

    let host_weak = Rc::downgrade(host);
    root.append(&crate::flyout::footer_action("Open Process Monitor…", "view-list-symbolic", move || {
        if let Some(h) = host_weak.upgrade() {
            h.close();
        }
        if let Some(app) = gtk::gio::Application::default() {
            app.activate_action("processes", Some(&"open".to_variant()));
        }
    }));

    {
        let stack = stack.clone();
        cpu_tab.connect_toggled(move |b| {
            if b.is_active() {
                stack.set_visible_child_name("cpu");
            }
        });
    }
    {
        let stack = stack.clone();
        mem_tab.connect_toggled(move |b| {
            if b.is_active() {
                stack.set_visible_child_name("mem");
            }
        });
    }
    {
        let stack = stack.clone();
        vram_tab.connect_toggled(move |b| {
            if b.is_active() {
                stack.set_visible_child_name("vram");
            }
        });
    }

    let sampler = Rc::new(RefCell::new(ProcessSampler::new()));
    let core_bars: Rc<RefCell<Vec<(gtk::Label, gtk::ProgressBar)>>> = Rc::default();

    let update_ui = Rc::new({
        let sampler = sampler.clone();
        let core_bars = core_bars.clone();
        let cores_flow = cores_flow.clone();
        let cpu_pct = cpu_pct.clone();
        let cpu_uptime_pill = cpu_uptime_pill.clone();
        let cpu_meta = cpu_meta.clone();
        let cpu_history = cpu_history.clone();
        let cpu_graph = cpu_graph.clone();
        let cpu_procs = cpu_procs.clone();
        let mem_pct = mem_pct.clone();
        let mem_cached_pill = mem_cached_pill.clone();
        let mem_meta = mem_meta.clone();
        let mem_history = mem_history.clone();
        let mem_graph = mem_graph.clone();
        let swap_meta = swap_meta.clone();
        let swap_bar = swap_bar.clone();
        let mem_procs = mem_procs.clone();
        let vram_pct = vram_pct.clone();
        let vram_busy_pill = vram_busy_pill.clone();
        let vram_meta = vram_meta.clone();
        let vram_history = vram_history.clone();
        let vram_graph = vram_graph.clone();
        let vram_ded_meta = vram_ded_meta.clone();
        let vram_ded_bar = vram_ded_bar.clone();
        let vram_gtt_meta = vram_gtt_meta.clone();
        let vram_gtt_bar = vram_gtt_bar.clone();
        let vram_procs = vram_procs.clone();
        move || {
            let (cpu, mem, vram, top_cpu, top_mem, top_vram) = sampler.borrow_mut().sample();
            cpu_pct.set_text(&format!("CPU {:.0}%", cpu.overall_pct));
            cpu_uptime_pill.set_text(&format!("up {}", format_uptime(cpu.uptime_secs)));
            let model_part = if cpu.model.is_empty() { String::new() } else { format!("{} · ", cpu.model) };
            cpu_meta.set_text(&format!(
                "{model_part}load {:.2} {:.2}",
                cpu.load_avg.0,
                cpu.load_avg.1,
            ));

            push_sample(&mut cpu_history.borrow_mut(), (cpu.overall_pct / 100.0).clamp(0.0, 1.0));
            cpu_graph.queue_draw();

            if core_bars.borrow().len() != cpu.per_core_pct.len() {
                cores_flow.remove_all();
                core_bars.borrow_mut().clear();
                for idx in 0..cpu.per_core_pct.len().min(32) {
                    let cell = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
                    let lbl = gtk::Label::builder()
                        .label(format!("C{idx}"))
                        .css_classes(["flyout-core-label"])
                        .width_chars(4)
                        .max_width_chars(4)
                        .xalign(0.0)
                        .build();
                    let bar = gtk::ProgressBar::builder().css_classes(["flyout-core-bar"]).build();
                    cell.append(&lbl);
                    cell.append(&bar);
                    let child = gtk::FlowBoxChild::builder().focusable(false).child(&cell).build();
                    cores_flow.insert(&child, -1);
                    core_bars.borrow_mut().push((lbl, bar));
                }
            }
            for ((lbl, bar), pct) in core_bars.borrow().iter().zip(cpu.per_core_pct.iter()) {
                lbl.set_text(&format!("{pct:.0}%"));
                bar.set_fraction((pct / 100.0).clamp(0.0, 1.0));
            }

            fill_process_rows(&cpu_procs, &top_cpu, RowMode::Cpu);

            let used_g = mem.used_kb as f64 / 1024.0 / 1024.0;
            let total_g = mem.total_kb as f64 / 1024.0 / 1024.0;
            let cached_g = mem.cached_kb as f64 / 1024.0 / 1024.0;
            let mem_ratio = if mem.total_kb > 0 { mem.used_kb as f64 / mem.total_kb as f64 } else { 0.0 };
            mem_pct.set_text(&format!("RAM {:.0}%", mem_ratio * 100.0));
            mem_cached_pill.set_text(&format!("Cache {cached_g:.1}G"));
            if mem.apps_kb > 0 {
                mem_meta.set_text(&format!(
                    "{used_g:.1} / {total_g:.1} GiB · Apps {} · Kernel {}",
                    format_mib(mem.apps_kb as f64 / 1024.0),
                    format_mib(mem.kernel_kb as f64 / 1024.0),
                ));
            } else {
                mem_meta.set_text(&format!("{used_g:.1} / {total_g:.1} GiB used"));
            }
            if mem.gpu_gtt_kb > 0 || mem.gpu_reclaim_kb > 0 {
                mem_meta.set_tooltip_text(Some(&format!(
                    "Excludes {} active GPU GTT and {} reclaimable GPU pool",
                    format_mib(mem.gpu_gtt_kb as f64 / 1024.0),
                    format_mib(mem.gpu_reclaim_kb as f64 / 1024.0),
                )));
            } else {
                mem_meta.set_tooltip_text(None);
            }

            push_sample(&mut mem_history.borrow_mut(), mem_ratio.clamp(0.0, 1.0));
            mem_graph.queue_draw();

            if mem.swap_total_kb > 0 {
                let sw_used = mem.swap_used_kb as f64 / 1024.0 / 1024.0;
                let sw_tot = mem.swap_total_kb as f64 / 1024.0 / 1024.0;
                swap_meta.set_text(&format!("Swap {sw_used:.1} / {sw_tot:.1} GiB"));
                swap_bar.set_fraction((mem.swap_used_kb as f64 / mem.swap_total_kb as f64).clamp(0.0, 1.0));
                swap_meta.set_visible(true);
                swap_bar.set_visible(true);
            } else {
                swap_meta.set_visible(false);
                swap_bar.set_visible(false);
            }

            fill_process_rows(&mem_procs, &top_mem, RowMode::Ram);

            // VRAM tab
            if vram.available() {
                let ratio = vram.ratio();
                vram_pct.set_text(&format!("VRAM {:.0}%", ratio * 100.0));
                if let Some(busy) = vram.busy_pct {
                    vram_busy_pill.set_text(&format!("GPU {busy}%"));
                    vram_busy_pill.set_visible(true);
                } else {
                    vram_busy_pill.set_visible(false);
                }
                vram_meta.set_text(&format!(
                    "{} · {} / {} total",
                    vram.gpu_name,
                    format_mib(vram.used_kb as f64 / 1024.0),
                    format_mib(vram.total_kb as f64 / 1024.0),
                ));
                push_sample(&mut vram_history.borrow_mut(), ratio);
                vram_graph.queue_draw();

                if vram.is_apu() {
                    let ded_ratio = if vram.dedicated_total_kb > 0 {
                        (vram.dedicated_used_kb as f64 / vram.dedicated_total_kb as f64).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    vram_ded_meta.set_text(&format!(
                        "Dedicated VRAM {} / {}",
                        format_mib(vram.dedicated_used_kb as f64 / 1024.0),
                        format_mib(vram.dedicated_total_kb as f64 / 1024.0),
                    ));
                    vram_ded_bar.set_fraction(ded_ratio);
                    vram_ded_meta.set_visible(true);
                    vram_ded_bar.set_visible(true);

                    let gtt_ratio = if vram.gtt_total_kb > 0 {
                        (vram.gtt_used_kb as f64 / vram.gtt_total_kb as f64).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    vram_gtt_meta.set_text(&format!(
                        "Shared GTT {} / {}",
                        format_mib(vram.gtt_used_kb as f64 / 1024.0),
                        format_mib(vram.gtt_total_kb as f64 / 1024.0),
                    ));
                    vram_gtt_bar.set_fraction(gtt_ratio);
                    vram_gtt_meta.set_visible(true);
                    vram_gtt_bar.set_visible(true);
                } else {
                    vram_ded_meta.set_visible(false);
                    vram_ded_bar.set_visible(false);
                    vram_gtt_meta.set_visible(false);
                    vram_gtt_bar.set_visible(false);
                }
            } else {
                vram_pct.set_text("VRAM —");
                vram_busy_pill.set_visible(false);
                vram_meta.set_text("No active GPU VRAM counter exposed");
                vram_ded_meta.set_visible(false);
                vram_ded_bar.set_visible(false);
                vram_gtt_meta.set_visible(false);
                vram_gtt_bar.set_visible(false);
            }
            fill_process_rows(&vram_procs, &top_vram, RowMode::Vram);
        }
    });

    update_ui();
    let weak = root.downgrade();
    let u2 = update_ui.clone();
    glib::timeout_add_local_once(Duration::from_millis(250), move || {
        if weak.upgrade().is_some() {
            u2();
        }
    });

    let weak = root.downgrade();
    glib::timeout_add_local(Duration::from_millis(1500), move || match weak.upgrade() {
        Some(_) => {
            update_ui();
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });

    root.upcast()
}

fn push_sample(history: &mut VecDeque<f64>, val: f64) {
    const CAP: usize = 36;
    if history.is_empty() {
        // Seed initial baseline so the chart starts cleanly without a sharp vertical wall.
        for _ in 0..8 {
            history.push_back(val);
        }
    } else {
        if history.len() >= CAP {
            history.pop_front();
        }
        history.push_back(val);
    }
}

fn draw_sparkline(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    samples: &VecDeque<f64>,
    phase: f64,
    accent: (f64, f64, f64),
    fg: (f32, f32, f32),
    square_corners: bool,
) {
    let (fr, fg_c, fb) = (f64::from(fg.0), f64::from(fg.1), f64::from(fg.2));
    let (ar, ag, ab) = accent;
    let pad_x = 4.0;
    let pad_y = 6.0;
    let gw = (w - pad_x * 2.0).max(10.0);
    let gh = (h - pad_y * 2.0).max(10.0);

    // Subtle theme-tinted container backdrop + hairline frame
    if square_corners {
        cr.rectangle(pad_x, pad_y, gw, gh);
    } else {
        let r = 6.0_f64.min(gw * 0.5).min(gh * 0.5);
        cr.new_sub_path();
        cr.arc(pad_x + gw - r, pad_y + r, r, -PI * 0.5, 0.0);
        cr.arc(pad_x + gw - r, pad_y + gh - r, r, 0.0, PI * 0.5);
        cr.arc(pad_x + r, pad_y + gh - r, r, PI * 0.5, PI);
        cr.arc(pad_x + r, pad_y + r, r, PI, 1.5 * PI);
        cr.close_path();
    }
    cr.set_source_rgba(ar, ag, ab, 0.055);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(ar, ag, ab, 0.16);
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    cr.set_line_width(1.0);
    for frac in [0.25, 0.5, 0.75] {
        let y = pad_y + gh * (1.0 - frac);
        cr.move_to(pad_x, y);
        cr.line_to(pad_x + gw, y);
        cr.set_source_rgba(fr, fg_c, fb, 0.08);
        let _ = cr.stroke();
    }

    if samples.is_empty() {
        return;
    }

    let n = samples.len();
    let cap = 36usize;
    let step = gw / (cap - 1) as f64;
    let start_idx = cap.saturating_sub(n);

    let pts: Vec<(f64, f64)> = samples
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = pad_x + (start_idx + i) as f64 * step;
            let y = pad_y + gh * (1.0 - v.clamp(0.0, 1.0));
            (x, y)
        })
        .collect();

    // Filled translucent gradient area under the curve
    let grad = cairo::LinearGradient::new(0.0, pad_y, 0.0, pad_y + gh);
    grad.add_color_stop_rgba(0.0, ar, ag, ab, 0.36);
    grad.add_color_stop_rgba(1.0, ar, ag, ab, 0.03);
    cr.new_path();
    cr.move_to(pts[0].0, pad_y + gh);
    cr.line_to(pts[0].0, pts[0].1);
    for win in pts.windows(2) {
        let mid_x = (win[0].0 + win[1].0) * 0.5;
        cr.curve_to(mid_x, win[0].1, mid_x, win[1].1, win[1].0, win[1].1);
    }
    if let Some(&(lx, _)) = pts.last() {
        cr.line_to(lx, pad_y + gh);
    }
    cr.close_path();
    let _ = cr.set_source(&grad);
    let _ = cr.fill();

    // Smooth curve stroke
    cr.new_path();
    cr.move_to(pts[0].0, pts[0].1);
    for win in pts.windows(2) {
        let mid_x = (win[0].0 + win[1].0) * 0.5;
        cr.curve_to(mid_x, win[0].1, mid_x, win[1].1, win[1].0, win[1].1);
    }
    cr.set_source_rgba(ar, ag, ab, 0.95);
    cr.set_line_width(2.0);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    let _ = cr.stroke();

    // Glowing live dot at the newest sample
    if let Some(&(lx, ly)) = pts.last() {
        let halo = 4.5 + (phase.sin() * 0.5 + 0.5) * 3.5;
        cr.arc(lx, ly, halo, 0.0, 2.0 * PI);
        cr.set_source_rgba(ar, ag, ab, 0.25);
        let _ = cr.fill();
        cr.arc(lx, ly, 3.0, 0.0, 2.0 * PI);
        cr.set_source_rgba(ar, ag, ab, 1.0);
        let _ = cr.fill();
    }
}

#[derive(Clone, Copy)]
enum RowMode {
    Cpu,
    Ram,
    Vram,
}

fn fill_process_rows(container: &gtk::Box, entries: &[crate::proc_stats::ProcessEntry], mode: RowMode) {
    while let Some(c) = container.first_child() {
        container.remove(&c);
    }
    if entries.is_empty() {
        let empty = gtk::Label::builder()
            .label(match mode {
                RowMode::Vram => "No active GPU clients",
                _ => "No processes",
            })
            .css_classes(["flyout-muted"])
            .xalign(0.0)
            .build();
        container.append(&empty);
        return;
    }
    for e in entries {
        let row = gtk::Box::builder().spacing(8).css_classes(["flyout-proc-row"]).build();
        let name = gtk::Label::builder()
            .label(&e.name)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let val = match mode {
            RowMode::Cpu => format!("{:.1}%  ·  {}", e.cpu_pct, format_mib(e.mem_mib)),
            RowMode::Ram => format_mib(e.mem_mib),
            RowMode::Vram => format_mib(e.vram_mib),
        };
        let stat = gtk::Label::builder().label(&val).xalign(1.0).css_classes(["flyout-muted"]).build();
        row.append(&name);
        row.append(&stat);
        container.append(&row);
    }
}

fn set_text(label: &gtk::Label, text: &str) {
    if label.text() != text {
        label.set_text(text);
    }
}

/// (total jiffies, idle jiffies) from the first line of /proc/stat.
fn read_cpu() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    parse_cpu(stat.lines().next()?)
}

fn parse_cpu(line: &str) -> Option<(u64, u64)> {
    let mut fields = line.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let values: Vec<u64> = fields.filter_map(|f| f.parse().ok()).collect();
    if values.len() < 5 {
        return None;
    }
    let total: u64 = values.iter().take(8).sum();
    let idle = values[3] + values[4];
    Some((total, idle))
}

#[cfg(test)]
fn parse_memory(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        text.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
    };
    Some((field("MemTotal:")?, field("MemAvailable:")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_stat() {
        assert_eq!(parse_cpu("cpu  100 0 50 800 50 0 0 0 0 0"), Some((1000, 850)));
        assert_eq!(parse_cpu("cpu0 1 2 3 4 5"), None);
    }

    #[test]
    fn parses_meminfo() {
        let text = "MemTotal:       32000000 kB\nMemFree:  100 kB\nMemAvailable:   16000000 kB\n";
        assert_eq!(parse_memory(text), Some((32_000_000, 16_000_000)));
    }
}
