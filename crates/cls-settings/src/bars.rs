//! The Bars page: layout presets, then one group per bar with every bar option, and
//! widget pickers for the start / centre / end sections.

use adw::prelude::*;
use cls_config::presets::LAYOUTS;
use cls_config::{Bar, BarStyle, Config, Edge, LayerChoice, WidgetKind, WidgetStyle, valid_name};
use gtk4 as gtk;

use crate::Ctx;
use crate::rows::{button_row, group, index_of};

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    let count = ctx.get(|c| c.bars.len());
    for index in 0..count {
        p.add(&bar_group(ctx, index));
    }

    let g = group("Add a bar", None);
    let quick_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    for layout in LAYOUTS {
        let btn = gtk::Button::builder()
            .label(layout.name)
            .tooltip_text(layout.description)
            .css_classes(["flat"])
            .build();
        quick_box.append(&btn);
        let ctx = ctx.clone();
        btn.connect_clicked(move |_| {
            ctx.edit(|c| {
                (layout.apply)(c);
                crate::docks::fill_default_pins(c);
            });
            ctx.reload_ui();
            ctx.toast(&format!("Applied “{}”", layout.name));
        });
    }
    let quick_pop = gtk::Popover::builder().child(&quick_box).build();
    let quick_btn = gtk::MenuButton::builder()
        .label("Starter layouts")
        .popover(&quick_pop)
        .css_classes(["flat"])
        .build();
    g.set_header_suffix(Some(&quick_btn));
    let edges = Edge::ALL;
    let edge = adw::ComboRow::builder()
        .title("Screen edge")
        .model(&gtk::StringList::new(&["Top", "Bottom", "Left", "Right"]))
        .build();
    g.add(&edge);
    let ctx2 = ctx.clone();
    g.add(&button_row("New bar", "Uses default settings for that edge", "Add", move || {
        let e = edges[edge.selected() as usize];
        ctx2.edit(|c| {
            let name = (1..).map(|n| format!("bar{n}")).find(|n| !c.bars.iter().any(|b| &b.name == n)).unwrap();
            c.bars.push(Bar::new(name, e));
        });
        ctx2.reload_ui();
    }));
    p.add(&g);
    p
}

/// Read or write bar `index` (bars can be removed while closures still exist).
fn with_bar<T: Default>(c: &Config, index: usize, f: impl FnOnce(&Bar) -> T) -> T {
    c.bars.get(index).map(f).unwrap_or_default()
}

fn edit_bar(ctx: &Ctx, index: usize, f: impl FnOnce(&mut Bar)) {
    ctx.edit(|c| {
        if let Some(b) = c.bars.get_mut(index) {
            f(b)
        }
    });
}

fn bar_switch(ctx: &Ctx, i: usize, title: &str, subtitle: &str, get: fn(&Bar) -> bool, set: fn(&mut Bar, bool)) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(ctx.get(|c| with_bar(c, i, get))).build();
    let ctx = ctx.clone();
    row.connect_active_notify(move |r| {
        let v = r.is_active();
        edit_bar(&ctx, i, |b| set(b, v));
    });
    row
}

#[allow(clippy::too_many_arguments)]
fn bar_spin(
    ctx: &Ctx,
    i: usize,
    title: &str,
    subtitle: &str,
    range: (f64, f64, f64),
    digits: u32,
    get: fn(&Bar) -> f64,
    set: fn(&mut Bar, f64),
) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(range.0, range.1, range.2);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row.set_digits(digits);
    row.set_value(ctx.get(|c| with_bar(c, i, get)));
    let ctx = ctx.clone();
    row.connect_value_notify(move |r| {
        let v = r.value();
        edit_bar(&ctx, i, |b| set(b, v));
    });
    row
}

fn bar_combo<T: PartialEq + Copy + 'static>(
    ctx: &Ctx,
    i: usize,
    title: &str,
    labels: &[&str],
    values: &'static [T],
    get: fn(&Bar) -> T,
    set: fn(&mut Bar, T),
) -> adw::ComboRow {
    let selected = ctx.get(|c| c.bars.get(i).map(|b| index_of(values, &get(b))).unwrap_or(0));
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(labels))
        .selected(selected as u32)
        .build();
    let ctx = ctx.clone();
    row.connect_selected_notify(move |r| {
        if let Some(v) = values.get(r.selected() as usize).copied() {
            edit_bar(&ctx, i, |b| set(b, v));
        }
    });
    row
}

fn bar_group(ctx: &Ctx, i: usize) -> adw::PreferencesGroup {
    let name = ctx.get(|c| with_bar(c, i, |b| b.name.clone()));
    let g = group(&format!("Bar “{name}”"), None);

    let remove = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Remove this bar").build();
    remove.add_css_class("flat");
    {
        let ctx = ctx.clone();
        remove.connect_clicked(move |_| {
            ctx.edit(|c| {
                if i < c.bars.len() {
                    c.bars.remove(i);
                }
            });
            ctx.reload_ui();
        });
    }
    g.set_header_suffix(Some(&remove));

    // Placement
    let placement = expander("Placement", "Edge, monitors, size and spacing from the screen");
    let name_row = adw::EntryRow::builder().title("Name").text(&name).build();
    {
        let ctx = ctx.clone();
        name_row.connect_changed(move |r| {
            let v = r.text().to_string();
            let taken = ctx.get(|c| c.bars.iter().enumerate().any(|(j, b)| j != i && b.name == v));
            if valid_name(&v) && !taken {
                r.remove_css_class("error");
                edit_bar(&ctx, i, |b| b.name = v);
            } else {
                r.add_css_class("error");
            }
        });
    }
    placement.add_row(&name_row);
    placement.add_row(&bar_switch(ctx, i, "Enabled", "", |b| b.enabled, |b, v| b.enabled = v));
    const EDGES: [Edge; 4] = Edge::ALL;
    placement.add_row(&bar_combo(ctx, i, "Edge", &["Top", "Bottom", "Left", "Right"], &EDGES, |b| b.edge, |b, v| b.edge = v));
    let monitors = adw::EntryRow::builder()
        .title("Monitors (comma separated, empty = all)")
        .text(ctx.get(|c| with_bar(c, i, |b| b.monitors.join(", "))))
        .build();
    {
        let ctx = ctx.clone();
        monitors.connect_changed(move |r| {
            let v: Vec<String> = r.text().split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
            edit_bar(&ctx, i, |b| b.monitors = v);
        });
    }
    placement.add_row(&monitors);
    placement.add_row(&bar_spin(ctx, i, "Thickness", "Pixels", (16.0, 120.0, 1.0), 0, |b| b.size as f64, |b, v| b.size = v as u32));
    const STYLES: [BarStyle; 2] = [BarStyle::Floating, BarStyle::Full];
    placement.add_row(&bar_combo(ctx, i, "Style", &["Floating", "Full width (attached)"], &STYLES, |b| b.style, |b, v| b.style = v));
    placement.add_row(&bar_spin(ctx, i, "Gap to screen edge", "Floating style, pixels", (0.0, 64.0, 1.0), 0, |b| b.margin as f64,
        |b, v| b.margin = v as u32));
    placement.add_row(&bar_spin(ctx, i, "Shorten at both ends", "Pixels", (0.0, 2000.0, 10.0), 0, |b| b.length_padding as f64,
        |b, v| b.length_padding = v as u32));
    placement.add_row(&bar_switch(ctx, i, "Reserve space", "Windows stay out from under the bar", |b| b.exclusive, |b, v| b.exclusive = v));
    const LAYERS: [LayerChoice; 2] = [LayerChoice::Top, LayerChoice::Overlay];
    placement.add_row(&bar_combo(ctx, i, "Layer", &["Normal", "Above fullscreen windows"], &LAYERS, |b| b.layer, |b, v| b.layer = v));
    g.add(&placement);

    // Look
    let look = expander("Look", "Background, corners, borders, pills and scale");
    look.add_row(&bar_spin(ctx, i, "Background opacity", "Lower shows more blur", (0.0, 1.0, 0.05), 2, |b| b.opacity as f64,
        |b, v| b.opacity = v as f32));
    look.add_row(&bar_switch(ctx, i, "No background", "Only widgets are drawn", |b| b.no_background, |b, v| b.no_background = v));
    look.add_row(&bar_switch(ctx, i, "Square corners", "", |b| b.square_corners, |b, v| b.square_corners = v));
    const WSTYLES: [WidgetStyle; 2] = [WidgetStyle::Plain, WidgetStyle::Pills];
    look.add_row(&bar_combo(ctx, i, "Widget style", &["Plain", "Pills"], &WSTYLES, |b| b.widget_style, |b, v| b.widget_style = v));
    look.add_row(&bar_spin(ctx, i, "Pill opacity", "Pills style", (0.0, 1.0, 0.05), 2, |b| b.widget_opacity as f64,
        |b, v| b.widget_opacity = v as f32));
    look.add_row(&bar_spin(ctx, i, "Spacing between widgets", "Pixels", (0.0, 40.0, 1.0), 0, |b| b.spacing as f64,
        |b, v| b.spacing = v as u32));
    look.add_row(&bar_spin(ctx, i, "Padding at the ends", "Pixels", (0.0, 40.0, 1.0), 0, |b| b.padding as f64, |b, v| b.padding = v as u32));
    look.add_row(&bar_spin(ctx, i, "Padding inside widgets", "Pixels", (0.0, 40.0, 1.0), 0, |b| b.widget_padding as f64,
        |b, v| b.widget_padding = v as u32));
    look.add_row(&bar_switch(ctx, i, "Border", "", |b| b.border, |b, v| b.border = v));
    look.add_row(&bar_spin(ctx, i, "Border width", "Pixels", (1.0, 8.0, 1.0), 0, |b| b.border_width as f64,
        |b, v| b.border_width = v as u32));
    look.add_row(&bar_spin(ctx, i, "Border opacity", "", (0.0, 1.0, 0.05), 2, |b| b.border_opacity as f64,
        |b, v| b.border_opacity = v as f32));
    let border_color = adw::EntryRow::builder()
        .title("Border colour (outline, primary, … or #hex)")
        .text(ctx.get(|c| with_bar(c, i, |b| b.border_color.clone())))
        .build();
    {
        let ctx = ctx.clone();
        border_color.connect_changed(move |r| {
            let v = r.text().to_string();
            edit_bar(&ctx, i, |b| b.border_color = v);
        });
    }
    look.add_row(&border_color);
    look.add_row(&bar_spin(ctx, i, "Font scale", "", (0.5, 3.0, 0.05), 2, |b| b.font_scale as f64, |b, v| b.font_scale = v as f32));
    look.add_row(&bar_spin(ctx, i, "Icon scale", "", (0.5, 3.0, 0.05), 2, |b| b.icon_scale as f64, |b, v| b.icon_scale = v as f32));
    g.add(&look);

    // Behaviour
    let behaviour = expander("Behaviour", "Auto-hide and scrolling");
    behaviour.add_row(&bar_switch(ctx, i, "Auto-hide", "Slide away until the pointer touches the edge", |b| b.auto_hide,
        |b, v| b.auto_hide = v));
    behaviour.add_row(&bar_spin(ctx, i, "Hide delay", "Milliseconds", (0.0, 5000.0, 50.0), 0, |b| b.auto_hide_delay_ms as f64,
        |b, v| b.auto_hide_delay_ms = v as u32));
    behaviour.add_row(&bar_switch(ctx, i, "Scroll to switch workspaces", "Anywhere on the bar", |b| b.scroll_workspaces,
        |b, v| b.scroll_workspaces = v));
    g.add(&behaviour);

    // Widgets
    let widgets = expander("Widgets", "What the bar shows, in three sections");
    let vertical = ctx.get(|c| with_bar(c, i, |b| b.edge.is_vertical()));
    let (start, end) = if vertical { ("Top", "Bottom") } else { ("Left", "Right") };
    widgets.add_row(&section_row(ctx, i, Section::Start, start));
    widgets.add_row(&section_row(ctx, i, Section::Center, "Centre"));
    widgets.add_row(&section_row(ctx, i, Section::End, end));
    g.add(&widgets);
    g
}

fn expander(title: &str, subtitle: &str) -> adw::ExpanderRow {
    adw::ExpanderRow::builder().title(title).subtitle(subtitle).build()
}

#[derive(Clone, Copy)]
enum Section {
    Start,
    Center,
    End,
}

fn section(b: &mut Bar, s: Section) -> &mut Vec<WidgetKind> {
    match s {
        Section::Start => &mut b.start,
        Section::Center => &mut b.center,
        Section::End => &mut b.end,
    }
}

/// A row showing the widgets of one section as wrapping removable chips, plus an "add" menu.
fn section_row(ctx: &Ctx, i: usize, s: Section, title: &str) -> adw::PreferencesRow {
    let row = adw::PreferencesRow::builder().activatable(false).focusable(false).build();
    let outer = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    let header = gtk::Box::builder().spacing(8).build();
    header.append(&gtk::Label::builder().label(title).xalign(0.0).hexpand(true).build());

    let chips = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .activate_on_single_click(false)
        .homogeneous(false)
        .min_children_per_line(1)
        .max_children_per_line(20)
        .column_spacing(6)
        .row_spacing(6)
        .build();

    let add = gtk::MenuButton::builder().icon_name("list-add-symbolic").valign(gtk::Align::Center).tooltip_text("Add a widget").build();
    add.add_css_class("flat");
    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let popover = gtk::Popover::builder().child(&list).build();
    add.set_popover(Some(&popover));
    header.append(&add);
    outer.append(&header);
    outer.append(&chips);
    row.set_child(Some(&outer));

    fill_chips(ctx, i, s, &chips);

    for (kind, label) in WidgetKind::AVAILABLE {
        let text = gtk::Label::builder().label(label).xalign(0.0).build();
        let item = gtk::Button::builder().child(&text).build();
        item.add_css_class("flat");
        let ctx = ctx.clone();
        let chips = chips.clone();
        let popover = popover.clone();
        item.connect_clicked(move |_| {
            edit_bar(&ctx, i, |b| section(b, s).push(kind.clone()));
            popover.popdown();
            fill_chips(&ctx, i, s, &chips);
        });
        list.append(&item);
    }
    row
}

/// (Re)build the chips of one section from the config.
fn fill_chips(ctx: &Ctx, i: usize, s: Section, chips: &gtk::FlowBox) {
    chips.remove_all();
    let kinds = ctx.get(|c| {
        c.bars
            .get(i)
            .map(|b| match s {
                Section::Start => b.start.clone(),
                Section::Center => b.center.clone(),
                Section::End => b.end.clone(),
            })
            .unwrap_or_default()
    });
    let append_child = |w: &gtk::Widget| {
        let child = gtk::FlowBoxChild::builder().focusable(false).child(w).build();
        chips.insert(&child, -1);
    };
    if kinds.is_empty() {
        let empty = gtk::Label::builder().label("empty").css_classes(["dim-label"]).halign(gtk::Align::Start).build();
        append_child(empty.upcast_ref());
    }
    for (pos, kind) in kinds.iter().enumerate() {
        let label = WidgetKind::AVAILABLE.iter().find(|(k, _)| k == kind).map(|(_, n)| *n).unwrap_or("Unknown");
        let chip = gtk::Button::builder()
            .label(format!("{label}  ✕"))
            .tooltip_text("Remove")
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Center)
            .build();
        chip.add_css_class("pill");
        chip.add_css_class("small");
        let ctx = ctx.clone();
        let chips2 = chips.clone();
        chip.connect_clicked(move |_| {
            edit_bar(&ctx, i, |b| {
                let list = section(b, s);
                if pos < list.len() {
                    list.remove(pos);
                }
            });
            fill_chips(&ctx, i, s, &chips2);
        });
        append_child(chip.upcast_ref());
    }
}
