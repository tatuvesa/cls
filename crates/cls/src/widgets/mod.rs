//! Bar widgets. Each one owns its GTK widget and gets `update` calls with the latest
//! Hyprland snapshot. Widgets that only depend on time or /proc ignore updates.

mod audio;
pub mod battery;
mod bluetooth;
mod clock;
mod marquee;
mod media;
mod network;
mod notifications;
pub mod system;
mod tray;
mod updates;
mod wifi_list;
mod window_title;
pub mod workspaces;

use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;

use cls_config::{Bar, Config, WidgetKind};

use crate::state::HyprState;

pub trait Widget {
    fn root(&self) -> gtk::Widget;
    fn update(&self, _state: &HyprState) {}
}

/// Everything a widget may need to know about the bar it lives in.
pub struct BarContext<'a> {
    pub config: &'a Config,
    pub bar: &'a Bar,
    /// Output name of the bar's monitor, e.g. "DP-1".
    pub monitor: String,
    pub vertical: bool,
    pub section: crate::flyout::FlyoutAlign,
    pub notifications: &'a Rc<crate::notifications::Notifications>,
    pub flyout: &'a Rc<crate::flyout::FlyoutHost>,
    pub osd: &'a Rc<crate::osd::Osd>,
}

impl BarContext<'_> {
    pub fn orientation(&self) -> gtk::Orientation {
        if self.vertical { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }
    }

    pub fn icon_size(&self, base: f32) -> i32 {
        (base * self.bar.icon_scale.clamp(0.25, 4.0)).round() as i32
    }
}

pub fn build(kind: &WidgetKind, ctx: &BarContext) -> Option<Box<dyn Widget>> {
    let widget: Box<dyn Widget> = match kind {
        WidgetKind::Workspaces => Box::new(workspaces::Workspaces::new(ctx)),
        WidgetKind::Clock => Box::new(clock::Clock::new(ctx)),
        WidgetKind::WindowTitle => {
            if ctx.vertical && !ctx.config.widgets.window_title.show_on_vertical {
                return None;
            }
            Box::new(window_title::WindowTitle::new(ctx))
        }
        WidgetKind::Cpu => Box::new(system::System::cpu(ctx)),
        WidgetKind::Memory => Box::new(system::System::memory(ctx)),
        WidgetKind::Vram => Box::new(system::System::vram(ctx)),
        WidgetKind::LauncherButton => Box::new(Static(launcher_button(ctx))),
        WidgetKind::Notifications => Box::new(notifications::Bell::new(ctx)),
        WidgetKind::ControlCenter => Box::new(Static(control_center_button(ctx))),
        WidgetKind::Battery => Box::new(battery::Battery::new(ctx)),
        WidgetKind::Network => Box::new(network::Network::new(ctx)),
        WidgetKind::Bluetooth => Box::new(bluetooth::Bluetooth::new(ctx)),
        WidgetKind::Audio => Box::new(audio::Audio::new(ctx)),
        WidgetKind::Media => Box::new(media::Media::new(ctx)),
        WidgetKind::Tray => Box::new(tray::Tray::new(ctx)),
        WidgetKind::Clipboard => Box::new(Static(clipboard_button(ctx))),
        WidgetKind::Notepad => Box::new(Static(notepad_button(ctx))),
        WidgetKind::Updates => Box::new(updates::Updates::new(ctx)),
        WidgetKind::Separator => {
            let sep = gtk::Separator::new(ctx.orientation().opposite());
            sep.add_css_class("separator-widget");
            // A short line of its own length, not as tall as its neighbours.
            sep.set_valign(gtk::Align::Center);
            sep.set_halign(gtk::Align::Center);
            Box::new(Static(sep.upcast()))
        }
        WidgetKind::Spacer => {
            let spacer = gtk::Box::builder().css_classes(["spacer-widget"]).build();
            if ctx.vertical {
                spacer.set_vexpand(true);
            } else {
                spacer.set_hexpand(true);
            }
            Box::new(Static(spacer.upcast()))
        }
        WidgetKind::Unknown => return None,
    };
    widget.root().add_css_class("widget");
    Some(widget)
}

/// A widget that never changes after it is built.
struct Static(gtk::Widget);

impl Widget for Static {
    fn root(&self) -> gtk::Widget {
        self.0.clone()
    }
}

fn launcher_button(ctx: &BarContext) -> gtk::Widget {
    let image = gtk::Image::from_icon_name(&ctx.config.widgets.launcher_button.icon);
    image.set_pixel_size(ctx.icon_size(18.0));
    let button = gtk::Button::builder()
        .child(&image)
        .css_classes(["launcher-button"])
        .focusable(false)
        .tooltip_text("Applications")
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    // Pass trigger position + monitor so the launcher opens from this button's edge.
    let pos = crate::launcher::position_from_bar(ctx.bar.edge, ctx.section);
    let target = format!("toggle@{}@{}", pos.as_str(), ctx.monitor);
    button.set_action_name(Some("app.launcher"));
    button.set_action_target_value(Some(&target.to_variant()));
    button.upcast()
}

fn clipboard_button(ctx: &BarContext) -> gtk::Widget {
    let image = gtk::Image::from_icon_name("edit-paste-symbolic");
    image.set_pixel_size(ctx.icon_size(16.0));
    let button = gtk::Button::builder()
        .child(&image)
        .css_classes(["bar-button", "clipboard-button"])
        .focusable(false)
        .tooltip_text("Clipboard history")
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    button.set_action_name(Some("app.clipboard"));
    button.set_action_target_value(Some(&"toggle".to_variant()));
    button.upcast()
}

fn control_center_button(ctx: &BarContext) -> gtk::Widget {
    let image = gtk::Image::from_icon_name("open-menu-symbolic");
    image.set_pixel_size(ctx.icon_size(16.0));
    let button = gtk::Button::builder()
        .child(&image)
        .css_classes(["bar-button", "control-center-button"])
        .focusable(false)
        .tooltip_text("Control center")
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    button.set_action_name(Some("app.control-center"));
    button.set_action_target_value(Some(&"toggle".to_variant()));
    button.upcast()
}

trait Opposite {
    fn opposite(self) -> Self;
}

impl Opposite for gtk::Orientation {
    fn opposite(self) -> Self {
        if self == gtk::Orientation::Horizontal { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }
    }
}

fn notepad_button(ctx: &BarContext) -> gtk::Widget {
    let image = gtk::Image::from_icon_name("accessories-text-editor-symbolic");
    image.set_pixel_size(ctx.icon_size(16.0));
    let button = gtk::Button::builder()
        .child(&image)
        .css_classes(["bar-button", "notepad-button"])
        .focusable(false)
        .tooltip_text("Notepad")
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    button.set_action_name(Some("app.notepad"));
    button.set_action_target_value(Some(&"toggle".to_variant()));
    button.upcast()
}
