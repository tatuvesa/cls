use gtk4 as gtk;
use gtk4::prelude::*;

use super::marquee::Marquee;
use super::{BarContext, Widget};
use crate::state::HyprState;

/// Title of the last focused window on this monitor's active workspace. Every monitor
/// shows its own window, not just the globally focused one. Long titles smoothly rotate
/// within `widgets.window_title.max_chars`.
pub struct WindowTitle {
    marquee: Marquee,
    monitor: String,
}

impl WindowTitle {
    pub fn new(ctx: &BarContext) -> Self {
        let max = ctx.config.widgets.window_title.max_chars.max(4);
        let reduce_motion = ctx.config.theme.effective_animation_ms() == 0;
        let marquee = Marquee::new("window-title", max, reduce_motion);
        marquee.set_visible(false);
        Self { marquee, monitor: ctx.monitor.clone() }
    }
}

impl Widget for WindowTitle {
    fn root(&self) -> gtk::Widget {
        self.marquee.widget().clone().upcast()
    }

    fn update(&self, state: &HyprState) {
        let title = state
            .monitor(&self.monitor)
            .and_then(|m| state.workspace(m.active_workspace.id))
            .filter(|w| w.windows > 0)
            .map(|w| w.last_window_title.as_str())
            .unwrap_or("");
        self.marquee.set_text(title);
        self.marquee.set_tooltip_text((!title.is_empty()).then_some(title));
        // Hidden when empty, so the pills style does not draw an empty pill.
        self.marquee.set_visible(!title.is_empty());
    }
}
