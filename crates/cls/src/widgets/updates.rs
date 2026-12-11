//! Waiting package updates (`updates`): how many, a list in the flyout, and "Update all",
//! which opens your terminal with the update command. Hidden while everything is current
//! (unless `updates.hide_when_current` is off).

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{cairo, glib};
use gtk4::prelude::*;

use crate::services::updates::{self, Source, State};

use super::{BarContext, Widget};

/// Rows the flyout lists; past this it says how many more.
const MAX_ROWS: usize = 150;

pub struct Updates {
    root: gtk::Button,
}

impl Widget for Updates {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }
}

fn checked_at(state: &State) -> Option<String> {
    let t = state.checked?;
    glib::DateTime::from_unix_local(t).ok()?.format("%H:%M").ok().map(|s| s.to_string())
}

fn summary(state: &State) -> String {
    let parts: Vec<String> = [Source::System, Source::Aur, Source::Flatpak]
        .into_iter()
        .filter_map(|s| match state.count(s) {
            0 => None,
            n => Some(format!("{} {n}", s.label())),
        })
        .collect();
    let mut text = parts.join(" · ");
    if let Some(at) = checked_at(state) {
        if !text.is_empty() {
            text.push_str(" · ");
        }
        text.push_str(&format!("checked {at}"));
    }
    text
}

impl Updates {
    pub fn new(ctx: &BarContext) -> Self {
        let service = updates::get();
        service.set_config(&ctx.config.updates);
        let icon = gtk::Image::from_icon_name("software-update-available-symbolic");
        icon.set_pixel_size(ctx.icon_size(16.0));
        let label = gtk::Label::builder().css_classes(["updates-count"]).visible(false).build();
        let content = gtk::Box::builder().orientation(ctx.orientation()).spacing(4).halign(gtk::Align::Center).build();
        content.append(&icon);
        content.append(&label);
        let root = gtk::Button::builder()
            .child(&content)
            .css_classes(["bar-button", "updates-button"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();
        {
            let flyout = Rc::downgrade(ctx.flyout);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            let section = ctx.section;
            let terminal = crate::launcher::terminal(&ctx.config.launcher.terminal);
            root.connect_clicked(move |btn| {
                let Some(flyout) = flyout.upgrade() else { return };
                let terminal = terminal.clone();
                flyout.toggle_anchored("updates", &monitor, edge, section, Some(btn.upcast_ref()), move |host| {
                    build_flyout(host, terminal)
                });
            });
        }
        let hide = ctx.config.updates.hide_when_current;
        let weak = root.downgrade();
        service.subscribe(move |state| {
            let Some(root) = weak.upgrade() else { return false };
            let n = state.updates.len();
            label.set_label(&n.to_string());
            label.set_visible(n > 0);
            root.set_visible(n > 0 || !hide);
            if n > 0 {
                root.add_css_class("has-updates");
            } else {
                root.remove_css_class("has-updates");
            }
            let head = match n {
                _ if state.checking && state.checked.is_none() => "Checking for updates…".to_owned(),
                0 => "Up to date".to_owned(),
                1 => "1 update".to_owned(),
                n => format!("{n} updates"),
            };
            let detail = summary(state);
            root.set_tooltip_text(Some(&if detail.is_empty() { head } else { format!("{head}\n{detail}") }));
            true
        });
        Self { root }
    }
}

fn build_flyout(host: &Rc<crate::flyout::FlyoutHost>, terminal: String) -> gtk::Widget {
    let service = updates::get();
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(360)
        .css_classes(["flyout-updates"])
        .build();

    let refresh = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Check now")
        .css_classes(["flyout-icon-btn"])
        .build();
    let (header, _, title, subtitle) =
        crate::flyout::header("software-update-available-symbolic", "Updates", Some(" "), Some(&refresh.clone().upcast()));
    root.append(&header);

    // ---- Animated status + source breakdown hero card ----
    let status_card = crate::flyout::card();
    let status_row = gtk::Box::builder().spacing(12).valign(gtk::Align::Center).build();
    let checking_flag = Rc::new(Cell::new(false));
    let count_flag = Rc::new(Cell::new(0usize));
    let anim_phase = Rc::new(Cell::new(0.0f64));
    let ring = gtk::DrawingArea::builder()
        .content_width(48)
        .content_height(48)
        .valign(gtk::Align::Center)
        .build();
    {
        let checking = checking_flag.clone();
        let count = count_flag.clone();
        let phase = anim_phase.clone();
        ring.set_draw_func(move |area, cr, w, h| {
            let c = area.color();
            draw_updates_badge(
                cr,
                f64::from(w),
                f64::from(h),
                checking.get(),
                count.get(),
                phase.get(),
                (c.red(), c.green(), c.blue()),
            );
        });
    }
    let pills_col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).hexpand(true).valign(gtk::Align::Center).build();
    let status_headline = gtk::Label::builder()
        .css_classes(["flyout-title"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let pills_row = gtk::Box::builder().spacing(6).build();
    pills_col.append(&status_headline);
    pills_col.append(&pills_row);
    status_row.append(&ring);
    status_row.append(&pills_col);
    status_card.append(&status_row);
    root.append(&status_card);

    let anim_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let phase = anim_phase.clone();
        let ring_w = ring.downgrade();
        let timer_slot = anim_timer.clone();
        ring.connect_map(move |_| {
            if timer_slot.borrow().is_some() {
                return;
            }
            let phase = phase.clone();
            let ring_w = ring_w.clone();
            let id = glib::timeout_add_local(Duration::from_millis(33), move || {
                let Some(area) = ring_w.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if !area.is_mapped() {
                    return glib::ControlFlow::Continue;
                }
                phase.set(phase.get() + 0.10);
                area.queue_draw();
                glib::ControlFlow::Continue
            });
            *timer_slot.borrow_mut() = Some(id);
        });
    }
    {
        let timer_slot = anim_timer.clone();
        ring.connect_unmap(move |_| {
            if let Some(id) = timer_slot.borrow_mut().take() {
                id.remove();
            }
        });
    }

    let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(340)
        .build();
    let card = crate::flyout::card();
    card.append(&scrolled);
    root.append(&card);

    let errors = gtk::Label::builder().css_classes(["flyout-error"]).xalign(0.0).wrap(true).visible(false).build();
    root.append(&errors);

    let update_all = {
        let host = Rc::downgrade(host);
        crate::flyout::footer_action("Update all in a terminal", "utilities-terminal-symbolic", move || {
            updates::get().update_all(&terminal);
            if let Some(host) = host.upgrade() {
                host.close();
            }
        })
    };
    root.append(&update_all);

    refresh.connect_clicked(|_| updates::get().check_now());

    let weak = root.downgrade();
    let ring_sub = ring.downgrade();
    service.subscribe(move |state| {
        if weak.upgrade().is_none() {
            return false;
        }
        let n = state.updates.len();
        checking_flag.set(state.checking);
        count_flag.set(n);
        if let Some(area) = ring_sub.upgrade() {
            area.queue_draw();
        }
        let heading = match n {
            _ if state.checking => "Checking…".to_owned(),
            0 => "Up to date".to_owned(),
            1 => "1 update ready".to_owned(),
            n => format!("{n} updates ready"),
        };
        title.set_label(&heading);
        status_headline.set_label(&heading);
        let detail = summary(state);
        subtitle.set_label(if detail.is_empty() { "Not checked yet" } else { &detail });
        subtitle.set_visible(true);
        refresh.set_sensitive(!state.checking);
        update_all.set_sensitive(n > 0 && !state.checking);

        while let Some(c) = pills_row.first_child() {
            pills_row.remove(&c);
        }
        for src in [Source::System, Source::Aur, Source::Flatpak] {
            let cnt = state.count(src);
            if cnt > 0 {
                pills_row.append(
                    &gtk::Label::builder()
                        .label(format!("{} {cnt}", src.label()))
                        .css_classes(["flyout-stat-pill"])
                        .build(),
                );
            }
        }
        if pills_row.first_child().is_none() {
            let lbl = if state.checking { "Refreshing repos…" } else { "All packages current" };
            pills_row.append(&gtk::Label::builder().label(lbl).css_classes(["flyout-stat-pill"]).build());
        }

        while let Some(child) = list.first_child() {
            list.remove(&child);
        }
        card.set_visible(n > 0);
        for update in state.updates.iter().take(MAX_ROWS) {
            let row = gtk::Box::builder().spacing(8).css_classes(["updates-row"]).build();
            let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
            text.append(&gtk::Label::builder().label(&update.name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["updates-name"]).build());
            let versions = if update.from.is_empty() { update.to.clone() } else { format!("{} → {}", update.from, update.to) };
            if !versions.is_empty() {
                text.append(&gtk::Label::builder().label(&versions).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["flyout-muted"]).build());
            }
            row.append(&text);
            if update.source != Source::System {
                row.append(&gtk::Label::builder().label(update.source.label()).valign(gtk::Align::Center).css_classes(["updates-source"]).build());
            }
            list.append(&row);
        }
        if n > MAX_ROWS {
            list.append(&gtk::Label::builder().label(format!("and {} more", n - MAX_ROWS)).css_classes(["flyout-muted"]).build());
        }
        errors.set_label(&state.errors.join("\n"));
        errors.set_visible(!state.errors.is_empty());
        true
    });
    root.upcast()
}

fn draw_updates_badge(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    checking: bool,
    count: usize,
    phase: f64,
    fg: (f32, f32, f32),
) {
    let (fr, fg_c, fb) = (f64::from(fg.0), f64::from(fg.1), f64::from(fg.2));
    let pal = crate::style::active_palette();
    let (pr, pg, pb) = pal.primary;
    let (sr, sg, sb) = pal.secondary;
    let cx = w * 0.5;
    let cy = h * 0.5;
    let r = (w.min(h) * 0.5) - 4.0;
    cr.set_line_cap(cairo::LineCap::Round);

    // Base ring
    cr.arc(cx, cy, r, 0.0, 2.0 * PI);
    cr.set_source_rgba(fr, fg_c, fb, 0.14);
    cr.set_line_width(3.0);
    let _ = cr.stroke();

    if checking {
        // Smooth spinning arc while checking
        let start = phase * 1.4;
        cr.arc(cx, cy, r, start, start + PI * 0.9);
        cr.set_source_rgba(pr, pg, pb, 0.95);
        cr.set_line_width(3.2);
        let _ = cr.stroke();
    } else if count == 0 {
        // Up-to-date ring + crisp checkmark
        let pulse = 0.82 + 0.18 * (phase * 0.6).sin();
        cr.arc(cx, cy, r, 0.0, 2.0 * PI);
        cr.set_source_rgba(sr, sg, sb, pulse);
        cr.set_line_width(2.6);
        let _ = cr.stroke();

        cr.move_to(cx - 7.0, cy + 0.5);
        cr.line_to(cx - 2.0, cy + 5.5);
        cr.line_to(cx + 7.5, cy - 5.0);
        cr.set_source_rgba(sr, sg, sb, 0.95);
        cr.set_line_width(2.6);
        let _ = cr.stroke();
    } else {
        // Updates available: glowing accent ring + gentle down-arrow pulse
        let pulse = 0.75 + 0.25 * (phase * 0.8).sin();
        cr.arc(cx, cy, r, 0.0, 2.0 * PI);
        cr.set_source_rgba(pr, pg, pb, pulse);
        cr.set_line_width(2.6);
        let _ = cr.stroke();

        let bob = (phase * 0.9).sin() * 2.0;
        cr.move_to(cx, cy - 7.0 + bob);
        cr.line_to(cx, cy + 5.5 + bob);
        cr.move_to(cx - 5.5, cy + 0.5 + bob);
        cr.line_to(cx, cy + 6.0 + bob);
        cr.line_to(cx + 5.5, cy + 0.5 + bob);
        cr.set_source_rgba(pr, pg, pb, 0.96);
        cr.set_line_width(2.4);
        let _ = cr.stroke();
    }
}
