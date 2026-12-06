use gtk4 as gtk;
use gtk4::prelude::*;

use super::{BarContext, Widget};
use crate::state::HyprState;

/// Title of the last focused window on this monitor's active workspace. Every monitor
/// shows its own window, not just the globally focused one.
pub struct WindowTitle {
    label: gtk::Label,
    monitor: String,
}

impl WindowTitle {
    pub fn new(ctx: &BarContext) -> Self {
        let max = ctx.config.widgets.window_title.max_chars.max(4) as i32;
        let label = gtk::Label::builder()
            .css_classes(["window-title"])
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(max)
            .single_line_mode(true)
            .visible(false)
            .build();
        Self { label, monitor: ctx.monitor.clone() }
    }
}

impl Widget for WindowTitle {
    fn root(&self) -> gtk::Widget {
        self.label.clone().upcast()
    }

    fn update(&self, state: &HyprState) {
        let title = state
            .monitor(&self.monitor)
            .and_then(|m| state.workspace(m.active_workspace.id))
            .filter(|w| w.windows > 0)
            .map(|w| w.last_window_title.as_str())
            .unwrap_or("");
        if self.label.text() != title {
            self.label.set_text(title);
            self.label.set_tooltip_text((!title.is_empty()).then_some(title));
        }
        // Hidden when empty, so the pills style does not draw an empty pill.
        self.label.set_visible(!title.is_empty());
    }
}
