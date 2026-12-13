//! Small builders that bind one libadwaita row to one config value. Every option row gets
//! a reset button that shows while the value differs from its default.

use adw::prelude::*;
use cls_config::Config;
use gtk4 as gtk;
use gtk4::gdk;

use crate::Ctx;

thread_local! {
    static DEFAULTS: Config = Config::default();
}

/// Read a value from the default config.
pub fn default_of<T>(get: impl FnOnce(&Config) -> T) -> T {
    DEFAULTS.with(get)
}

pub fn group(title: &str, description: Option<&str>) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title(title).build();
    if let Some(d) = description {
        g.set_description(Some(d));
    }
    g
}

/// A small button that puts an option back to its default (`what` describes the default).
pub fn reset_button(what: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text(format!("Reset to default ({what})"))
        .valign(gtk::Align::Center)
        .focus_on_click(false)
        .css_classes(["flat", "circular", "reset-button"])
        .build()
}

/// Add a reset button to an action row (switch, spin and combo rows too), just before the
/// row's own control, so the control doesn't move when the button comes and goes.
pub fn add_reset(row: &impl IsA<adw::ActionRow>, button: &gtk::Button) {
    row.add_suffix(button);
    to_front(button);
}

/// The same for an entry row: right after the text.
pub fn add_entry_reset(row: &adw::EntryRow, button: &gtk::Button) {
    row.add_suffix(button);
    to_front(button);
}

fn to_front(button: &gtk::Button) {
    if let Some(parent) = button.parent().and_downcast::<gtk::Box>() {
        parent.reorder_child_after(button, None::<&gtk::Widget>);
    }
}

pub fn on_off(v: bool) -> &'static str {
    if v { "on" } else { "off" }
}

/// How a default text reads in a tooltip.
pub fn quoted(text: &str) -> String {
    if text.is_empty() { "empty".into() } else { format!("“{text}”") }
}

/// Whether two spin values are the same at the precision shown.
pub fn same_value(a: f64, b: f64, digits: u32) -> bool {
    (a - b).abs() < 0.5 * 10f64.powi(-(digits as i32))
}

/// A switch row with a reset button; `on_change` gets every new value.
pub fn switch_row(title: &str, subtitle: &str, current: bool, default: bool, on_change: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(current).build();
    let reset = reset_button(on_off(default));
    add_reset(&row, &reset);
    reset.set_visible(current != default);
    let weak = row.downgrade();
    reset.connect_clicked(move |_| {
        if let Some(row) = weak.upgrade() {
            row.set_active(default);
        }
    });
    row.connect_active_notify(move |r| {
        let v = r.is_active();
        reset.set_visible(v != default);
        on_change(v);
    });
    row
}

/// A spin row with a reset button.
#[allow(clippy::too_many_arguments)]
pub fn spin_row(
    title: &str,
    subtitle: &str,
    range: (f64, f64, f64),
    digits: u32,
    current: f64,
    default: f64,
    on_change: impl Fn(f64) + 'static,
) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(range.0, range.1, range.2);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row.set_digits(digits);
    row.set_value(current);
    let reset = reset_button(&format!("{default:.*}", digits as usize));
    add_reset(&row, &reset);
    reset.set_visible(!same_value(row.value(), default, digits));
    let weak = row.downgrade();
    reset.connect_clicked(move |_| {
        if let Some(row) = weak.upgrade() {
            row.set_value(default);
        }
    });
    row.connect_value_notify(move |r| {
        let v = r.value();
        reset.set_visible(!same_value(v, default, digits));
        on_change(v);
    });
    row
}

/// A combo row with a reset button; values are indices into `options`.
pub fn combo_row(
    title: &str,
    subtitle: &str,
    options: &[&str],
    current: usize,
    default: usize,
    on_change: impl Fn(usize) + 'static,
) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .title(title)
        .subtitle(subtitle)
        .model(&gtk::StringList::new(options))
        .selected(current as u32)
        .build();
    let reset = reset_button(options.get(default).copied().unwrap_or("first option"));
    add_reset(&row, &reset);
    reset.set_visible(current != default);
    let weak = row.downgrade();
    reset.connect_clicked(move |_| {
        if let Some(row) = weak.upgrade() {
            row.set_selected(default as u32);
        }
    });
    row.connect_selected_notify(move |r| {
        let v = r.selected() as usize;
        reset.set_visible(v != default);
        on_change(v);
    });
    row
}

/// An entry row with a reset button; `on_change` gets the row too, to mark bad input.
pub fn entry_row(title: &str, current: &str, default: &str, on_change: impl Fn(&adw::EntryRow, String) + 'static) -> adw::EntryRow {
    let row = adw::EntryRow::builder().title(title).text(current).build();
    let reset = reset_button(&quoted(default));
    add_entry_reset(&row, &reset);
    reset.set_visible(current != default);
    let default = default.to_owned();
    {
        let weak = row.downgrade();
        let default = default.clone();
        reset.connect_clicked(move |_| {
            if let Some(row) = weak.upgrade() {
                row.set_text(&default);
            }
        });
    }
    row.connect_changed(move |r| {
        let v = r.text().to_string();
        reset.set_visible(v != default);
        on_change(r, v);
    });
    row
}

pub fn switch(
    ctx: &Ctx,
    title: &str,
    subtitle: &str,
    get: impl Fn(&Config) -> bool,
    set: impl Fn(&mut Config, bool) + 'static,
) -> adw::SwitchRow {
    let ctx2 = ctx.clone();
    switch_row(title, subtitle, ctx.get(&get), default_of(&get), move |v| ctx2.edit(|c| set(c, v)))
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
    let ctx2 = ctx.clone();
    spin_row(title, subtitle, range, digits, ctx.get(&get), default_of(&get), move |v| ctx2.edit(|c| set(c, v)))
}

/// Text entry; changes apply as you type (saving is debounced).
pub fn entry(
    ctx: &Ctx,
    title: &str,
    get: impl Fn(&Config) -> String,
    set: impl Fn(&mut Config, String) + 'static,
) -> adw::EntryRow {
    let ctx2 = ctx.clone();
    entry_row(title, &ctx.get(&get), &default_of(&get), move |_, v| ctx2.edit(|c| set(c, v)))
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

/// A Hyprland key combination with a record button. Only combinations Hyprland accepts are
/// saved (an empty field too, which removes the shortcut); others are marked as errors.
pub fn keys_entry(
    ctx: &Ctx,
    title: &str,
    get: impl Fn(&Config) -> String,
    set: impl Fn(&mut Config, String) + 'static,
) -> adw::EntryRow {
    let default = default_of(&get);
    let row = adw::EntryRow::builder().title(title).text(ctx.get(&get)).build();
    row.add_suffix(&crate::keybinds::record_button(&row));
    let reset = reset_button(&quoted(&default));
    add_entry_reset(&row, &reset);
    reset.set_visible(row.text().trim() != default);
    {
        let weak = row.downgrade();
        let default = default.clone();
        reset.connect_clicked(move |_| {
            if let Some(row) = weak.upgrade() {
                row.set_text(&default);
            }
        });
    }
    let ctx = ctx.clone();
    row.connect_changed(move |r| {
        let v = r.text().trim().to_owned();
        reset.set_visible(v != default);
        if v.is_empty() || keys_ok(&v) {
            r.remove_css_class("error");
            r.set_tooltip_text(None);
            ctx.edit(|c| set(c, v));
        } else {
            r.add_css_class("error");
            r.set_tooltip_text(Some("Hyprland doesn't know this key combination, so it isn't saved"));
        }
    });
    row
}

/// Whether Hyprland would accept `keys` as a bind.
pub fn keys_ok(keys: &str) -> bool {
    cls_config::valid_keys(keys, key_exists)
}

/// Whether `name` is a key Hyprland knows. Hyprland matches XKB key names ignoring case,
/// so try the spellings XKB uses (`q`, `Q`, `Return`, `Page_Up`).
fn key_exists(name: &str) -> bool {
    let title: String = name
        .split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map(|c| c.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect()).unwrap_or_default()
        })
        .collect::<Vec<String>>()
        .join("_");
    [name.to_owned(), name.to_lowercase(), name.to_uppercase(), title]
        .iter()
        .any(|v| gdk::Key::from_name(v.as_str()).is_some_and(|k| k != gdk::Key::VoidSymbol))
}

pub fn combo(
    ctx: &Ctx,
    title: &str,
    subtitle: &str,
    options: &[&str],
    get: impl Fn(&Config) -> usize,
    set: impl Fn(&mut Config, usize) + 'static,
) -> adw::ComboRow {
    let ctx2 = ctx.clone();
    combo_row(title, subtitle, options, ctx.get(&get), default_of(&get), move |v| ctx2.edit(|c| set(c, v)))
}

/// Colour picker for a CSS colour string.
pub fn color(
    ctx: &Ctx,
    title: &str,
    get: impl Fn(&Config) -> String,
    set: impl Fn(&mut Config, String) + 'static,
) -> adw::ActionRow {
    let current = ctx.get(&get);
    let default = default_of(&get);
    let row = adw::ActionRow::builder().title(title).subtitle(&current).build();
    let button = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
    button.set_valign(gtk::Align::Center);
    if let Ok(rgba) = gdk::RGBA::parse(&current) {
        button.set_rgba(&rgba);
    }
    row.add_suffix(&button);
    let default_rgba = gdk::RGBA::parse(&default).ok();
    let reset = reset_button(&default);
    add_reset(&row, &reset);
    let differs = move |rgba: &gdk::RGBA| default_rgba.is_none_or(|d| to_css(&d) != to_css(rgba));
    reset.set_visible(default_rgba.is_some() && differs(&button.rgba()));
    {
        let button = button.downgrade();
        reset.connect_clicked(move |_| {
            if let (Some(button), Some(rgba)) = (button.upgrade(), default_rgba) {
                button.set_rgba(&rgba);
            }
        });
    }
    let ctx = ctx.clone();
    let r = row.clone();
    button.connect_rgba_notify(move |b| {
        let css = to_css(&b.rgba());
        r.set_subtitle(&css);
        reset.set_visible(differs(&b.rgba()));
        ctx.edit(|c| set(c, css.clone()));
    });
    row
}

/// Optional colour override picker: empty string means "Auto (following theme / Matugen)".
/// Clicking the colour swatch sets a custom override; clicking the reset button clears it back to `""`.
pub fn optional_color(
    ctx: &Ctx,
    title: &str,
    fallback: impl Fn(&Config) -> String + 'static,
    get: impl Fn(&Config) -> String + 'static,
    set: impl Fn(&mut Config, String) + 'static,
) -> adw::ActionRow {
    let current = ctx.get(&get);
    let is_set = !current.trim().is_empty();
    let preview = if is_set { current.clone() } else { ctx.get(&fallback) };
    let subtitle = if is_set { current.clone() } else { "Auto (following theme)".into() };

    let row = adw::ActionRow::builder().title(title).subtitle(&subtitle).build();
    let button = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
    button.set_valign(gtk::Align::Center);
    if let Ok(rgba) = gdk::RGBA::parse(&preview) {
        button.set_rgba(&rgba);
    }
    row.add_suffix(&button);

    let reset = reset_button("Auto");
    add_reset(&row, &reset);
    reset.set_visible(is_set);

    let syncing = std::rc::Rc::new(std::cell::Cell::new(false));
    let set = std::rc::Rc::new(set);
    let fallback = std::rc::Rc::new(fallback);

    {
        let button = button.downgrade();
        let row_w = row.downgrade();
        let reset_w = reset.downgrade();
        let syncing = syncing.clone();
        let ctx = ctx.clone();
        let set = set.clone();
        let fallback = fallback.clone();
        reset.connect_clicked(move |_| {
            ctx.edit(|c| set(c, String::new()));
            let fb = ctx.get(|c| fallback(c));
            syncing.set(true);
            if let Some(b) = button.upgrade()
                && let Ok(rgba) = gdk::RGBA::parse(&fb)
            {
                b.set_rgba(&rgba);
            }
            syncing.set(false);
            if let Some(r) = row_w.upgrade() {
                r.set_subtitle("Auto (following theme)");
            }
            if let Some(rb) = reset_w.upgrade() {
                rb.set_visible(false);
            }
        });
    }
    {
        let syncing = syncing.clone();
        let ctx = ctx.clone();
        let r = row.clone();
        let reset = reset.clone();
        button.connect_rgba_notify(move |b| {
            if syncing.get() {
                return;
            }
            let css = to_css(&b.rgba());
            r.set_subtitle(&css);
            reset.set_visible(true);
            ctx.edit(|c| set(c, css.clone()));
        });
    }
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

#[cfg(test)]
mod tests {
    #[test]
    fn spin_precision() {
        assert!(super::same_value(0.9, 0.900_000_1, 2));
        assert!(!super::same_value(0.9, 0.95, 2));
        assert!(super::same_value(13.0, 13.2, 0));
        assert!(!super::same_value(13.0, 14.0, 0));
    }
}
