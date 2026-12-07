//! System tray icons. Click activates the app (or opens its menu if it has no click
//! action), middle-click is the app's secondary action, right-click opens its menu,
//! scrolling is passed to the app.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};

use cls_config::{Edge, TrayWidget};

use crate::services::tray::{self, Item, MenuNode, Pixmap, Status, Toggle};

use super::{BarContext, Widget};

pub struct Tray {
    root: gtk::Box,
}

struct Slot {
    button: gtk::Button,
    image: gtk::Image,
    item: Rc<RefCell<Rc<Item>>>,
}

impl Tray {
    pub fn new(ctx: &BarContext) -> Self {
        let root = gtk::Box::builder()
            .orientation(ctx.orientation())
            .spacing(2)
            .css_classes(["tray"])
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();
        let options = ctx.config.widgets.tray.clone();
        let size = ctx.icon_size(16.0);
        let menu_side = match ctx.bar.edge {
            Edge::Top => gtk::PositionType::Bottom,
            Edge::Bottom => gtk::PositionType::Top,
            Edge::Left => gtk::PositionType::Right,
            Edge::Right => gtk::PositionType::Left,
        };
        let slots: RefCell<Vec<Slot>> = RefCell::default();
        let weak = root.downgrade();
        tray::get().subscribe(move |items| {
            let Some(root) = weak.upgrade() else { return false };
            // Apps register in any order (again after every restart): sort for a stable tray.
            let mut shown: Vec<&Rc<Item>> = items.iter().filter(|i| shows(&options, i)).collect();
            shown.sort_by_cached_key(|i| (i.id.to_lowercase(), i.key.clone()));
            let mut slots = slots.borrow_mut();
            // Gone (or now hidden) icons.
            slots.retain(|s| {
                let keep = shown.iter().any(|i| i.key == s.item.borrow().key);
                if !keep {
                    root.remove(&s.button);
                }
                keep
            });
            let mut previous: Option<gtk::Widget> = None;
            for item in shown {
                let i = match slots.iter().position(|s| s.item.borrow().key == item.key) {
                    Some(i) => i,
                    None => {
                        slots.push(slot(item, size, menu_side));
                        root.append(&slots.last().expect("just pushed").button);
                        slots.len() - 1
                    }
                };
                let s = &slots[i];
                if !Rc::ptr_eq(&s.item.borrow(), item) || s.image.paintable().is_none() && s.image.gicon().is_none() {
                    *s.item.borrow_mut() = item.clone();
                    show(s, item, size);
                }
                root.reorder_child_after(&s.button, previous.as_ref());
                previous = Some(s.button.clone().upcast());
            }
            root.set_visible(!slots.is_empty());
            true
        });
        Self { root }
    }
}

fn shows(options: &TrayWidget, item: &Item) -> bool {
    !(options.hide_passive && item.status == Status::Passive) && !options.is_hidden(&item.id, &item.title)
}

fn slot(item: &Rc<Item>, size: i32, menu_side: gtk::PositionType) -> Slot {
    let image = gtk::Image::new();
    image.set_pixel_size(size);
    let button = gtk::Button::builder()
        .child(&image)
        .css_classes(["bar-button", "tray-item"])
        .focusable(false)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    let current = Rc::new(RefCell::new(item.clone()));

    // The primary button goes through `clicked` (the button claims it); the others here.
    let c = current.clone();
    button.connect_clicked(move |button| {
        let item = c.borrow().clone();
        if item.item_is_menu && item.menu.is_some() {
            open_menu(button.upcast_ref(), &item, menu_side);
            return;
        }
        let b = button.downgrade();
        let i = item.clone();
        // Apps without a click action (most libappindicator ones) show their menu.
        tray::get().activate(&item, move || {
            if let Some(b) = b.upgrade() {
                open_menu(b.upcast_ref(), &i, menu_side);
            }
        });
    });
    let click = gtk::GestureClick::builder().button(0).build();
    let c = current.clone();
    click.connect_released(move |g, _, _, _| {
        let item = c.borrow().clone();
        let Some(button) = g.widget() else { return };
        match g.current_button() {
            2 => tray::get().secondary_activate(&item),
            3 => open_menu(&button, &item, menu_side),
            _ => {}
        }
    });
    button.add_controller(click);

    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE);
    let c = current.clone();
    scroll.connect_scroll(move |_, dx, dy| {
        let item = c.borrow().clone();
        let (delta, vertical) = if dy != 0.0 { (dy, true) } else { (dx, false) };
        // SNI expects "120 per notch, up is positive" like Qt does.
        tray::get().scroll(&item, (-delta * 120.0) as i32, vertical);
        glib::Propagation::Stop
    });
    button.add_controller(scroll);
    Slot { button, image, item: current }
}

/// Show an item's icon, tooltip and attention state.
fn show(slot: &Slot, item: &Item, size: i32) {
    let tooltip = if item.tooltip.is_empty() { item.title.clone() } else { item.tooltip.clone() };
    slot.button.set_tooltip_text(Some(tooltip.trim()).filter(|t| !t.is_empty()));
    if item.status == Status::NeedsAttention {
        slot.button.add_css_class("attention");
    } else {
        slot.button.remove_css_class("attention");
    }
    let (name, pixmaps) = item.icon();
    let image = &slot.image;
    if name.starts_with('/') {
        image.set_from_file(Some(name));
        return;
    }
    if !name.is_empty() {
        let theme = gtk::IconTheme::for_display(&image.display());
        if !item.icon_theme_path.is_empty() {
            let path = std::path::PathBuf::from(&item.icon_theme_path);
            if !theme.search_path().contains(&path) {
                theme.add_search_path(&path);
            }
        }
        if theme.has_icon(name) {
            image.set_icon_name(Some(name));
            return;
        }
    }
    // Pixels from the app; twice the size so HiDPI screens stay sharp.
    if let Some(texture) = texture(pixmaps, size * 2) {
        image.set_paintable(Some(&texture));
        return;
    }
    image.set_from_gicon(&gio::ThemedIcon::from_names(&[name, "application-x-executable-symbolic"]));
}

/// The smallest pixmap at least `want` pixels wide (or the largest one).
fn texture(pixmaps: &[Pixmap], want: i32) -> Option<gdk::Texture> {
    let best = pixmaps
        .iter()
        .filter(|p| p.width >= want)
        .min_by_key(|p| p.width)
        .or_else(|| pixmaps.iter().max_by_key(|p| p.width))?;
    let stride = best.width as usize * 4;
    let bytes = if best.argb.len() > stride * best.height as usize {
        glib::Bytes::from(&best.argb[..stride * best.height as usize])
    } else {
        best.argb.clone()
    };
    // ARGB32 in network byte order is A, R, G, B in memory.
    Some(gdk::MemoryTexture::new(best.width, best.height, gdk::MemoryFormat::A8r8g8b8, &bytes, stride).upcast())
}

/// Fetch the app's menu and pop it up under the icon.
fn open_menu(anchor: &gtk::Widget, item: &Rc<Item>, side: gtk::PositionType) {
    if item.menu.is_none() {
        return;
    }
    let anchor = anchor.downgrade();
    let item = item.clone();
    tray::get().menu_layout(&item.clone(), move |layout| {
        let (Some(anchor), Some(layout)) = (anchor.upgrade(), layout) else { return };
        if layout.children.iter().all(|c| !c.visible) {
            return;
        }
        let actions = gio::SimpleActionGroup::new();
        let menu = gio::Menu::new();
        let i = item.clone();
        let click: Rc<dyn Fn(i32)> = Rc::new(move |id| tray::get().menu_event(&i, id, "clicked"));
        fill(&menu, &layout, &actions, &click);
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_has_arrow(false);
        popover.add_css_class("cls-tray-menu");
        popover.set_position(side);
        popover.insert_action_group("tray", Some(&actions));
        popover.set_parent(&anchor);
        let i = item.clone();
        popover.connect_closed(move |p| {
            tray::get().menu_event(&i, 0, "closed");
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        tray::get().menu_event(&item, 0, "opened");
        popover.popup();
    });
}

/// Turn a dbusmenu into a GMenu. Separators start new sections; every entry gets an
/// action `tray.iID` that reports the click back to the app.
fn fill(menu: &gio::Menu, node: &MenuNode, actions: &gio::SimpleActionGroup, click: &Rc<dyn Fn(i32)>) {
    let mut section = gio::Menu::new();
    for child in node.children.iter().filter(|c| c.visible) {
        if child.separator {
            if section.n_items() > 0 {
                menu.append_section(None, &section);
                section = gio::Menu::new();
            }
            continue;
        }
        if !child.children.is_empty() {
            let sub = gio::Menu::new();
            fill(&sub, child, actions, click);
            section.append_submenu(Some(&child.label), &sub);
            continue;
        }
        let name = format!("i{}", child.id).replace('-', "m");
        let action = match child.toggle {
            Toggle::Check(on) => gio::SimpleAction::new_stateful(&name, None, &on.to_variant()),
            Toggle::Radio(on) => {
                gio::SimpleAction::new_stateful(&name, Some(glib::VariantTy::STRING), &(if on { "on" } else { "off" }).to_variant())
            }
            Toggle::None => gio::SimpleAction::new(&name, None),
        };
        action.set_enabled(child.enabled);
        let (id, click) = (child.id, click.clone());
        action.connect_activate(move |_, _| click(id));
        actions.add_action(&action);
        let entry = gio::MenuItem::new(Some(&child.label), None);
        match child.toggle {
            Toggle::Radio(_) => entry.set_action_and_target_value(Some(&format!("tray.{name}")), Some(&"on".to_variant())),
            _ => entry.set_detailed_action(&format!("tray.{name}")),
        }
        section.append_item(&entry);
    }
    if section.n_items() > 0 {
        menu.append_section(None, &section);
    }
}

impl Widget for Tray {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }
}
