//! Primary network connection (NetworkManager). Left-click opens the Network flyout
//! (animated signal radar / wired link hero, status pills, Wi-Fi toggle, nearby networks,
//! network settings); right-click opens network settings.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{cairo, gio, glib};
use gtk4::prelude::*;

use crate::services::network::{self, Kind, Status};

use super::{BarContext, Widget};

pub struct Network {
    button: gtk::Button,
}

impl Network {
    pub fn new(ctx: &BarContext) -> Self {
        let options = ctx.config.widgets.network.clone();
        let image = gtk::Image::new();
        image.set_pixel_size(ctx.icon_size(16.0));
        let label = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(16)
            .visible(false)
            .build();
        let content = gtk::Box::builder().orientation(ctx.orientation()).spacing(4).build();
        content.append(&image);
        content.append(&label);
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["bar-button", "network-widget"])
            .focusable(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .visible(false)
            .build();

        {
            let flyout = Rc::downgrade(ctx.flyout);
            let monitor = ctx.monitor.clone();
            let edge = ctx.bar.edge;
            let section = ctx.section;
            let cmd = options.click_command.clone();
            button.connect_clicked(move |btn| {
                let Some(flyout) = flyout.upgrade() else { return };
                flyout.toggle_anchored("network", &monitor, edge, section, Some(btn.upcast_ref()), |host| {
                    build_flyout(host, &cmd)
                });
            });
        }

        let right = gtk::GestureClick::builder().button(3).build();
        let command = options.click_command.clone();
        right.connect_released(move |_, _, _, _| open_network_settings(&command));
        button.add_controller(right);

        let show_name = options.show_name && !ctx.vertical;
        let weak = button.downgrade();
        network::get().subscribe(move |n| {
            let Some(button) = weak.upgrade() else { return false };
            button.set_visible(n.available);
            image.set_from_gicon(&gio::ThemedIcon::from_names(&n.icon_names()));
            let named = matches!(n.kind, Kind::Wifi | Kind::Vpn | Kind::Other) && n.status != Status::Offline;
            label.set_label(&n.name);
            label.set_visible(show_name && named && !n.name.is_empty());
            button.set_tooltip_text(Some(&format!("{}\nClick: details · Right-click: network settings", n.describe())));
            if n.status == Status::Online {
                button.remove_css_class("offline");
            } else {
                button.add_css_class("offline");
            }
            true
        });
        Self { button }
    }
}

impl Widget for Network {
    fn root(&self) -> gtk::Widget {
        self.button.clone().upcast()
    }
}

#[derive(Clone, Copy)]
struct NetAnim {
    kind: Kind,
    status: Status,
    wifi_enabled: bool,
    strength: f64,
    phase: f64,
}

fn build_flyout(host: &Rc<crate::flyout::FlyoutHost>, click_cmd: &str) -> gtk::Widget {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .width_request(336)
        .css_classes(["flyout-network"])
        .build();

    let wifi_switch = gtk::Switch::builder().valign(gtk::Align::Center).tooltip_text("Wi-Fi").build();
    let (header, icon, _, subtitle) = crate::flyout::header(
        "network-wireless-symbolic",
        "Network",
        Some("Checking…"),
        Some(&wifi_switch.clone().upcast()),
    );
    root.append(&header);

    // ---- Animated Signal Radar / Connection Hero Card ----
    let card = crate::flyout::card();
    let anim = Rc::new(RefCell::new(NetAnim {
        kind: Kind::Wifi,
        status: Status::Offline,
        wifi_enabled: true,
        strength: 0.0,
        phase: 0.0,
    }));

    let hero_row = gtk::Box::builder().spacing(12).valign(gtk::Align::Center).build();
    let canvas = gtk::DrawingArea::builder()
        .content_width(82)
        .content_height(66)
        .valign(gtk::Align::Center)
        .build();
    {
        let anim = anim.clone();
        canvas.set_draw_func(move |area, cr, w, h| {
            let st = *anim.borrow();
            let c = area.color();
            draw_network_hero(cr, f64::from(w), f64::from(h), st, (c.red(), c.green(), c.blue()));
        });
    }

    let info_col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    let conn_name = gtk::Label::builder()
        .label("Checking…")
        .css_classes(["flyout-title"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let status = gtk::Label::builder()
        .css_classes(["flyout-muted"])
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let pills = gtk::Box::builder().spacing(6).margin_top(2).build();
    info_col.append(&conn_name);
    info_col.append(&status);
    info_col.append(&pills);

    hero_row.append(&canvas);
    hero_row.append(&info_col);
    card.append(&hero_row);

    let signal_bar = gtk::ProgressBar::builder().css_classes(["flyout-bar"]).visible(false).build();
    card.append(&signal_bar);
    root.append(&card);
    root.append(&super::wifi_list::card());

    // 30 FPS gentle signal pulse — auto-stops on unmap.
    let anim_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let anim = anim.clone();
        let canvas_w = canvas.downgrade();
        let timer_slot = anim_timer.clone();
        canvas.connect_map(move |_| {
            if timer_slot.borrow().is_some() {
                return;
            }
            let anim = anim.clone();
            let canvas_w = canvas_w.clone();
            let id = glib::timeout_add_local(Duration::from_millis(33), move || {
                let Some(area) = canvas_w.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if !area.is_mapped() {
                    return glib::ControlFlow::Continue;
                }
                anim.borrow_mut().phase += 0.065;
                area.queue_draw();
                glib::ControlFlow::Continue
            });
            *timer_slot.borrow_mut() = Some(id);
        });
    }
    {
        let timer_slot = anim_timer.clone();
        canvas.connect_unmap(move |_| {
            if let Some(id) = timer_slot.borrow_mut().take() {
                id.remove();
            }
        });
    }

    let syncing = Rc::new(Cell::new(false));
    {
        let syncing = syncing.clone();
        wifi_switch.connect_active_notify(move |sw| {
            if !syncing.get() {
                network::get().set_wifi_enabled(sw.is_active());
            }
        });
    }

    let weak = root.downgrade();
    let anim_sub = anim.clone();
    let canvas_sub = canvas.downgrade();
    network::get().subscribe(move |n| {
        if weak.upgrade().is_none() {
            return false;
        }
        icon.set_from_gicon(&gio::ThemedIcon::from_names(&n.icon_names()));
        subtitle.set_text(if n.wifi_enabled { "Wi-Fi on" } else { "Wi-Fi off" });
        subtitle.set_visible(true);

        let headline = match n.status {
            Status::Offline => if n.wifi_enabled { "Disconnected" } else { "Wi-Fi off" }.to_owned(),
            Status::Connecting => if n.name.is_empty() { "Connecting…".to_owned() } else { format!("Connecting to {}…", n.name) },
            Status::Online | Status::Limited => match n.kind {
                Kind::Wired => if n.name.is_empty() { "Wired Ethernet".to_owned() } else { n.name.clone() },
                Kind::Wifi => if n.name.is_empty() { "Wi-Fi connected".to_owned() } else { n.name.clone() },
                Kind::Vpn => if n.name.is_empty() { "VPN active".to_owned() } else { n.name.clone() },
                Kind::Other | Kind::None => if n.name.is_empty() { "Connected".to_owned() } else { n.name.clone() },
            },
        };
        conn_name.set_text(&headline);
        status.set_text(&n.describe());

        while let Some(c) = pills.first_child() {
            pills.remove(&c);
        }
        let kind_label = match n.kind {
            Kind::Wifi => "Wi-Fi",
            Kind::Wired => "Ethernet",
            Kind::Vpn => "VPN",
            Kind::Other => "Link",
            Kind::None => "Offline",
        };
        pills.append(&gtk::Label::builder().label(kind_label).css_classes(["flyout-stat-pill"]).build());
        if n.kind == Kind::Wifi && matches!(n.status, Status::Online | Status::Limited) {
            pills.append(
                &gtk::Label::builder()
                    .label(format!("{}% signal", n.strength))
                    .css_classes(["flyout-stat-pill"])
                    .build(),
            );
        }
        if n.status == Status::Limited {
            pills.append(&gtk::Label::builder().label("Limited").css_classes(["flyout-stat-pill"]).build());
        } else if n.status == Status::Online && n.kind != Kind::Wifi {
            pills.append(&gtk::Label::builder().label("Online").css_classes(["flyout-stat-pill"]).build());
        } else if n.status == Status::Connecting {
            pills.append(&gtk::Label::builder().label("Connecting").css_classes(["flyout-stat-pill"]).build());
        }

        syncing.set(true);
        wifi_switch.set_active(n.wifi_enabled);
        syncing.set(false);
        if n.kind == Kind::Wifi && n.status == Status::Online {
            signal_bar.set_fraction(f64::from(n.strength) / 100.0);
            signal_bar.set_visible(true);
        } else {
            signal_bar.set_visible(false);
        }

        {
            let mut st = anim_sub.borrow_mut();
            st.kind = n.kind;
            st.status = n.status;
            st.wifi_enabled = n.wifi_enabled;
            st.strength = f64::from(n.strength);
        }
        if let Some(area) = canvas_sub.upgrade() {
            area.queue_draw();
        }
        true
    });

    {
        let cmd = click_cmd.to_owned();
        let host = Rc::downgrade(host);
        root.append(&crate::flyout::footer_action("Network settings…", "preferences-system-symbolic", move || {
            open_network_settings(&cmd);
            if let Some(h) = host.upgrade() {
                h.close();
            }
        }));
    }

    root.upcast()
}

fn open_network_settings(click_cmd: &str) {
    let trimmed = click_cmd.trim();
    if !trimmed.is_empty()
        && let Some(prog) = trimmed.split_whitespace().next()
        && command_exists(prog)
    {
        crate::services::run_command(trimmed);
        return;
    }
    crate::spawn_settings(Some("network"));
}

fn command_exists(program: &str) -> bool {
    let p = std::path::Path::new(program);
    if p.components().count() > 1 {
        return p.is_file();
    }
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| dir.join(program).is_file())
    })
}

fn draw_network_hero(cr: &cairo::Context, w: f64, h: f64, st: NetAnim, fg: (f32, f32, f32)) {
    let (fr, fg_c, fb) = (f64::from(fg.0), f64::from(fg.1), f64::from(fg.2));
    let pal = crate::style::active_palette();
    let (ar, ag, ab) = if st.status == Status::Limited {
        pal.tertiary
    } else {
        pal.primary
    };
    let cx = w * 0.5;
    let cy = h * 0.5;

    if st.kind == Kind::Wired && st.status == Status::Online {
        // Animated wired link pulse between two endpoint nodes
        let left_x = 14.0;
        let right_x = w - 14.0;
        cr.set_line_cap(cairo::LineCap::Round);
        cr.move_to(left_x, cy);
        cr.line_to(right_x, cy);
        cr.set_source_rgba(fr, fg_c, fb, 0.22);
        cr.set_line_width(3.0);
        let _ = cr.stroke();

        // Traveling link packet glow
        let t = (st.phase * 0.35).fract();
        let px = left_x + (right_x - left_x) * t;
        cr.arc(px, cy, 4.5, 0.0, 2.0 * PI);
        cr.set_source_rgba(ar, ag, ab, 0.90);
        let _ = cr.fill();

        for nx in [left_x, right_x] {
            cr.arc(nx, cy, 7.0, 0.0, 2.0 * PI);
            cr.set_source_rgba(ar, ag, ab, 0.25);
            let _ = cr.fill();
            cr.arc(nx, cy, 4.0, 0.0, 2.0 * PI);
            cr.set_source_rgba(ar, ag, ab, 0.95);
            let _ = cr.fill();
        }
        return;
    }

    // Wi-Fi concentric radar arcs
    let base_y = h - 12.0;
    cr.set_line_cap(cairo::LineCap::Round);
    let start_a = -0.76 * PI;
    let end_a = -0.24 * PI;
    let strength_norm = (st.strength / 100.0).clamp(0.0, 1.0);

    // Expanding soft pulse ring when online or connecting
    if st.wifi_enabled && st.status != Status::Offline {
        let p = (st.phase * 0.28).fract();
        let rad = 8.0 + p * 34.0;
        let alpha = (1.0 - p) * 0.35;
        cr.arc(cx, base_y, rad, start_a, end_a);
        cr.set_source_rgba(ar, ag, ab, alpha);
        cr.set_line_width(2.0);
        let _ = cr.stroke();
    }

    for i in 0..3 {
        let rad = 14.0 + f64::from(i) * 11.0;
        let threshold = f64::from(i) * 0.33 + 0.05;
        let lit = st.wifi_enabled
            && match st.status {
                Status::Online | Status::Limited => strength_norm >= threshold,
                Status::Connecting => ((st.phase * 1.4).floor() as i32).rem_euclid(3) >= i,
                Status::Offline => false,
            };
        cr.arc(cx, base_y, rad, start_a, end_a);
        if lit {
            let breathe = 0.78 + 0.22 * (st.phase - f64::from(i) * 0.7).sin();
            cr.set_source_rgba(ar, ag, ab, breathe);
        } else {
            cr.set_source_rgba(fr, fg_c, fb, 0.16);
        }
        cr.set_line_width(3.2);
        let _ = cr.stroke();
    }

    // Emitter dot
    cr.arc(cx, base_y, 4.0, 0.0, 2.0 * PI);
    if st.wifi_enabled && st.status == Status::Online {
        cr.set_source_rgba(ar, ag, ab, 0.96);
    } else {
        cr.set_source_rgba(fr, fg_c, fb, 0.35);
    }
    let _ = cr.fill();

    // Diagonal slash when Wi-Fi is off
    if !st.wifi_enabled {
        let (ur, ug, ub) = pal.urgent;
        cr.set_source_rgba(ur, ug, ub, 0.88);
        cr.set_line_width(2.4);
        cr.move_to(cx - 18.0, base_y - 32.0);
        cr.line_to(cx + 18.0, base_y + 2.0);
        let _ = cr.stroke();
    }
}
