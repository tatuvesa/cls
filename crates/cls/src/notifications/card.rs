//! One notification drawn as a card, for popups and the history panel.

use std::path::PathBuf;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gdk_pixbuf, gio, glib};

use super::model::{Note, Urgency, now};
use super::{Notifications, Reason};

/// Side of the picture or app icon next to the text.
const IMAGE_SIZE: i32 = 48;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Popup,
    History,
}

pub fn build(n: &Rc<Notifications>, note: &Note, place: Place) -> gtk::Box {
    let config = n.config.borrow().clone();
    let id = note.id;
    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).css_classes(["notification"]).build();
    // Labels below ask for almost no width, so this is the card's width.
    card.set_size_request(config.width.clamp(200, 1000) as i32, -1);
    match note.urgency {
        Urgency::Low => card.add_css_class("low"),
        Urgency::Critical => card.add_css_class("critical"),
        Urgency::Normal => {}
    }

    let header = gtk::Box::builder().spacing(6).css_classes(["header"]).build();
    let app = label(&display_name(note), "app-name");
    app.set_hexpand(true);
    header.append(&app);
    header.append(&gtk::Label::builder().label(note.age(now())).css_classes(["age"]).build());
    let close = gtk::Button::builder()
        .icon_name("window-close-symbolic")
        .css_classes(["close"])
        .focusable(false)
        .valign(gtk::Align::Center)
        .tooltip_text("Dismiss")
        .build();
    let weak = Rc::downgrade(n);
    close.connect_clicked(move |_| {
        if let Some(n) = weak.upgrade() {
            n.close(id, Reason::Dismissed);
        }
    });
    header.append(&close);
    card.append(&header);

    let content = gtk::Box::builder().spacing(12).build();
    if let Some(image) = image(note) {
        content.append(&image);
    }
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).build();
    if !note.summary.is_empty() {
        let summary = label(&note.summary, "summary");
        summary.set_wrap(true);
        summary.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        summary.set_lines(2);
        text.append(&summary);
    }
    if !note.body.is_empty() && !(place == Place::Popup && config.privacy) {
        let body = label("", "body");
        body.set_markup(&note.body);
        body.set_wrap(true);
        body.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        body.set_lines(if place == Place::Popup { 4 } else { 8 });
        body.connect_activate_link(|_, uri| {
            open_link(uri);
            glib::Propagation::Stop
        });
        text.append(&body);
    }
    if let Some(value) = note.progress {
        let bar = gtk::ProgressBar::builder().fraction(f64::from(value) / 100.0).css_classes(["value"]).build();
        bar.set_margin_top(4);
        text.append(&bar);
    }
    content.append(&text);
    card.append(&content);

    if !note.actions.is_empty() {
        let row = gtk::Box::builder().spacing(6).homogeneous(true).css_classes(["actions"]).build();
        for (key, text) in &note.actions {
            let caption = label(text, "action-label");
            caption.set_xalign(0.5);
            let button = gtk::Button::builder().child(&caption).focusable(false).hexpand(true).build();
            let (weak, key) = (Rc::downgrade(n), key.clone());
            button.connect_clicked(move |_| {
                if let Some(n) = weak.upgrade() {
                    n.invoke(id, &key);
                }
            });
            row.append(&button);
        }
        card.append(&row);
    }

    // Buttons and links claim their own clicks, so this only sees clicks on the card itself.
    let click = gtk::GestureClick::builder().button(0).build();
    let weak = Rc::downgrade(n);
    let app_for_menu = note.app_name.clone();
    let card_weak = card.downgrade();
    click.connect_released(move |gesture, _, x, y| {
        let Some(n) = weak.upgrade() else { return };
        match gesture.current_button() {
            1 => n.click(id),
            2 => n.close(id, Reason::Dismissed),
            3 if !app_for_menu.trim().is_empty() => {
                if let Some(card) = card_weak.upgrade() {
                    show_app_rule_menu(&card, &app_for_menu, x, y);
                }
            }
            _ => {}
        }
    });
    card.add_controller(click);
    card
}

fn show_app_rule_menu(parent: &gtk::Box, app_name: &str, x: f64, y: f64) {
    let pop = gtk::Popover::builder().has_arrow(false).build();
    pop.set_parent(parent);
    pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    let menu = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    let mute = gtk::Button::builder().label(format!("Mute {app_name}")).css_classes(["flat"]).build();
    let allow = gtk::Button::builder().label(format!("Allow {app_name} in DND")).css_classes(["flat"]).build();
    {
        let pop = pop.downgrade();
        let app = app_name.to_owned();
        mute.connect_clicked(move |_| {
            upsert_rule(&app, true, false);
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
        });
    }
    {
        let pop = pop.downgrade();
        let app = app_name.to_owned();
        allow.connect_clicked(move |_| {
            upsert_rule(&app, false, true);
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
        });
    }
    menu.append(&mute);
    menu.append(&allow);
    pop.set_child(Some(&menu));
    pop.connect_closed(|p| p.unparent());
    pop.popup();
}

fn upsert_rule(app_name: &str, mute: bool, allow_in_dnd: bool) {
    let path = cls_config::config_path();
    let Ok((mut cfg, _)) = cls_config::Config::load(&path) else { return };
    if let Some(r) = cfg.notifications.rules.iter_mut().find(|r| r.app.eq_ignore_ascii_case(app_name) && r.summary.is_empty()) {
        if mute {
            r.mute = true;
        }
        if allow_in_dnd {
            r.allow_in_dnd = true;
        }
    } else {
        cfg.notifications.rules.push(cls_config::NotificationRule {
            app: app_name.to_owned(),
            mute,
            allow_in_dnd,
            ..cls_config::NotificationRule::default()
        });
    }
    let _ = cfg.save(&path);
}

/// A label that takes the width it is given instead of asking for its text's width, so long
/// text wraps or ends in "…" inside the card.
fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .css_classes([class])
        .xalign(0.0)
        .max_width_chars(1)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build()
}

/// The app's name as the user knows it: its desktop entry's name if there is one.
fn display_name(note: &Note) -> String {
    let entry = app(note).map(|a| a.display_name().to_string());
    match (note.app_name.trim(), entry) {
        (_, Some(name)) if !name.is_empty() => name,
        ("", _) => "Notification".to_owned(),
        (name, _) => name.to_owned(),
    }
}

fn app(note: &Note) -> Option<gio_unix::DesktopAppInfo> {
    let entry = note.desktop_entry.trim();
    (!entry.is_empty())
        .then(|| crate::apps::app_by_id(entry))
        .flatten()
        .or_else(|| crate::apps::app_for_class(note.app_name.trim()))
}

/// The notification's picture, else its icon, else its app's icon.
fn image(note: &Note) -> Option<gtk::Widget> {
    let picture = match &note.image {
        Some(img) => Some(
            gdk::MemoryTexture::new(
                img.width as i32,
                img.height as i32,
                gdk::MemoryFormat::R8g8b8a8,
                &glib::Bytes::from(&img.rgba[..]),
                img.width as usize * 4,
            )
            .upcast::<gdk::Paintable>(),
        ),
        None => file_path(&note.image_path).and_then(|p| texture_from_file(&p)),
    };
    if let Some(paintable) = picture {
        let image = gtk::Image::builder().paintable(&paintable).pixel_size(IMAGE_SIZE).css_classes(["image"]).build();
        image.set_overflow(gtk::Overflow::Hidden);
        image.set_valign(gtk::Align::Start);
        return Some(image.upcast());
    }
    let icon = themed(&note.image_path)
        .or_else(|| match file_path(&note.app_icon) {
            Some(path) => Some(gio::FileIcon::new(&gio::File::for_path(path)).upcast()),
            None => themed(&note.app_icon),
        })
        .or_else(|| app(note).and_then(|a| a.icon()))?;
    let image = gtk::Image::builder().gicon(&icon).pixel_size(IMAGE_SIZE).css_classes(["app-icon"]).build();
    image.set_valign(gtk::Align::Start);
    Some(image.upcast())
}

/// A local file named by path or `file://` URI.
fn file_path(s: &str) -> Option<PathBuf> {
    let s = s.trim();
    if s.starts_with("file://") {
        gio::File::for_uri(s).path()
    } else if s.starts_with('/') {
        Some(PathBuf::from(s))
    } else {
        None
    }
}

/// An icon name the theme has.
fn themed(name: &str) -> Option<gio::Icon> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let display = gdk::Display::default()?;
    gtk::IconTheme::for_display(&display).has_icon(name).then(|| gio::ThemedIcon::new(name).upcast())
}

/// Load a picture no bigger than needed (screenshots can be huge).
fn texture_from_file(path: &std::path::Path) -> Option<gdk::Paintable> {
    let size = IMAGE_SIZE * 2;
    let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(path, size, size, true).ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf).upcast())
}

/// Links in messages open in the default app; only web and mail links are followed.
fn open_link(uri: &str) {
    let scheme = uri.split(':').next().unwrap_or("").to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "mailto") {
        eprintln!("cls: notifications: not opening {scheme}: link");
        return;
    }
    if let Err(e) = gio::AppInfo::launch_default_for_uri(uri, None::<&gio::AppLaunchContext>) {
        eprintln!("cls: notifications: opening {uri} failed: {e}");
    }
}
