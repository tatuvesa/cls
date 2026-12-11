//! Shared single-instance flyout popover host for clickable bar widgets, plus uniform
//! header/card/footer builders so every bar flyout shares the same visual structure.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use cls_config::{Edge as BarEdge, NAMESPACE_PREFIX};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::backdrop::Backdrop;

// ---------------------------------------------------------------------------------------
// Fixed-width container so dynamic label updates inside flyouts never cause horizontal
// popup width jitter while still letting vertical height grow/shrink naturally.
// ---------------------------------------------------------------------------------------

mod fixed_imp {
    use super::*;

    #[derive(Default)]
    pub struct FixedWidthBin {
        pub(super) width: Cell<i32>,
        pub(super) child: RefCell<Option<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FixedWidthBin {
        const NAME: &'static str = "ClsFixedWidthBin";
        type Type = super::FixedWidthBin;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for FixedWidthBin {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for FixedWidthBin {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let target_w = self.width.get().max(1);
            let child = self.child.borrow();
            match orientation {
                gtk::Orientation::Horizontal => {
                    let min_c = child.as_ref().map_or(0, |c| c.measure(gtk::Orientation::Horizontal, -1).0);
                    let w = target_w.max(min_c);
                    (w, w, -1, -1)
                }
                gtk::Orientation::Vertical => {
                    let w = if for_size > 0 { for_size } else { target_w };
                    child.as_ref().map_or((0, 0, -1, -1), |c| c.measure(gtk::Orientation::Vertical, w))
                }
                _ => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.allocate(width, height, baseline, None);
            }
        }
    }
}

glib::wrapper! {
    pub struct FixedWidthBin(ObjectSubclass<fixed_imp::FixedWidthBin>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FixedWidthBin {
    fn new(width: i32, child: &impl IsA<gtk::Widget>) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().width.set(width.max(1));
        let child = child.as_ref().clone();
        child.set_parent(&obj);
        *obj.imp().child.borrow_mut() = Some(child);
        obj
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlyoutAlign {
    Start,
    Center,
    End,
}

pub struct FlyoutHost {
    app: gtk::Application,
    backdrop: Backdrop,
    current: RefCell<Option<(String, gtk::Window)>>,
}

impl FlyoutHost {
    pub fn new(app: &gtk::Application) -> Rc<Self> {
        Rc::new(Self {
            app: app.clone(),
            backdrop: Backdrop::default(),
            current: RefCell::new(None),
        })
    }

    pub fn close(&self) {
        self.backdrop.hide();
        // Take out before animating/destroying so any synchronous signal never hits a borrowed RefCell.
        if let Some((_, window)) = self.current.borrow_mut().take() {
            window.set_keyboard_mode(KeyboardMode::None);
            window.remove_css_class("entering");
            window.add_css_class("leaving");
            window.queue_draw();
            let weak = window.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(185), move || {
                if let Some(w) = weak.upgrade() {
                    w.destroy();
                    crate::memory::trim_later();
                }
            });
        }
    }

    pub fn toggle(
        self: &Rc<Self>,
        id: &str,
        monitor: &str,
        bar_edge: BarEdge,
        align: FlyoutAlign,
        build: impl FnOnce(&Rc<Self>) -> gtk::Widget,
    ) {
        self.toggle_anchored(id, monitor, bar_edge, align, None, build);
    }

    pub fn toggle_anchored(
        self: &Rc<Self>,
        id: &str,
        monitor: &str,
        bar_edge: BarEdge,
        align: FlyoutAlign,
        anchor: Option<&gtk::Widget>,
        build: impl FnOnce(&Rc<Self>) -> gtk::Widget,
    ) {
        let same = self.current.borrow().as_ref().is_some_and(|(cur_id, _)| cur_id == id);
        self.close();
        if same {
            return;
        }

        let weak = Rc::downgrade(self);
        self.backdrop.show(&self.app, move || {
            if let Some(host) = weak.upgrade() {
                host.close();
            }
        });

        let window = gtk::Window::builder()
            .application(&self.app)
            .decorated(false)
            .resizable(false)
            .build();
        let edge_class = match bar_edge {
            BarEdge::Top => "from-top",
            BarEdge::Bottom => "from-bottom",
            BarEdge::Left => "from-left",
            BarEdge::Right => "from-right",
        };
        window.add_css_class("cls-flyout");
        window.add_css_class(edge_class);
        window.add_css_class("entering");
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some(&format!("{NAMESPACE_PREFIX}-popup-flyout")));
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(0);

        let gdk_monitor = crate::switcher::gdk_monitor(monitor).or_else(|| {
            anchor
                .and_then(|a| a.root())
                .and_then(|r| r.downcast::<gtk::Window>().ok())
                .and_then(|w| w.monitor())
        });
        if let Some(ref m) = gdk_monitor {
            window.set_monitor(Some(m));
        }

        let content = build(self);
        let locked_w = content.width_request().max(320);
        content.set_width_request(-1);
        content.set_hexpand(true);
        let locked = FixedWidthBin::new(locked_w, &content);
        let box_wrap = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["flyout"])
            .build();
        box_wrap.append(&locked);
        // Transparent stage gives CSS slide-in and slide-out transforms room without clipping.
        let stage = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["flyout-stage"])
            .margin_top(2)
            .margin_bottom(6)
            .margin_start(4)
            .margin_end(4)
            .build();
        stage.append(&box_wrap);
        window.set_child(Some(&stage));

        // Measure the full flyout surface (including card padding + stage inset) so anchored
        // positioning centers the visible card directly under/beside the clicked bar widget.
        let (_, nat_w, _, _) = stage.measure(gtk::Orientation::Horizontal, -1);
        let floor_w = locked_w + 36;
        let win_w = nat_w.max(floor_w);
        let (_, nat_h, _, _) = stage.measure(gtk::Orientation::Vertical, win_w);
        let win_h = nat_h.max(200);

        let anchor_center = anchor.and_then(|widget| {
            let bar_win = widget.root()?.downcast::<gtk::Window>().ok()?;
            let bounds = widget.compute_bounds(&bar_win)?;
            let bar_left = if bar_win.is_layer_window() { bar_win.margin(Edge::Left) } else { 0 };
            let bar_top = if bar_win.is_layer_window() { bar_win.margin(Edge::Top) } else { 0 };
            let cx = f64::from(bar_left) + f64::from(bounds.x()) + f64::from(bounds.width()) * 0.5;
            let cy = f64::from(bar_top) + f64::from(bounds.y()) + f64::from(bounds.height()) * 0.5;
            Some((cx, cy))
        });

        let fallback_margin = 4;
        match bar_edge {
            BarEdge::Top | BarEdge::Bottom => {
                let primary = if bar_edge == BarEdge::Top { Edge::Top } else { Edge::Bottom };
                window.set_anchor(primary, true);
                window.set_margin(primary, 0);
                if let Some((cx, _)) = anchor_center {
                    let mon_w = gdk_monitor.as_ref().map(|m| m.geometry().width()).unwrap_or(1920);
                    let max_left = (mon_w - win_w).max(0);
                    let left = (cx - f64::from(win_w) * 0.5).round() as i32;
                    window.set_anchor(Edge::Left, true);
                    window.set_margin(Edge::Left, left.clamp(0, max_left));
                } else {
                    match align {
                        FlyoutAlign::Start => {
                            window.set_anchor(Edge::Left, true);
                            window.set_margin(Edge::Left, fallback_margin);
                        }
                        FlyoutAlign::Center => {}
                        FlyoutAlign::End => {
                            window.set_anchor(Edge::Right, true);
                            window.set_margin(Edge::Right, fallback_margin);
                        }
                    }
                }
            }
            BarEdge::Left | BarEdge::Right => {
                let primary = if bar_edge == BarEdge::Left { Edge::Left } else { Edge::Right };
                window.set_anchor(primary, true);
                window.set_margin(primary, 0);
                if let Some((_, cy)) = anchor_center {
                    let mon_h = gdk_monitor.as_ref().map(|m| m.geometry().height()).unwrap_or(1080);
                    let max_top = (mon_h - win_h).max(0);
                    let top = (cy - f64::from(win_h) * 0.5).round() as i32;
                    window.set_anchor(Edge::Top, true);
                    window.set_margin(Edge::Top, top.clamp(0, max_top));
                } else {
                    match align {
                        FlyoutAlign::Start => {
                            window.set_anchor(Edge::Top, true);
                            window.set_margin(Edge::Top, fallback_margin);
                        }
                        FlyoutAlign::Center => {}
                        FlyoutAlign::End => {
                            window.set_anchor(Edge::Bottom, true);
                            window.set_margin(Edge::Bottom, fallback_margin);
                        }
                    }
                }
            }
        }

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(host) = weak.upgrade() {
                    host.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);

        window.present();
        let w_weak = window.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(16), move || {
            if let Some(w) = w_weak.upgrade() {
                w.remove_css_class("entering");
                w.queue_draw();
            }
        });
        *self.current.borrow_mut() = Some((id.to_owned(), window));
    }
}

/// Uniform flyout header: circular icon badge, title + subtitle column, and optional trailing control.
pub fn header(
    icon_name: &str,
    title_text: &str,
    subtitle_text: Option<&str>,
    trailing: Option<&gtk::Widget>,
) -> (gtk::Box, gtk::Image, gtk::Label, gtk::Label) {
    let row = gtk::Box::builder()
        .spacing(10)
        .valign(gtk::Align::Center)
        .css_classes(["flyout-header"])
        .build();

    let icon = gtk::Image::builder()
        .icon_name(icon_name)
        .pixel_size(18)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    let badge = gtk::CenterBox::builder()
        .css_classes(["flyout-header-badge"])
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Center)
        .width_request(34)
        .height_request(34)
        .center_widget(&icon)
        .build();

    let text_col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(1)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let title = gtk::Label::builder()
        .label(title_text)
        .css_classes(["flyout-title"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let subtitle = gtk::Label::builder()
        .label(subtitle_text.unwrap_or(""))
        .css_classes(["flyout-subtitle"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .visible(subtitle_text.is_some_and(|s| !s.is_empty()))
        .build();
    text_col.append(&title);
    text_col.append(&subtitle);

    row.append(&badge);
    row.append(&text_col);
    if let Some(widget) = trailing {
        row.append(widget);
    }
    (row, icon, title, subtitle)
}

/// Uniform rounded card container for flyout sections.
pub fn card() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["flyout-card"])
        .build()
}

/// Full-width subtle footer action button for flyouts.
pub fn footer_action(label: &str, icon_name: &str, on_click: impl Fn() + 'static) -> gtk::Button {
    let content = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
    let img = gtk::Image::from_icon_name(icon_name);
    img.set_pixel_size(14);
    let lbl = gtk::Label::new(Some(label));
    content.append(&img);
    content.append(&lbl);
    let btn = gtk::Button::builder()
        .child(&content)
        .css_classes(["flyout-action"])
        .build();
    btn.connect_clicked(move |_| on_click());
    btn
}
