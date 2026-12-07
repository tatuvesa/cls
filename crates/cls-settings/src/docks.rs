//! The Dock page: one group per dock with every dock option, a pinned-apps editor, and a
//! way to add docks.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use cls_config::{
    Config, Dock, DockHide, DockIndicator, DockMiddleClick, Edge, LayerChoice, WindowScope, desktop_id, valid_name,
};
use gtk4 as gtk;
use gtk4::gio;

use crate::Ctx;
use crate::rows::{button_row, group, index_of};

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    let count = ctx.get(|c| c.docks.len());
    if count == 0 {
        p.add(&group(
            "No dock yet",
            Some("Add one below, or pick the “Dock + top bar” layout on the Bars page."),
        ));
    }
    for index in 0..count {
        p.add(&dock_group(ctx, index));
    }

    let g = group("Add a dock", Some("Starts with your browser, file manager and terminal pinned."));
    let edge = adw::ComboRow::builder()
        .title("Screen edge")
        .model(&gtk::StringList::new(&["Top", "Bottom", "Left", "Right"]))
        .selected(1)
        .build();
    g.add(&edge);
    let ctx2 = ctx.clone();
    g.add(&button_row("New dock", "Intellihide, icons 44 px, magnify on hover", "Add", move || {
        let e = Edge::ALL[edge.selected() as usize];
        ctx2.edit(|c| {
            let name = std::iter::once("dock".to_owned())
                .chain((2..).map(|n| format!("dock{n}")))
                .find(|n| !c.docks.iter().any(|d| &d.name == n))
                .unwrap();
            let mut dock = Dock::new(&name, e);
            dock.pinned = default_pins();
            c.docks.push(dock);
        });
        ctx2.reload_ui();
    }));
    p.add(&g);
    p
}

/// Browser, file manager and terminal, as far as they can be found.
pub fn default_pins() -> Vec<String> {
    let mut pins = Vec::new();
    for app in [
        gio::AppInfo::default_for_uri_scheme("https"),
        gio::AppInfo::default_for_type("inode/directory", false),
        terminal_app(),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(id) = app.id().map(|id| id.to_string()) {
            if !pins.contains(&id) {
                pins.push(id);
            }
        }
    }
    pins
}

/// The first installed terminal emulator (desktop category `TerminalEmulator`).
fn terminal_app() -> Option<gio::AppInfo> {
    gio::AppInfo::all().into_iter().find(|a| {
        a.should_show()
            && a.downcast_ref::<gio_unix::DesktopAppInfo>()
                .and_then(|d| d.categories())
                .is_some_and(|c| c.split(';').any(|c| c == "TerminalEmulator"))
    })
}

/// Fill empty pin lists (after a layout preset added a dock).
pub fn fill_default_pins(config: &mut Config) {
    let mut defaults = None;
    for dock in config.docks.iter_mut().filter(|d| d.pinned.is_empty()) {
        dock.pinned = defaults.get_or_insert_with(default_pins).clone();
    }
}

fn with_dock<T: Default>(c: &Config, index: usize, f: impl FnOnce(&Dock) -> T) -> T {
    c.docks.get(index).map(f).unwrap_or_default()
}

fn edit_dock(ctx: &Ctx, index: usize, f: impl FnOnce(&mut Dock)) {
    ctx.edit(|c| {
        if let Some(d) = c.docks.get_mut(index) {
            f(d)
        }
    });
}

fn dock_switch(ctx: &Ctx, i: usize, title: &str, subtitle: &str, get: fn(&Dock) -> bool, set: fn(&mut Dock, bool)) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(ctx.get(|c| with_dock(c, i, get))).build();
    let ctx = ctx.clone();
    row.connect_active_notify(move |r| {
        let v = r.is_active();
        edit_dock(&ctx, i, |d| set(d, v));
    });
    row
}

#[allow(clippy::too_many_arguments)]
fn dock_spin(
    ctx: &Ctx,
    i: usize,
    title: &str,
    subtitle: &str,
    range: (f64, f64, f64),
    digits: u32,
    get: fn(&Dock) -> f64,
    set: fn(&mut Dock, f64),
) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(range.0, range.1, range.2);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row.set_digits(digits);
    row.set_value(ctx.get(|c| with_dock(c, i, get)));
    let ctx = ctx.clone();
    row.connect_value_notify(move |r| {
        let v = r.value();
        edit_dock(&ctx, i, |d| set(d, v));
    });
    row
}

#[allow(clippy::too_many_arguments)]
fn dock_combo<T: PartialEq + Copy + 'static>(
    ctx: &Ctx,
    i: usize,
    title: &str,
    subtitle: &str,
    labels: &[&str],
    values: &'static [T],
    get: fn(&Dock) -> T,
    set: fn(&mut Dock, T),
) -> adw::ComboRow {
    let selected = ctx.get(|c| c.docks.get(i).map(|d| index_of(values, &get(d))).unwrap_or(0));
    let row = adw::ComboRow::builder()
        .title(title)
        .subtitle(subtitle)
        .model(&gtk::StringList::new(labels))
        .selected(selected as u32)
        .build();
    let ctx = ctx.clone();
    row.connect_selected_notify(move |r| {
        if let Some(v) = values.get(r.selected() as usize).copied() {
            edit_dock(&ctx, i, |d| set(d, v));
        }
    });
    row
}

fn expander(title: &str, subtitle: &str) -> adw::ExpanderRow {
    adw::ExpanderRow::builder().title(title).subtitle(subtitle).build()
}

fn dock_group(ctx: &Ctx, i: usize) -> adw::PreferencesGroup {
    let name = ctx.get(|c| with_dock(c, i, |d| d.name.clone()));
    let g = group(&format!("Dock “{name}”"), None);

    let remove = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Remove this dock").build();
    remove.add_css_class("flat");
    {
        let ctx = ctx.clone();
        remove.connect_clicked(move |_| {
            ctx.edit(|c| {
                if i < c.docks.len() {
                    c.docks.remove(i);
                }
            });
            ctx.reload_ui();
        });
    }
    g.set_header_suffix(Some(&remove));

    // Apps first: it is what people change most.
    g.add(&pinned_editor(ctx, i));
    let apps = expander("Running apps", "Which windows get an icon, and what clicks do");
    apps.add_row(&dock_switch(ctx, i, "Show running apps", "Apps that are open but not pinned", |d| d.show_running,
        |d, v| d.show_running = v));
    apps.add_row(&dock_switch(ctx, i, "One icon per app", "Off: one icon per window", |d| d.group_by_app,
        |d, v| d.group_by_app = v));
    const SCOPES: [WindowScope; 3] = [WindowScope::All, WindowScope::Monitor, WindowScope::Workspace];
    apps.add_row(&dock_combo(ctx, i, "Windows from", "", &["All workspaces", "This monitor", "This workspace"], &SCOPES,
        |d| d.running_scope, |d, v| d.running_scope = v));
    const INDICATORS: [DockIndicator; 4] = [DockIndicator::Dots, DockIndicator::Line, DockIndicator::Count, DockIndicator::None];
    apps.add_row(&dock_combo(ctx, i, "Open-window indicator", "", &["Dots (up to 3)", "Line", "Number", "None"], &INDICATORS,
        |d| d.indicator, |d, v| d.indicator = v));
    const MIDDLE: [DockMiddleClick; 3] = [DockMiddleClick::NewWindow, DockMiddleClick::Close, DockMiddleClick::None];
    apps.add_row(&dock_combo(ctx, i, "Middle click", "", &["Open a new window", "Close the last used window", "Nothing"], &MIDDLE,
        |d| d.middle_click, |d, v| d.middle_click = v));
    apps.add_row(&dock_switch(ctx, i, "Scroll to cycle windows", "Scrolling over an icon focuses the app's windows in turn",
        |d| d.scroll_cycles, |d, v| d.scroll_cycles = v));
    apps.add_row(&dock_switch(ctx, i, "App launcher button", "At the start of the dock", |d| d.launcher_button,
        |d, v| d.launcher_button = v));
    apps.add_row(&dock_switch(ctx, i, "Separator", "Between pinned and running apps", |d| d.separator, |d, v| d.separator = v));
    apps.add_row(&dock_switch(ctx, i, "Tooltips", "App name on hover", |d| d.tooltips, |d, v| d.tooltips = v));
    g.add(&apps);

    // Hiding
    let hiding = expander("Hiding", "When the dock gets out of the way");
    const HIDES: [DockHide; 3] = [DockHide::Never, DockHide::Auto, DockHide::Intellihide];
    hiding.add_row(&dock_combo(
        ctx,
        i,
        "Hide",
        "Auto-hide: until the pointer touches the screen edge. Intellihide: only while a window is \
         under the dock. The “Show or hide the dock” keybind brings it back either way.",
        &["Never", "Auto-hide", "Intellihide"],
        &HIDES,
        |d| d.hide,
        |d, v| d.hide = v,
    ));
    hiding.add_row(&dock_spin(ctx, i, "Hide delay", "Milliseconds after the pointer leaves", (0.0, 5000.0, 50.0), 0,
        |d| d.hide_delay_ms as f64, |d, v| d.hide_delay_ms = v as u32));
    hiding.add_row(&dock_switch(ctx, i, "Reserve space", "Windows stay out from under the dock (only when it never hides)",
        |d| d.exclusive, |d, v| d.exclusive = v));
    g.add(&hiding);

    // Look
    let look = expander("Look", "Icon size, spacing, background and magnification");
    look.add_row(&dock_spin(ctx, i, "Icon size", "Pixels", (16.0, 128.0, 2.0), 0, |d| d.icon_size as f64,
        |d, v| d.icon_size = v as u32));
    look.add_row(&dock_spin(ctx, i, "Spacing between icons", "Pixels", (0.0, 40.0, 1.0), 0, |d| d.spacing as f64,
        |d, v| d.spacing = v as u32));
    look.add_row(&dock_spin(ctx, i, "Padding", "Around the icons, pixels", (0.0, 40.0, 1.0), 0, |d| d.padding as f64,
        |d, v| d.padding = v as u32));
    look.add_row(&dock_spin(ctx, i, "Background opacity", "Lower shows more blur", (0.0, 1.0, 0.05), 2, |d| d.opacity as f64,
        |d, v| d.opacity = v as f32));
    look.add_row(&dock_switch(ctx, i, "Border", "", |d| d.border, |d, v| d.border = v));
    look.add_row(&dock_switch(ctx, i, "Magnify on hover", "The icon under the pointer grows", |d| d.magnify, |d, v| d.magnify = v));
    look.add_row(&dock_spin(ctx, i, "Magnification", "Times the icon size", (1.0, 2.0, 0.05), 2, |d| d.magnify_scale as f64,
        |d, v| d.magnify_scale = v as f32));
    g.add(&look);

    // Placement
    let placement = expander("Placement", "Edge, monitors and layer");
    let name_row = adw::EntryRow::builder().title("Name").text(&name).build();
    {
        let ctx = ctx.clone();
        name_row.connect_changed(move |r| {
            let v = r.text().to_string();
            let taken = ctx.get(|c| c.docks.iter().enumerate().any(|(j, d)| j != i && d.name == v));
            if valid_name(&v) && !taken {
                r.remove_css_class("error");
                edit_dock(&ctx, i, |d| d.name = v);
            } else {
                r.add_css_class("error");
            }
        });
    }
    placement.add_row(&name_row);
    placement.add_row(&dock_switch(ctx, i, "Enabled", "", |d| d.enabled, |d, v| d.enabled = v));
    const EDGES: [Edge; 4] = Edge::ALL;
    placement.add_row(&dock_combo(ctx, i, "Edge", "", &["Top", "Bottom", "Left", "Right"], &EDGES, |d| d.edge,
        |d, v| d.edge = v));
    placement.add_row(&dock_switch(ctx, i, "Center on the whole screen",
        "Keep the dock aligned with the monitor midpoint when side or top bars reserve space",
        |d| d.center_on_screen, |d, v| d.center_on_screen = v));
    let monitors = adw::EntryRow::builder()
        .title("Monitors (comma separated, empty = all)")
        .text(ctx.get(|c| with_dock(c, i, |d| d.monitors.join(", "))))
        .build();
    {
        let ctx = ctx.clone();
        monitors.connect_changed(move |r| {
            let v: Vec<String> = r.text().split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
            edit_dock(&ctx, i, |d| d.monitors = v);
        });
    }
    placement.add_row(&monitors);
    placement.add_row(&dock_spin(ctx, i, "Gap to screen edge", "Pixels", (0.0, 64.0, 1.0), 0, |d| d.margin as f64,
        |d, v| d.margin = v as u32));
    const LAYERS: [LayerChoice; 2] = [LayerChoice::Top, LayerChoice::Overlay];
    placement.add_row(&dock_combo(ctx, i, "Layer", "", &["Normal", "Above fullscreen windows"], &LAYERS, |d| d.layer,
        |d, v| d.layer = v));
    g.add(&placement);
    g
}

/// Pinned apps in order, with move up / move down / remove, and an app picker to add more.
/// Pins can also be changed from the dock itself (drag, right-click).
fn pinned_editor(ctx: &Ctx, i: usize) -> adw::ExpanderRow {
    let row = expander("Pinned apps", "Drag icons in the dock to reorder, or use the arrows here");
    row.set_expanded(true);
    let rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();

    let add = gtk::MenuButton::builder()
        .icon_name("list-add-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text("Pin an app")
        .css_classes(["flat"])
        .build();
    row.add_suffix(&add);
    {
        // Built when first opened: listing every app costs a moment and some memory.
        let ctx = ctx.clone();
        let row2 = row.clone();
        let rows = rows.clone();
        add.set_create_popup_func(move |button| {
            if button.popover().is_none() {
                let (ctx, row, rows) = (ctx.clone(), row2.clone(), rows.clone());
                button.set_popover(Some(&app_picker(move |id| {
                    edit_dock(&ctx, i, |d| {
                        if !d.is_pinned(&id) {
                            d.pinned.push(id.clone());
                        }
                    });
                    fill_pins(&ctx, i, &row, &rows);
                })));
            }
        });
    }
    fill_pins(ctx, i, &row, &rows);
    row
}

fn fill_pins(ctx: &Ctx, i: usize, expander: &adw::ExpanderRow, rows: &Rc<RefCell<Vec<gtk::Widget>>>) {
    for old in rows.borrow_mut().drain(..) {
        expander.remove(&old);
    }
    let pinned = ctx.get(|c| with_dock(c, i, |d| d.pinned.clone()));
    let apps: Vec<gio::AppInfo> = gio::AppInfo::all();
    let find = |id: &str| {
        let id = desktop_id(id);
        apps.iter().find(|a| a.id().is_some_and(|a| a == id)).cloned()
    };
    let refill = {
        let (ctx, expander, rows) = (ctx.clone(), expander.clone(), rows.clone());
        Rc::new(move || fill_pins(&ctx, i, &expander, &rows))
    };

    if pinned.is_empty() {
        let ctx2 = ctx.clone();
        let refill = refill.clone();
        let empty = button_row("Nothing pinned", "Running apps still show up", "Add browser, files, terminal", move || {
            let pins = default_pins();
            edit_dock(&ctx2, i, |d| d.pinned = pins);
            refill();
        });
        expander.add_row(&empty);
        rows.borrow_mut().push(empty.upcast());
    }
    for (pos, id) in pinned.iter().enumerate() {
        let app = find(id);
        let title = app.as_ref().map(|a| a.display_name().to_string()).unwrap_or_else(|| id.clone());
        let subtitle = if app.is_some() { desktop_id(id) } else { "Not installed".to_owned() };
        let r = adw::ActionRow::builder().title(&title).subtitle(&subtitle).build();
        let icon = app.as_ref().and_then(|a| a.icon());
        let image = match icon {
            Some(icon) => gtk::Image::from_gicon(&icon),
            None => gtk::Image::from_icon_name("application-x-executable"),
        };
        image.set_pixel_size(32);
        r.add_prefix(&image);

        let button = |icon: &str, tip: &str, enabled: bool, f: Box<dyn Fn(&mut Vec<String>)>| {
            let b = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .valign(gtk::Align::Center)
                .sensitive(enabled)
                .css_classes(["flat"])
                .build();
            let ctx = ctx.clone();
            let refill = refill.clone();
            b.connect_clicked(move |_| {
                edit_dock(&ctx, i, |d| f(&mut d.pinned));
                refill();
            });
            r.add_suffix(&b);
        };
        let last = pinned.len() - 1;
        button("go-up-symbolic", "Move up", pos > 0, Box::new(move |p| {
            if pos > 0 && pos < p.len() {
                p.swap(pos, pos - 1)
            }
        }));
        button("go-down-symbolic", "Move down", pos < last, Box::new(move |p| {
            if pos + 1 < p.len() {
                p.swap(pos, pos + 1)
            }
        }));
        button("user-trash-symbolic", "Unpin", true, Box::new(move |p| {
            if pos < p.len() {
                p.remove(pos);
            }
        }));
        expander.add_row(&r);
        rows.borrow_mut().push(r.upcast());
    }
}

/// A searchable list of installed apps; `pick` gets the chosen desktop id.
pub(crate) fn app_picker(pick: impl Fn(String) + 'static) -> gtk::Popover {
    let search = gtk::SearchEntry::builder().placeholder_text("Search apps").build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let mut apps: Vec<gio::AppInfo> = gio::AppInfo::all().into_iter().filter(|a| a.should_show()).collect();
    apps.sort_by_key(|a| a.display_name().to_lowercase());
    let names: Rc<RefCell<Vec<String>>> = Rc::default();
    for app in &apps {
        let Some(id) = app.id().map(|s| s.to_string()) else { continue };
        let row = adw::ActionRow::builder().title(app.display_name().as_str()).subtitle(&id).activatable(true).build();
        let image = match app.icon() {
            Some(icon) => gtk::Image::from_gicon(&icon),
            None => gtk::Image::from_icon_name("application-x-executable"),
        };
        image.set_pixel_size(24);
        row.add_prefix(&image);
        names.borrow_mut().push(format!("{} {}", app.display_name(), id).to_lowercase());
        list.append(&row);
    }
    {
        let names = names.clone();
        let search2 = search.clone();
        list.set_filter_func(move |row| {
            let query = search2.text().to_lowercase();
            query.is_empty() || names.borrow().get(row.index() as usize).is_some_and(|n| n.contains(query.trim()))
        });
    }
    {
        let list = list.clone();
        search.connect_search_changed(move |_| list.invalidate_filter());
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(360)
        // With the horizontal policy at Never GTK ignores min_content_width.
        .width_request(300)
        .build();
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
    content.append(&search);
    content.append(&scrolled);
    let popover = gtk::Popover::builder().child(&content).build();
    let ids: Vec<String> = apps.iter().filter_map(|a| a.id().map(|s| s.to_string())).collect();
    let p = popover.downgrade();
    list.connect_row_activated(move |_, row| {
        if let Some(id) = ids.get(row.index() as usize) {
            pick(id.clone());
        }
        if let Some(p) = p.upgrade() {
            p.popdown();
        }
    });
    popover
}
