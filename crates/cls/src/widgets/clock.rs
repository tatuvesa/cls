use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use super::{BarContext, Widget};

pub struct Clock {
    button: gtk::Button,
}

impl Clock {
    pub fn new(ctx: &BarContext) -> Self {
        let opts = &ctx.config.widgets.clock;
        let format = if ctx.vertical { opts.vertical_format.clone() } else { opts.format.clone() };
        let tooltip = opts.tooltip_format.clone();
        let label = gtk::Label::builder().css_classes(["clock"]).justify(gtk::Justification::Center).build();

        let button = gtk::Button::builder()
            .child(&label)
            .css_classes(["bar-button", "clock-button"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();

        {
            let flyout = Rc::downgrade(ctx.flyout);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            button.connect_clicked(move |_| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle("clock", &monitor, edge, false, |_| build_flyout());
            });
        }

        // Wake up once a minute unless the format shows seconds.
        let seconds = ["%S", "%s", "%T", "%r", "%X", "%c"].iter().any(|f| format.contains(f));
        tick(label.downgrade(), button.downgrade(), format, tooltip, seconds);
        Self { button }
    }
}

impl Widget for Clock {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}

/// Update the label, then schedule the next update at the start of the next second or
/// minute. Stops by itself once the label is gone (bar destroyed).
fn tick(
    label: glib::WeakRef<gtk::Label>,
    button: glib::WeakRef<gtk::Button>,
    format: String,
    tooltip: String,
    seconds: bool,
) {
    let Some(strong) = label.upgrade() else { return };
    let Ok(now) = glib::DateTime::now_local() else { return };
    if let Ok(text) = now.format(&format)
        && strong.text() != text
    {
        strong.set_text(&text);
    }
    if let Some(btn) = button.upgrade()
        && let Ok(text) = now.format(&tooltip)
    {
        btn.set_tooltip_text(Some(&format!("{text}\nClick: calendar")));
    }
    let wait_ms = if seconds {
        1000 - (now.microsecond() / 1000) as u64
    } else {
        (60 - now.second() as u64) * 1000 - (now.microsecond() / 1000) as u64
    };
    glib::timeout_add_local_once(std::time::Duration::from_millis(wait_ms.max(1)), move || {
        tick(label, button, format, tooltip, seconds)
    });
}

fn build_flyout() -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .css_classes(["flyout-clock"])
        .build();

    let now = glib::DateTime::now_local().ok();
    let time_str = now.as_ref().and_then(|d| d.format("%H:%M").ok()).map(|s| s.to_string()).unwrap_or_default();
    let date_str = now.as_ref().and_then(|d| d.format("%A, %d %B %Y").ok()).map(|s| s.to_string()).unwrap_or_default();

    let header = gtk::Box::builder().spacing(8).build();
    let info = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).build();
    info.append(&gtk::Label::builder().label(&time_str).css_classes(["flyout-big"]).xalign(0.0).build());
    info.append(&gtk::Label::builder().label(&date_str).css_classes(["flyout-muted"]).xalign(0.0).build());

    let cal = gtk::Calendar::builder().css_classes(["flyout-calendar"]).build();
    let today = gtk::Button::builder().label("Today").css_classes(["flyout-tab"]).valign(gtk::Align::Center).build();
    {
        let cal = cal.clone();
        today.connect_clicked(move |_| {
            if let Ok(now) = glib::DateTime::now_local() {
                cal.select_day(&now);
            }
        });
    }
    header.append(&info);
    header.append(&today);

    root.append(&header);
    root.append(&cal);
    root.upcast()
}
