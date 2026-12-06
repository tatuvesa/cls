//! CPU and memory usage from /proc. These are the only widgets that poll, because Linux
//! has no event for "CPU usage changed"; the interval is configurable and a timer only
//! exists while such a widget is on a bar.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use cls_config::MemoryFormat;

use super::{BarContext, Widget};

thread_local! {
    /// Most recent CPU usage, shared by every CPU widget.
    static LAST_CPU: Cell<Option<f64>> = const { Cell::new(None) };
}

/// Percentage busy from total and idle jiffies.
fn usage(total: u64, idle: u64) -> Option<f64> {
    (total > 0).then(|| 100.0 * (1.0 - idle as f64 / total as f64))
}

pub struct System {
    label: gtk::Label,
}

impl System {
    pub fn cpu(ctx: &BarContext) -> Self {
        let label = Self::label("cpu", ctx);
        let prefix = if ctx.vertical { "" } else { "CPU " };
        // Usage needs two samples. Until this widget has them, show the last value any CPU
        // widget measured (bars are rebuilt on config changes), or the average since boot.
        let first = read_cpu();
        let initial = LAST_CPU.get().or_else(|| first.map(|(total, idle)| usage(total, idle)).flatten());
        if let Some(pct) = initial {
            set_text(&label, &format!("{prefix}{pct:.0}%"));
        }
        let last = Rc::new(Cell::new(first));
        Self::every(ctx, &label, move |label| {
            let now = read_cpu();
            let (Some(prev), Some(cur)) = (last.get(), now) else { return };
            let total = cur.0.saturating_sub(prev.0);
            // Too few jiffies since the previous sample (e.g. the immediate first tick):
            // keep the old sample instead of showing noise.
            if total < 10 {
                return;
            }
            if let Some(pct) = usage(total, cur.1.saturating_sub(prev.1)) {
                LAST_CPU.set(Some(pct));
                set_text(label, &format!("{prefix}{pct:.0}%"));
            }
            last.set(now);
        });
        Self { label }
    }

    pub fn memory(ctx: &BarContext) -> Self {
        let label = Self::label("memory", ctx);
        let format = ctx.config.widgets.system.memory_format;
        let prefix = if ctx.vertical { "" } else { "RAM " };
        Self::every(ctx, &label, move |label| {
            if let Some((total, available)) = read_memory() {
                let used = total.saturating_sub(available);
                let text = match format {
                    MemoryFormat::Percent => format!("{prefix}{:.0}%", 100.0 * used as f64 / total.max(1) as f64),
                    MemoryFormat::Used => format!("{prefix}{:.1}G", used as f64 / 1024.0 / 1024.0),
                };
                set_text(label, &text);
            }
        });
        Self { label }
    }

    fn label(class: &str, ctx: &BarContext) -> gtk::Label {
        let label = gtk::Label::builder().css_classes([class]).justify(gtk::Justification::Center).build();
        label.set_tooltip_text(Some(if class == "cpu" { "CPU usage" } else { "Memory usage" }));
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
                tick(&label);
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }
}

impl Widget for System {
    fn root(&self) -> gtk::Widget {
        self.label.clone().upcast()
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
    // user nice system idle iowait irq softirq steal (guest time is already in user).
    let total: u64 = values.iter().take(8).sum();
    let idle = values[3] + values[4];
    Some((total, idle))
}

/// (MemTotal, MemAvailable) in kB.
fn read_memory() -> Option<(u64, u64)> {
    parse_memory(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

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
