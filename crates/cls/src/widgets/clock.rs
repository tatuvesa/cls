use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use super::{BarContext, Widget};

pub struct Clock {
    label: gtk::Label,
}

impl Clock {
    pub fn new(ctx: &BarContext) -> Self {
        let opts = &ctx.config.widgets.clock;
        let format = if ctx.vertical { opts.vertical_format.clone() } else { opts.format.clone() };
        let tooltip = opts.tooltip_format.clone();
        let label = gtk::Label::builder().css_classes(["clock"]).justify(gtk::Justification::Center).build();

        // Wake up once a minute unless the format shows seconds. This is the only timer
        // in the bar; everything else is event driven.
        let seconds = ["%S", "%s", "%T", "%r", "%X", "%c"].iter().any(|f| format.contains(f));
        tick(label.downgrade(), format, tooltip, seconds);
        Self { label }
    }
}

impl Widget for Clock {
    fn root(&self) -> gtk::Widget {
        self.label.clone().upcast()
    }
}

/// Update the label, then schedule the next update at the start of the next second or
/// minute. Stops by itself once the label is gone (bar destroyed).
fn tick(label: glib::WeakRef<gtk::Label>, format: String, tooltip: String, seconds: bool) {
    let Some(strong) = label.upgrade() else { return };
    let Ok(now) = glib::DateTime::now_local() else { return };
    if let Ok(text) = now.format(&format) {
        if strong.text() != text {
            strong.set_text(&text);
        }
    }
    if let Ok(text) = now.format(&tooltip) {
        strong.set_tooltip_text(Some(&text));
    }
    let wait_ms = if seconds {
        1000 - (now.microsecond() / 1000) as u64
    } else {
        (60 - now.second() as u64) * 1000 - (now.microsecond() / 1000) as u64
    };
    glib::timeout_add_local_once(std::time::Duration::from_millis(wait_ms.max(1)), move || {
        tick(label, format, tooltip, seconds)
    });
}
