//! Small builders that bind one libadwaita row to one config value.

use adw::prelude::*;
use cls_config::Config;
use gtk4 as gtk;
use gtk4::gdk;

use crate::Ctx;

pub fn group(title: &str, description: Option<&str>) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title(title).build();
    if let Some(d) = description {
        g.set_description(Some(d));
    }
    g
}

pub fn switch(
    ctx: &Ctx,
    title: &str,
    subtitle: &str,
    get: impl Fn(&Config) -> bool,
    set: impl Fn(&mut Config, bool) + 'static,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(ctx.get(get)).build();
    let ctx = ctx.clone();
    row.connect_active_notify(move |r| {
        let v = r.is_active();
        ctx.edit(|c| set(c, v));
    });
    row
}

#[allow(clippy::too_many_arguments)]
pub fn spin(
    ctx: &Ctx,
    title: &str,
    subtitle: &str,
    range: (f64, f64, f64),
    digits: u32,
    get: impl Fn(&Config) -> f64,
    set: impl Fn(&mut Config, f64) + 'static,
) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(range.0, range.1, range.2);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row.set_digits(digits);
    row.set_value(ctx.get(get));
    let ctx = ctx.clone();
    row.connect_value_notify(move |r| {
        let v = r.value();
        ctx.edit(|c| set(c, v));
    });
    row
}

/// Text entry; changes apply as you type (saving is debounced).
pub fn entry(
    ctx: &Ctx,
    title: &str,
    get: impl Fn(&Config) -> String,
    set: impl Fn(&mut Config, String) + 'static,
) -> adw::EntryRow {
    let row = adw::EntryRow::builder().title(title).text(ctx.get(get)).build();
    let ctx = ctx.clone();
    row.connect_changed(move |r| {
        let v = r.text().to_string();
        ctx.edit(|c| set(c, v));
    });
    row
}

/// Comma-separated list of strings.
pub fn list_entry(
    ctx: &Ctx,
    title: &str,
    get: impl Fn(&Config) -> Vec<String>,
    set: impl Fn(&mut Config, Vec<String>) + 'static,
) -> adw::EntryRow {
    entry(
        ctx,
        title,
        move |c| get(c).join(", "),
        move |c, v| set(c, v.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()),
    )
}

pub fn combo(
    ctx: &Ctx,
    title: &str,
    subtitle: &str,
    options: &[&str],
    get: impl Fn(&Config) -> usize,
    set: impl Fn(&mut Config, usize) + 'static,
) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .title(title)
        .subtitle(subtitle)
        .model(&gtk::StringList::new(options))
        .selected(ctx.get(get) as u32)
        .build();
    let ctx = ctx.clone();
    row.connect_selected_notify(move |r| {
        let v = r.selected() as usize;
        ctx.edit(|c| set(c, v));
    });
    row
}

/// Colour picker for a CSS colour string.
pub fn color(
    ctx: &Ctx,
    title: &str,
    get: impl Fn(&Config) -> String,
    set: impl Fn(&mut Config, String) + 'static,
) -> adw::ActionRow {
    let current = ctx.get(get);
    let row = adw::ActionRow::builder().title(title).subtitle(&current).build();
    let button = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
    button.set_valign(gtk::Align::Center);
    if let Ok(rgba) = gdk::RGBA::parse(&current) {
        button.set_rgba(&rgba);
    }
    let ctx = ctx.clone();
    let r = row.clone();
    button.connect_rgba_notify(move |b| {
        let css = to_css(&b.rgba());
        r.set_subtitle(&css);
        ctx.edit(|c| set(c, css.clone()));
    });
    row.add_suffix(&button);
    row
}

fn to_css(c: &gdk::RGBA) -> String {
    let (r, g, b) = ((c.red() * 255.0).round() as u8, (c.green() * 255.0).round() as u8, (c.blue() * 255.0).round() as u8);
    if c.alpha() >= 0.999 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("rgba({r}, {g}, {b}, {:.2})", c.alpha())
    }
}

/// A row with a button at the end.
pub fn button_row(title: &str, subtitle: &str, label: &str, on_click: impl Fn() + 'static) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).subtitle(subtitle).build();
    let button = gtk::Button::builder().label(label).valign(gtk::Align::Center).build();
    button.connect_clicked(move |_| on_click());
    row.add_suffix(&button);
    row
}

/// Index of `value` in `all`, for enum <-> combo row mapping.
pub fn index_of<T: PartialEq>(all: &[T], value: &T) -> usize {
    all.iter().position(|v| v == value).unwrap_or(0)
}
