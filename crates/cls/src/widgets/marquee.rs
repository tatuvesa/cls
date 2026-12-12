//! Smooth horizontal marquee ticker for width-constrained bar labels (Media title, focused
//! Window title). When text fits inside `max_chars`, it sizes snugly to the text with zero
//! timer overhead; when it overflows, it smoothly rotates so the entire label remains readable.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

const GAP_TEXT: &str = "   ·   ";
const TICK_MS: u64 = 33;
/// Pause at the start before scrolling (~1.3 s at 30 fps).
const PAUSE_TICKS: u32 = 40;
/// Pixels advanced per tick (~29 px/s).
const STEP_PX: f64 = 0.95;

struct State {
    text: String,
    max_chars: usize,
    reduce_motion: bool,
    overflows: bool,
    period: f64,
    offset: f64,
    pause_ticks: u32,
    timer: Option<glib::SourceId>,
}

pub struct Marquee {
    /// Outer wrapper that receives bar section styling (`widget_padding`, pill background)
    /// so `scrolled`'s content width is never eaten by CSS padding.
    container: gtk::Box,
    scrolled: gtk::ScrolledWindow,
    primary: gtk::Label,
    gap: gtk::Label,
    clone_lbl: gtk::Label,
    state: Rc<RefCell<State>>,
}

impl Marquee {
    pub fn new(css_class: &str, max_chars: u32, reduce_motion: bool) -> Self {
        let primary = gtk::Label::builder()
            .css_classes([css_class, "marquee-label"])
            .single_line_mode(true)
            .xalign(0.0)
            .build();
        let gap = gtk::Label::builder()
            .label(GAP_TEXT)
            .css_classes([css_class, "marquee-label", "marquee-gap"])
            .single_line_mode(true)
            .visible(false)
            .build();
        let clone_lbl = gtk::Label::builder()
            .css_classes([css_class, "marquee-label"])
            .single_line_mode(true)
            .xalign(0.0)
            .visible(false)
            .build();

        let track = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(0)
            .valign(gtk::Align::Center)
            .build();
        track.append(&primary);
        track.append(&gap);
        track.append(&clone_lbl);

        let scrolled = gtk::ScrolledWindow::builder()
            .child(&track)
            .css_classes(["marquee-viewport"])
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(false)
            .propagate_natural_height(true)
            .kinetic_scrolling(false)
            .overlay_scrolling(false)
            .can_target(false)
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Start)
            .build();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .css_classes([css_class, "marquee-box"])
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Start)
            .build();
        container.append(&scrolled);

        let state = Rc::new(RefCell::new(State {
            text: String::new(),
            max_chars: max_chars.clamp(4, 200) as usize,
            reduce_motion,
            overflows: false,
            period: 1.0,
            offset: 0.0,
            pause_ticks: PAUSE_TICKS,
            timer: None,
        }));

        // Re-measure with the realized CSS font when mapped and start/resume ticking if needed.
        {
            let st = state.clone();
            let sc = scrolled.downgrade();
            let pr = primary.downgrade();
            let gp = gap.downgrade();
            let cl = clone_lbl.downgrade();
            container.connect_map(move |_| {
                let st2 = st.clone();
                let sc2 = sc.clone();
                let pr2 = pr.clone();
                let gp2 = gp.clone();
                let cl2 = cl.clone();
                // Run on idle so GTK has applied the window's final CSS font cascade first.
                glib::idle_add_local_once(move || {
                    if let (Some(sc), Some(pr), Some(gp), Some(cl)) =
                        (sc2.upgrade(), pr2.upgrade(), gp2.upgrade(), cl2.upgrade())
                    {
                        sync_layout(&sc, &pr, &gp, &cl, &st2);
                    }
                });
            });
        }
        // Stop ticking immediately when unmapped so hidden/destroyed bars use 0% CPU.
        {
            let st = state.clone();
            container.connect_unmap(move |_| {
                if let Some(id) = st.borrow_mut().timer.take() {
                    id.remove();
                }
            });
        }

        Self { container, scrolled, primary, gap, clone_lbl, state }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.container
    }

    pub fn set_text(&self, text: &str) {
        {
            let mut st = self.state.borrow_mut();
            if st.text == text {
                return;
            }
            st.text.clear();
            st.text.push_str(text);
            st.offset = 0.0;
            st.pause_ticks = PAUSE_TICKS;
        }
        self.primary.set_text(text);
        self.clone_lbl.set_text(text);
        self.scrolled.hadjustment().set_value(0.0);
        sync_layout(&self.scrolled, &self.primary, &self.gap, &self.clone_lbl, &self.state);
    }

    pub fn set_visible(&self, visible: bool) {
        self.container.set_visible(visible);
        if !visible {
            if let Some(id) = self.state.borrow_mut().timer.take() {
                id.remove();
            }
        } else {
            sync_layout(&self.scrolled, &self.primary, &self.gap, &self.clone_lbl, &self.state);
        }
    }

    pub fn set_tooltip_text(&self, tip: Option<&str>) {
        self.container.set_tooltip_text(tip);
    }
}

fn measure_label_natural(label: &gtk::Label) -> i32 {
    let (_, nat, _, _) = label.measure(gtk::Orientation::Horizontal, -1);
    nat
}

fn measure_chars_px(label: &gtk::Label, chars: usize) -> i32 {
    let sample = "n".repeat(chars);
    let px = label.create_pango_layout(Some(&sample)).pixel_size().0;
    if px > 0 { px } else { (chars as f64 * 8.0).round() as i32 }
}

fn sync_layout(
    scrolled: &gtk::ScrolledWindow,
    primary: &gtk::Label,
    gap: &gtk::Label,
    clone_lbl: &gtk::Label,
    state: &Rc<RefCell<State>>,
) {
    let (text, max_chars, reduce_motion) = {
        let st = state.borrow();
        (st.text.clone(), st.max_chars, st.reduce_motion)
    };

    if text.is_empty() {
        if let Some(id) = state.borrow_mut().timer.take() {
            id.remove();
        }
        gap.set_visible(false);
        clone_lbl.set_visible(false);
        scrolled.set_size_request(0, -1);
        scrolled.hadjustment().set_value(0.0);
        return;
    }

    // Temporarily clear ellipsize so natural measurement sees the full untruncated string.
    primary.set_ellipsize(gtk::pango::EllipsizeMode::None);
    primary.set_max_width_chars(-1);

    let max_px = measure_chars_px(primary, max_chars).max(40);
    let text_w = measure_label_natural(primary).max(primary.create_pango_layout(Some(&text)).pixel_size().0);
    let gap_w = gap.create_pango_layout(Some(GAP_TEXT)).pixel_size().0.max(20);
    let overflows = text_w > max_px;

    if !overflows || reduce_motion {
        if let Some(id) = state.borrow_mut().timer.take() {
            id.remove();
        }
        gap.set_visible(false);
        clone_lbl.set_visible(false);
        if overflows && reduce_motion {
            primary.set_ellipsize(gtk::pango::EllipsizeMode::End);
            primary.set_max_width_chars(max_chars as i32);
            scrolled.set_size_request(max_px, -1);
        } else {
            scrolled.set_size_request((text_w + 2).min(max_px), -1);
        }
        scrolled.hadjustment().set_value(0.0);
        state.borrow_mut().overflows = false;
        return;
    }

    gap.set_visible(true);
    clone_lbl.set_visible(true);
    scrolled.set_size_request(max_px, -1);

    let need_timer = {
        let mut st = state.borrow_mut();
        st.overflows = true;
        st.period = f64::from(text_w + gap_w).max(1.0);
        st.timer.is_none() && scrolled.is_mapped() && scrolled.is_visible()
    };

    if need_timer {
        let sc_w = scrolled.downgrade();
        let st_rc = state.clone();
        let id = glib::timeout_add_local(Duration::from_millis(TICK_MS), move || {
            let Some(sc) = sc_w.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if !sc.is_mapped() || !sc.is_visible() {
                st_rc.borrow_mut().timer = None;
                return glib::ControlFlow::Break;
            }
            if crate::modes::animations_paused() {
                return glib::ControlFlow::Continue;
            }
            let next_offset = {
                let mut st = st_rc.borrow_mut();
                if !st.overflows {
                    st.timer = None;
                    return glib::ControlFlow::Break;
                }
                if st.pause_ticks > 0 {
                    st.pause_ticks -= 1;
                    return glib::ControlFlow::Continue;
                }
                st.offset += STEP_PX;
                if st.offset >= st.period {
                    st.offset = 0.0;
                    st.pause_ticks = PAUSE_TICKS;
                }
                st.offset
            };
            sc.hadjustment().set_value(next_offset);
            glib::ControlFlow::Continue
        });
        state.borrow_mut().timer = Some(id);
    }
}
