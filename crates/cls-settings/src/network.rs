//! Network page: live NetworkManager control for Wi-Fi (including 802.1X Enterprise logins
//! and hidden/custom networks), Ethernet, saved connection editing (DHCP/static IPv4, DNS,
//! MAC randomization, metered mode, auto-connect priority), VPN/WireGuard import, and Hotspot.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::{gio, glib};

use crate::Ctx;
use crate::rows::{entry, group, switch};

#[derive(Debug, Clone)]
struct DeviceInfo {
    device: String,
    kind: String,
    state: String,
    connection: String,
    hwaddr: String,
    ipv4: Vec<String>,
    gateway: String,
    dns: Vec<String>,
    ipv6: Vec<String>,
}

impl DeviceInfo {
    fn is_connected(&self) -> bool {
        self.state.starts_with("100") || self.state.eq_ignore_ascii_case("connected")
    }

    fn icon_name(&self) -> &'static str {
        match self.kind.as_str() {
            "wifi" => if self.is_connected() { "network-wireless-symbolic" } else { "network-wireless-offline-symbolic" },
            "ethernet" => if self.is_connected() { "network-wired-symbolic" } else { "network-wired-disconnected-symbolic" },
            "wireguard" | "vpn" | "tun" => "network-vpn-symbolic",
            _ => "network-transmit-receive-symbolic",
        }
    }
}

#[derive(Debug, Clone)]
struct WifiAp {
    in_use: bool,
    ssid: String,
    signal: u8,
    security: String,
    freq: String,
}

impl WifiAp {
    fn is_enterprise(&self) -> bool {
        let s = self.security.to_ascii_uppercase();
        s.contains("802.1X") || s.contains("EAP")
    }

    fn is_open(&self) -> bool {
        let s = self.security.trim();
        s.is_empty() || s == "--"
    }

    fn band_label(&self) -> &'static str {
        let mhz: u32 = self.freq.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        if mhz >= 5925 {
            "6 GHz"
        } else if mhz >= 4900 {
            "5 GHz"
        } else if mhz >= 2400 {
            "2.4 GHz"
        } else {
            ""
        }
    }

    fn security_label(&self) -> String {
        if self.is_open() {
            "Open".into()
        } else if self.is_enterprise() {
            "802.1X Enterprise".into()
        } else {
            self.security.clone()
        }
    }

    fn icon_name(&self) -> &'static str {
        let secure = !self.is_open();
        match (self.signal, secure) {
            (80.., true) => "network-wireless-signal-excellent-secure-symbolic",
            (80.., false) => "network-wireless-signal-excellent-symbolic",
            (55.., true) => "network-wireless-signal-good-secure-symbolic",
            (55.., false) => "network-wireless-signal-good-symbolic",
            (30.., true) => "network-wireless-signal-ok-secure-symbolic",
            (30.., false) => "network-wireless-signal-ok-symbolic",
            (_, true) => "network-wireless-signal-weak-secure-symbolic",
            (_, false) => "network-wireless-signal-weak-symbolic",
        }
    }
}

#[derive(Debug, Clone)]
struct SavedProfile {
    name: String,
    uuid: String,
    kind: String,
    device: String,
    autoconnect: bool,
}

impl SavedProfile {
    fn is_active(&self) -> bool {
        !self.device.is_empty() && self.device != "--"
    }

    fn icon_name(&self) -> &'static str {
        match self.kind.as_str() {
            "802-11-wireless" | "wifi" => "network-wireless-symbolic",
            "802-3-ethernet" | "ethernet" => "network-wired-symbolic",
            "wireguard" | "vpn" | "tun" => "network-vpn-symbolic",
            _ => "network-transmit-receive-symbolic",
        }
    }

    fn kind_label(&self) -> &'static str {
        match self.kind.as_str() {
            "802-11-wireless" | "wifi" => "Wi-Fi",
            "802-3-ethernet" | "ethernet" => "Ethernet",
            "wireguard" => "WireGuard",
            "vpn" => "VPN",
            "bridge" => "Bridge",
            "vlan" => "VLAN",
            _ => "Network",
        }
    }
}

#[derive(Debug, Clone, Default)]
struct NetworkSnapshot {
    nm_available: bool,
    wifi_enabled: bool,
    wifi_device: Option<String>,
    devices: Vec<DeviceInfo>,
    aps: Vec<WifiAp>,
    profiles: Vec<SavedProfile>,
}

/// Run a blocking closure on a worker thread and deliver its result on the GTK main loop.
fn run_async<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    let done = RefCell::new(Some(done));
    glib::timeout_add_local(Duration::from_millis(30), move || match rx.try_recv() {
        Ok(val) => {
            if let Some(f) = done.borrow_mut().take() {
                f(val);
            }
            glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
        Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
    });
}

fn nmcli(args: &[&str]) -> Result<String, String> {
    let out = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .map_err(|e| format!("Could not run nmcli: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Err(if !stderr.is_empty() { stderr } else if !stdout.is_empty() { stdout } else { "nmcli command failed".into() })
    }
}

/// Split an `nmcli -t` colon-delimited line respecting `\:` and `\\` escapes.
pub(crate) fn split_nmcli_escaped(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                cur.push(next);
            }
        } else if c == ':' {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

fn fetch_snapshot(rescan: bool) -> NetworkSnapshot {
    let Ok(radio) = nmcli(&["radio", "wifi"]) else {
        return NetworkSnapshot::default();
    };
    let wifi_enabled = radio.trim().eq_ignore_ascii_case("enabled");

    // 1. Device details via `nmcli -t device show`
    let mut devices = Vec::new();
    let mut wifi_device = None;
    if let Ok(raw) = nmcli(&["-t", "device", "show"]) {
        for block in raw.split("\n\n") {
            let mut dev = DeviceInfo {
                device: String::new(),
                kind: String::new(),
                state: String::new(),
                connection: String::new(),
                hwaddr: String::new(),
                ipv4: Vec::new(),
                gateway: String::new(),
                dns: Vec::new(),
                ipv6: Vec::new(),
            };
            for line in block.lines() {
                let Some((k, v)) = line.split_once(':') else { continue };
                let val = v.trim().to_owned();
                if val.is_empty() || val == "--" {
                    continue;
                }
                match k {
                    "GENERAL.DEVICE" => dev.device = val,
                    "GENERAL.TYPE" => dev.kind = val,
                    "GENERAL.STATE" => dev.state = val,
                    "GENERAL.CONNECTION" => dev.connection = val,
                    "GENERAL.HWADDR" => dev.hwaddr = val,
                    "IP4.GATEWAY" => dev.gateway = val,
                    _ if k.starts_with("IP4.ADDRESS") => dev.ipv4.push(val),
                    _ if k.starts_with("IP4.DNS") => dev.dns.push(val),
                    _ if k.starts_with("IP6.ADDRESS") => dev.ipv6.push(val),
                    _ => {}
                }
            }
            if dev.device.is_empty() || matches!(dev.kind.as_str(), "loopback" | "wifi-p2p") {
                continue;
            }
            if dev.kind == "wifi" && wifi_device.is_none() {
                wifi_device = Some(dev.device.clone());
            }
            devices.push(dev);
        }
    }

    // 2. Nearby Wi-Fi access points
    let mut aps = Vec::new();
    if wifi_enabled {
        let rescan_arg = if rescan { "yes" } else { "no" };
        if let Ok(raw) = nmcli(&[
            "-t",
            "-f",
            "IN-USE,SSID,SIGNAL,SECURITY,FREQ",
            "device",
            "wifi",
            "list",
            "--rescan",
            rescan_arg,
        ]) {
            let mut best: HashMap<String, WifiAp> = HashMap::new();
            for line in raw.lines() {
                let parts = split_nmcli_escaped(line);
                if parts.len() < 5 {
                    continue;
                }
                let ssid = parts[1].trim().to_owned();
                if ssid.is_empty() {
                    continue;
                }
                let ap = WifiAp {
                    in_use: parts[0].trim() == "*",
                    ssid: ssid.clone(),
                    signal: parts[2].trim().parse().unwrap_or(0),
                    security: parts[3].trim().to_owned(),
                    freq: parts[4].trim().to_owned(),
                };
                match best.get(&ssid) {
                    Some(prev) if prev.in_use || (!ap.in_use && prev.signal >= ap.signal) => {}
                    _ => {
                        best.insert(ssid, ap);
                    }
                }
            }
            aps = best.into_values().collect();
            aps.sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.signal.cmp(&a.signal)).then(a.ssid.cmp(&b.ssid)));
        }
    }

    // 3. Saved connection profiles
    let mut profiles = Vec::new();
    if let Ok(raw) = nmcli(&["-t", "-f", "NAME,UUID,TYPE,DEVICE,AUTOCONNECT", "connection", "show"]) {
        for line in raw.lines() {
            let parts = split_nmcli_escaped(line);
            if parts.len() < 5 {
                continue;
            }
            if parts[2] == "loopback" {
                continue;
            }
            profiles.push(SavedProfile {
                name: parts[0].clone(),
                uuid: parts[1].clone(),
                kind: parts[2].clone(),
                device: parts[3].clone(),
                autoconnect: parts[4] == "yes",
            });
        }
    }
    profiles.sort_by(|a, b| b.is_active().cmp(&a.is_active()).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));

    NetworkSnapshot {
        nm_available: true,
        wifi_enabled,
        wifi_device,
        devices,
        aps,
        profiles,
    }
}

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    // ---- 1. Radios & Interfaces ----
    let iface_group = group("Interfaces and status", Some("Live NetworkManager adapters, addresses, and DNS."));
    let refresh_btn = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Refresh & scan Wi-Fi")
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .build();
    iface_group.set_header_suffix(Some(&refresh_btn));

    let wifi_switch = adw::SwitchRow::builder()
        .title("Wi-Fi")
        .subtitle("Checking NetworkManager…")
        .build();
    iface_group.add(&wifi_switch);

    let iface_rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    p.add(&iface_group);

    // ---- 2. Wi-Fi Networks ----
    let wifi_group = group(
        "Wi-Fi networks",
        Some("Connect to personal, open, hidden, or 802.1X Enterprise networks."),
    );
    let wifi_hdr_box = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
    let scan_btn = gtk::Button::builder()
        .label("Scan")
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .build();
    let hidden_btn = gtk::Button::builder()
        .label("Hidden / custom…")
        .css_classes(["suggested-action"])
        .valign(gtk::Align::Center)
        .build();
    wifi_hdr_box.append(&scan_btn);
    wifi_hdr_box.append(&hidden_btn);
    wifi_group.set_header_suffix(Some(&wifi_hdr_box));
    let wifi_rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    p.add(&wifi_group);

    // ---- 3. Saved Connections ----
    let saved_group = group(
        "Saved connections",
        Some("Manage IPv4/DNS, static IPs, 802.1X credentials, MAC randomization, and priority."),
    );
    let saved_rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    p.add(&saved_group);

    // ---- 4. VPN & Hotspot ----
    let extra_group = group("VPN and sharing", Some("Import WireGuard or OpenVPN configs, or share a Wi-Fi hotspot."));
    let import_row = adw::ActionRow::builder()
        .title("Import VPN profile")
        .subtitle("Supports WireGuard (.conf) and OpenVPN (.ovpn) files")
        .activatable(true)
        .build();
    import_row.add_prefix(&gtk::Image::from_icon_name("network-vpn-symbolic"));
    let import_btn = gtk::Button::builder().label("Import…").valign(gtk::Align::Center).build();
    import_row.add_suffix(&import_btn);
    extra_group.add(&import_row);

    let hotspot_expander = adw::ExpanderRow::builder()
        .title("Wi-Fi hotspot")
        .subtitle("Share your connection over Wi-Fi")
        .build();
    hotspot_expander.add_prefix(&gtk::Image::from_icon_name("network-wireless-hotspot-symbolic"));
    let hs_ssid = adw::EntryRow::builder().title("Hotspot name (SSID)").text("CLS-Hotspot").build();
    let hs_pass = adw::PasswordEntryRow::builder().title("Password (min 8 chars)").build();
    let hs_actions = adw::ActionRow::builder().title("Control").build();
    let hs_start = gtk::Button::builder().label("Start hotspot").css_classes(["suggested-action"]).valign(gtk::Align::Center).build();
    let hs_stop = gtk::Button::builder().label("Stop").valign(gtk::Align::Center).build();
    hs_actions.add_suffix(&hs_stop);
    hs_actions.add_suffix(&hs_start);
    hotspot_expander.add_row(&hs_ssid);
    hotspot_expander.add_row(&hs_pass);
    hotspot_expander.add_row(&hs_actions);
    extra_group.add(&hotspot_expander);
    p.add(&extra_group);

    // ---- 5. Bar Widget Options ----
    let widget_group = group("Bar widget", Some("Customize the network button in your bar."));
    widget_group.add(&switch(
        ctx,
        "Show network name in bar",
        "Display the connected Wi-Fi or VPN name next to the icon",
        |c| c.widgets.network.show_name,
        |c, v| c.widgets.network.show_name = v,
    ));
    widget_group.add(&entry(
        ctx,
        "External settings command (optional)",
        |c| c.widgets.network.click_command.clone(),
        |c, v| c.widgets.network.click_command = v,
    ));
    p.add(&widget_group);

    // Shared state & refresh callback
    let latest_snap: Rc<RefCell<NetworkSnapshot>> = Rc::default();
    let syncing_wifi = Rc::new(Cell::new(false));
    let busy = Rc::new(Cell::new(false));

    let refresh: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));
    let refresh_fn: Rc<dyn Fn(bool)> = {
        let ctx = ctx.clone();
        let iface_group = iface_group.clone();
        let wifi_group = wifi_group.clone();
        let saved_group = saved_group.clone();
        let wifi_switch = wifi_switch.clone();
        let refresh_btn = refresh_btn.clone();
        let scan_btn = scan_btn.clone();
        let iface_rows = iface_rows.clone();
        let wifi_rows = wifi_rows.clone();
        let saved_rows = saved_rows.clone();
        let latest_snap = latest_snap.clone();
        let syncing_wifi = syncing_wifi.clone();
        let busy = busy.clone();
        let refresh_slot = refresh.clone();

        Rc::new(move |rescan: bool| {
            if busy.replace(true) {
                return;
            }
            refresh_btn.set_sensitive(false);
            scan_btn.set_sensitive(false);
            if rescan {
                scan_btn.set_label("Scanning…");
            }
            let ctx = ctx.clone();
            let iface_group = iface_group.clone();
            let wifi_group = wifi_group.clone();
            let saved_group = saved_group.clone();
            let wifi_switch = wifi_switch.clone();
            let refresh_btn = refresh_btn.clone();
            let scan_btn = scan_btn.clone();
            let iface_rows = iface_rows.clone();
            let wifi_rows = wifi_rows.clone();
            let saved_rows = saved_rows.clone();
            let latest_snap = latest_snap.clone();
            let syncing_wifi = syncing_wifi.clone();
            let busy = busy.clone();
            let refresh_slot = refresh_slot.clone();

            run_async(
                move || fetch_snapshot(rescan),
                move |snap| {
                    busy.set(false);
                    refresh_btn.set_sensitive(true);
                    scan_btn.set_sensitive(true);
                    scan_btn.set_label("Scan");
                    *latest_snap.borrow_mut() = snap.clone();

                    let trigger_refresh: Rc<dyn Fn(bool)> = {
                        let slot = refresh_slot.clone();
                        Rc::new(move |r| {
                            if let Some(f) = slot.borrow().as_ref() {
                                f(r);
                            }
                        })
                    };

                    // Clear dynamic rows
                    for w in iface_rows.borrow_mut().drain(..) {
                        iface_group.remove(&w);
                    }
                    for w in wifi_rows.borrow_mut().drain(..) {
                        wifi_group.remove(&w);
                    }
                    for w in saved_rows.borrow_mut().drain(..) {
                        saved_group.remove(&w);
                    }

                    if !snap.nm_available {
                        wifi_switch.set_sensitive(false);
                        wifi_switch.set_subtitle("NetworkManager (nmcli) is not running or not installed");
                        return;
                    }

                    wifi_switch.set_sensitive(true);
                    syncing_wifi.set(true);
                    wifi_switch.set_active(snap.wifi_enabled);
                    syncing_wifi.set(false);
                    wifi_switch.set_subtitle(if snap.wifi_enabled { "Wireless radio is on" } else { "Wireless radio is off" });

                    // Populate active adapters
                    if snap.devices.is_empty() {
                        let row = adw::ActionRow::builder().title("No network adapters detected").build();
                        iface_group.add(&row);
                        iface_rows.borrow_mut().push(row.upcast());
                    } else {
                        for dev in &snap.devices {
                            let title = if dev.connection.is_empty() {
                                format!("{} ({})", dev.device, dev.kind)
                            } else {
                                format!("{} — {}", dev.connection, dev.device)
                            };
                            let mut sub_parts = Vec::new();
                            if let Some(ip) = dev.ipv4.first() {
                                sub_parts.push(ip.clone());
                            }
                            sub_parts.push(clean_state(&dev.state));
                            let exp = adw::ExpanderRow::builder()
                                .title(glib::markup_escape_text(&title))
                                .subtitle(glib::markup_escape_text(&sub_parts.join(" · ")))
                                .build();
                            exp.add_prefix(&gtk::Image::from_icon_name(dev.icon_name()));

                            if dev.is_connected() {
                                let disc = gtk::Button::builder()
                                    .label("Disconnect")
                                    .valign(gtk::Align::Center)
                                    .css_classes(["flat"])
                                    .build();
                                let dev_name = dev.device.clone();
                                let ctx_c = ctx.clone();
                                let trig = trigger_refresh.clone();
                                disc.connect_clicked(move |b| {
                                    b.set_sensitive(false);
                                    let d = dev_name.clone();
                                    let d_toast = dev_name.clone();
                                    let ctx_c = ctx_c.clone();
                                    let trig = trig.clone();
                                    run_async(
                                        move || nmcli(&["device", "disconnect", &d]),
                                        move |res| {
                                            match res {
                                                Ok(_) => ctx_c.toast(&format!("Disconnected {d_toast}")),
                                                Err(e) => ctx_c.toast(&format!("Disconnect failed: {e}")),
                                            }
                                            trig(false);
                                        },
                                    );
                                });
                                exp.add_suffix(&disc);
                            }

                            if !dev.ipv4.is_empty() {
                                exp.add_row(&copyable_info_row(&ctx, "IPv4 address", &dev.ipv4.join(", ")));
                            }
                            if !dev.gateway.is_empty() {
                                exp.add_row(&copyable_info_row(&ctx, "Gateway", &dev.gateway));
                            }
                            if !dev.dns.is_empty() {
                                exp.add_row(&copyable_info_row(&ctx, "DNS servers", &dev.dns.join(", ")));
                            }
                            if !dev.ipv6.is_empty() {
                                exp.add_row(&copyable_info_row(&ctx, "IPv6 address", &dev.ipv6[0]));
                            }
                            if !dev.hwaddr.is_empty() {
                                exp.add_row(&copyable_info_row(&ctx, "MAC address", &dev.hwaddr));
                            }

                            iface_group.add(&exp);
                            iface_rows.borrow_mut().push(exp.upcast());
                        }
                    }

                    // Populate Wi-Fi networks
                    if !snap.wifi_enabled {
                        let row = adw::ActionRow::builder()
                            .title("Wi-Fi is turned off")
                            .subtitle("Turn on Wi-Fi above to see nearby networks")
                            .build();
                        wifi_group.add(&row);
                        wifi_rows.borrow_mut().push(row.upcast());
                    } else if snap.aps.is_empty() {
                        let row = adw::ActionRow::builder()
                            .title("No Wi-Fi networks found")
                            .subtitle("Click Scan to search again, or use Hidden / custom…")
                            .build();
                        wifi_group.add(&row);
                        wifi_rows.borrow_mut().push(row.upcast());
                    } else {
                        for ap in &snap.aps {
                            let band = ap.band_label();
                            let sub = if band.is_empty() {
                                format!("{} · {}%", ap.security_label(), ap.signal)
                            } else {
                                format!("{} · {} · {}%", ap.security_label(), band, ap.signal)
                            };
                            let row = adw::ActionRow::builder()
                                .title(glib::markup_escape_text(&ap.ssid))
                                .subtitle(glib::markup_escape_text(&sub))
                                .build();
                            row.add_prefix(&gtk::Image::from_icon_name(ap.icon_name()));

                            if ap.in_use {
                                let badge = gtk::Label::builder()
                                    .label("Connected")
                                    .css_classes(["caption", "dim-label"])
                                    .valign(gtk::Align::Center)
                                    .build();
                                row.add_suffix(&badge);
                            } else {
                                let btn = gtk::Button::builder()
                                    .label("Connect")
                                    .valign(gtk::Align::Center)
                                    .build();
                                let ap_c = ap.clone();
                                let saved_uuid = snap
                                    .profiles
                                    .iter()
                                    .find(|pr| pr.name == ap.ssid && pr.kind == "802-11-wireless")
                                    .map(|pr| pr.uuid.clone());
                                let wifi_dev = snap.wifi_device.clone();
                                let ctx_c = ctx.clone();
                                let trig = trigger_refresh.clone();
                                btn.connect_clicked(move |b| {
                                    if let Some(uuid) = &saved_uuid {
                                        b.set_sensitive(false);
                                        b.set_label("Connecting…");
                                        let u = uuid.clone();
                                        let ssid = ap_c.ssid.clone();
                                        let ctx_c = ctx_c.clone();
                                        let trig = trig.clone();
                                        let b_w = b.downgrade();
                                        run_async(
                                            move || nmcli(&["connection", "up", "uuid", &u]),
                                            move |res| {
                                                if let Some(b) = b_w.upgrade() {
                                                    b.set_sensitive(true);
                                                    b.set_label("Connect");
                                                }
                                                match res {
                                                    Ok(_) => ctx_c.toast(&format!("Connected to {ssid}")),
                                                    Err(e) => ctx_c.toast(&format!("Could not connect: {e}")),
                                                }
                                                trig(false);
                                            },
                                        );
                                    } else if ap_c.is_open() {
                                        b.set_sensitive(false);
                                        b.set_label("Connecting…");
                                        let ssid = ap_c.ssid.clone();
                                        let ssid2 = ssid.clone();
                                        let ctx_c = ctx_c.clone();
                                        let trig = trig.clone();
                                        let b_w = b.downgrade();
                                        run_async(
                                            move || nmcli(&["device", "wifi", "connect", &ssid]),
                                            move |res| {
                                                if let Some(b) = b_w.upgrade() {
                                                    b.set_sensitive(true);
                                                    b.set_label("Connect");
                                                }
                                                match res {
                                                    Ok(_) => ctx_c.toast(&format!("Connected to {ssid2}")),
                                                    Err(e) => ctx_c.toast(&format!("Could not connect: {e}")),
                                                }
                                                trig(false);
                                            },
                                        );
                                    } else if ap_c.is_enterprise() {
                                        open_custom_wifi_dialog(&ctx_c, Some(&ap_c.ssid), true, false, wifi_dev.clone(), trig.clone());
                                    } else {
                                        open_psk_dialog(&ctx_c, &ap_c.ssid, trig.clone());
                                    }
                                });
                                row.add_suffix(&btn);
                            }

                            wifi_group.add(&row);
                            wifi_rows.borrow_mut().push(row.upcast());
                        }
                    }

                    // Populate saved profiles
                    if snap.profiles.is_empty() {
                        let row = adw::ActionRow::builder().title("No saved connections").build();
                        saved_group.add(&row);
                        saved_rows.borrow_mut().push(row.upcast());
                    } else {
                        for prof in &snap.profiles {
                            let status_txt = if prof.is_active() {
                                format!("{} · Connected on {}", prof.kind_label(), prof.device)
                            } else if prof.autoconnect {
                                format!("{} · Auto-connect", prof.kind_label())
                            } else {
                                format!("{} · Manual", prof.kind_label())
                            };
                            let row = adw::ActionRow::builder()
                                .title(glib::markup_escape_text(&prof.name))
                                .subtitle(glib::markup_escape_text(&status_txt))
                                .build();
                            row.add_prefix(&gtk::Image::from_icon_name(prof.icon_name()));

                            let toggle_btn = gtk::Button::builder()
                                .label(if prof.is_active() { "Disconnect" } else { "Connect" })
                                .valign(gtk::Align::Center)
                                .css_classes(["flat"])
                                .build();
                            {
                                let uuid = prof.uuid.clone();
                                let name = prof.name.clone();
                                let active = prof.is_active();
                                let ctx_c = ctx.clone();
                                let trig = trigger_refresh.clone();
                                toggle_btn.connect_clicked(move |b| {
                                    b.set_sensitive(false);
                                    let u = uuid.clone();
                                    let n = name.clone();
                                    let ctx_c = ctx_c.clone();
                                    let trig = trig.clone();
                                    run_async(
                                        move || {
                                            if active {
                                                nmcli(&["connection", "down", "uuid", &u])
                                            } else {
                                                nmcli(&["connection", "up", "uuid", &u])
                                            }
                                        },
                                        move |res| {
                                            match res {
                                                Ok(_) => ctx_c.toast(&format!(
                                                    "{} {n}",
                                                    if active { "Disconnected" } else { "Connected" }
                                                )),
                                                Err(e) => ctx_c.toast(&format!("Action failed: {e}")),
                                            }
                                            trig(false);
                                        },
                                    );
                                });
                            }

                            let edit_btn = gtk::Button::builder()
                                .icon_name("document-edit-symbolic")
                                .tooltip_text("Edit connection settings (IPv4, DNS, 802.1X, MAC)")
                                .valign(gtk::Align::Center)
                                .css_classes(["flat"])
                                .build();
                            {
                                let prof_c = prof.clone();
                                let ctx_c = ctx.clone();
                                let trig = trigger_refresh.clone();
                                edit_btn.connect_clicked(move |_| {
                                    open_edit_profile_dialog(&ctx_c, &prof_c, trig.clone());
                                });
                            }

                            let del_btn = gtk::Button::builder()
                                .icon_name("user-trash-symbolic")
                                .tooltip_text("Forget connection")
                                .valign(gtk::Align::Center)
                                .css_classes(["flat"])
                                .build();
                            {
                                let uuid = prof.uuid.clone();
                                let name = prof.name.clone();
                                let ctx_c = ctx.clone();
                                let trig = trigger_refresh.clone();
                                del_btn.connect_clicked(move |_| {
                                    confirm_forget_profile(&ctx_c, &name, &uuid, trig.clone());
                                });
                            }

                            row.add_suffix(&toggle_btn);
                            row.add_suffix(&edit_btn);
                            row.add_suffix(&del_btn);
                            saved_group.add(&row);
                            saved_rows.borrow_mut().push(row.upcast());
                        }
                    }
                },
            );
        })
    };
    *refresh.borrow_mut() = Some(refresh_fn.clone());

    // Wire top-level buttons
    {
        let r = refresh_fn.clone();
        refresh_btn.connect_clicked(move |_| r(true));
    }
    {
        let r = refresh_fn.clone();
        scan_btn.connect_clicked(move |_| r(true));
    }
    {
        let ctx_c = ctx.clone();
        let snap_ref = latest_snap.clone();
        let r = refresh_fn.clone();
        hidden_btn.connect_clicked(move |_| {
            let dev = snap_ref.borrow().wifi_device.clone();
            open_custom_wifi_dialog(&ctx_c, None, false, true, dev, r.clone());
        });
    }
    {
        let syncing = syncing_wifi.clone();
        let ctx_c = ctx.clone();
        let r = refresh_fn.clone();
        wifi_switch.connect_active_notify(move |sw| {
            if syncing.get() {
                return;
            }
            let on = sw.is_active();
            let ctx_c = ctx_c.clone();
            let r = r.clone();
            run_async(
                move || nmcli(&["radio", "wifi", if on { "on" } else { "off" }]),
                move |res| {
                    if let Err(e) = res {
                        ctx_c.toast(&format!("Wi-Fi toggle failed: {e}"));
                    }
                    r(on);
                },
            );
        });
    }

    // Import VPN profile
    {
        let ctx_c = ctx.clone();
        let r = refresh_fn.clone();
        let open_import = Rc::new(move || {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("VPN profiles (*.conf, *.ovpn)"));
            filter.add_pattern("*.conf");
            filter.add_pattern("*.ovpn");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            let dialog = gtk::FileDialog::builder()
                .title("Import WireGuard or OpenVPN profile")
                .filters(&filters)
                .build();
            let ctx_c = ctx_c.clone();
            let r = r.clone();
            dialog.open(Some(&ctx_c.window()), gio::Cancellable::NONE, move |res| {
                let Ok(file) = res else { return };
                let Some(path) = file.path() else { return };
                let is_ovpn = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("ovpn"));
                let kind = if is_ovpn { "openvpn" } else { "wireguard" };
                let ctx_c = ctx_c.clone();
                let r = r.clone();
                run_async(
                    move || {
                        let p_str = path.to_string_lossy().into_owned();
                        nmcli(&["connection", "import", "type", kind, "file", &p_str])
                    },
                    move |res| {
                        match res {
                            Ok(_) => ctx_c.toast("Imported VPN profile"),
                            Err(e) => ctx_c.toast(&format!("VPN import failed: {e}")),
                        }
                        r(false);
                    },
                );
            });
        });
        let f1 = open_import.clone();
        import_btn.connect_clicked(move |_| f1());
        let f2 = open_import.clone();
        import_row.connect_activated(move |_| f2());
    }

    // Hotspot controls
    {
        let ctx_c = ctx.clone();
        let snap_ref = latest_snap.clone();
        let ssid_row = hs_ssid.clone();
        let pass_row = hs_pass.clone();
        let r = refresh_fn.clone();
        hs_start.connect_clicked(move |_| {
            let ssid = ssid_row.text().trim().to_owned();
            let pass = pass_row.text().to_owned();
            if ssid.is_empty() {
                ctx_c.toast("Enter a hotspot name");
                return;
            }
            if pass.len() < 8 {
                ctx_c.toast("Hotspot password must be at least 8 characters");
                return;
            }
            let dev = snap_ref.borrow().wifi_device.clone();
            let ctx_c = ctx_c.clone();
            let r = r.clone();
            run_async(
                move || {
                    let mut args = vec!["device", "wifi", "hotspot"];
                    if let Some(ref d) = dev {
                        args.extend(["ifname", d.as_str()]);
                    }
                    args.extend(["ssid", &ssid, "password", &pass]);
                    nmcli(&args)
                },
                move |res| {
                    match res {
                        Ok(_) => ctx_c.toast("Wi-Fi hotspot started"),
                        Err(e) => ctx_c.toast(&format!("Hotspot failed: {e}")),
                    }
                    r(false);
                },
            );
        });
    }
    {
        let ctx_c = ctx.clone();
        let r = refresh_fn.clone();
        hs_stop.connect_clicked(move |_| {
            let ctx_c = ctx_c.clone();
            let r = r.clone();
            run_async(
                || nmcli(&["connection", "down", "Hotspot"]),
                move |res| {
                    match res {
                        Ok(_) => ctx_c.toast("Hotspot stopped"),
                        Err(e) => ctx_c.toast(&format!("Could not stop hotspot: {e}")),
                    }
                    r(false);
                },
            );
        });
    }

    // Initial load (fast cache first, no blocking)
    refresh_fn(false);
    p
}

fn clean_state(raw: &str) -> String {
    if let Some(start) = raw.find('(')
        && let Some(end) = raw.rfind(')')
        && end > start
    {
        return raw[start + 1..end].to_owned();
    }
    raw.to_owned()
}

fn copyable_info_row(ctx: &Ctx, label: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(label))
        .subtitle(glib::markup_escape_text(value))
        .subtitle_selectable(true)
        .build();
    let copy = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text(format!("Copy {label}"))
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .build();
    let val = value.to_owned();
    let lbl = label.to_owned();
    let ctx_c = ctx.clone();
    copy.connect_clicked(move |_| {
        if let Some(display) = gtk::gdk::Display::default() {
            display.clipboard().set_text(&val);
            ctx_c.toast(&format!("Copied {lbl}"));
        }
    });
    row.add_suffix(&copy);
    row
}

fn open_psk_dialog(ctx: &Ctx, ssid: &str, refresh: Rc<dyn Fn(bool)>) {
    let dialog = adw::Dialog::builder()
        .title(format!("Connect to {ssid}"))
        .content_width(400)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    let cancel = gtk::Button::builder().label("Cancel").build();
    let connect = gtk::Button::builder().label("Connect").css_classes(["suggested-action"]).build();
    header.pack_start(&cancel);
    header.pack_end(&connect);
    toolbar.add_top_bar(&header);

    let page = adw::PreferencesPage::new();
    let g = adw::PreferencesGroup::builder()
        .title("Authentication")
        .description("Enter the Wi-Fi passphrase for this network.")
        .build();
    let pass_row = adw::PasswordEntryRow::builder().title("Password").build();
    g.add(&pass_row);
    page.add(&g);
    toolbar.set_content(Some(&page));
    dialog.set_child(Some(&toolbar));

    {
        let d = dialog.clone();
        cancel.connect_clicked(move |_| {
            d.close();
        });
    }
    let submit = {
        let d = dialog.clone();
        let pass_row = pass_row.clone();
        let ssid = ssid.to_owned();
        let ctx = ctx.clone();
        let connect_btn = connect.clone();
        Rc::new(move || {
            let pass = pass_row.text().to_string();
            if pass.is_empty() {
                ctx.toast("Enter a password");
                return;
            }
            connect_btn.set_sensitive(false);
            connect_btn.set_label("Connecting…");
            let s = ssid.clone();
            let s2 = ssid.clone();
            let d = d.clone();
            let ctx = ctx.clone();
            let refresh = refresh.clone();
            let cb = connect_btn.downgrade();
            run_async(
                move || nmcli(&["device", "wifi", "connect", &s, "password", &pass]),
                move |res| {
                    if let Some(b) = cb.upgrade() {
                        b.set_sensitive(true);
                        b.set_label("Connect");
                    }
                    match res {
                        Ok(_) => {
                            ctx.toast(&format!("Connected to {s2}"));
                            d.close();
                            refresh(false);
                        }
                        Err(e) => ctx.toast(&format!("Connection failed: {e}")),
                    }
                },
            );
        })
    };
    {
        let s = submit.clone();
        connect.connect_clicked(move |_| s());
    }
    {
        let s = submit.clone();
        pass_row.connect_entry_activated(move |_| s());
    }

    dialog.present(Some(&ctx.window()));
    pass_row.grab_focus();
}

/// Full Custom / Hidden / 802.1X Enterprise Wi-Fi connection dialog.
fn open_custom_wifi_dialog(
    ctx: &Ctx,
    prefill_ssid: Option<&str>,
    enterprise_default: bool,
    hidden_default: bool,
    wifi_dev: Option<String>,
    refresh: Rc<dyn Fn(bool)>,
) {
    let dialog = adw::Dialog::builder()
        .title(if enterprise_default { "Enterprise Wi-Fi (802.1X)" } else { "Join Hidden or Custom Wi-Fi" })
        .content_width(480)
        .content_height(600)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    let cancel = gtk::Button::builder().label("Cancel").build();
    let connect = gtk::Button::builder().label("Connect").css_classes(["suggested-action"]).build();
    header.pack_start(&cancel);
    header.pack_end(&connect);
    toolbar.add_top_bar(&header);

    let page = adw::PreferencesPage::new();

    // Network basics
    let basic_g = adw::PreferencesGroup::builder().title("Network").build();
    let ssid_row = adw::EntryRow::builder().title("Network name (SSID)").text(prefill_ssid.unwrap_or("")).build();
    let hidden_row = adw::SwitchRow::builder()
        .title("Hidden network")
        .subtitle("Enable if the access point does not broadcast its SSID")
        .active(hidden_default)
        .build();
    let sec_row = adw::ComboRow::builder()
        .title("Security")
        .model(&gtk::StringList::new(&[
            "WPA2 / WPA3 Personal (Password)",
            "WPA3 Personal (SAE)",
            "WPA2 / WPA3 Enterprise (802.1X Login)",
            "Open (No security)",
        ]))
        .selected(if enterprise_default { 2 } else { 0 })
        .build();
    let auto_row = adw::SwitchRow::builder().title("Connect automatically").active(true).build();
    basic_g.add(&ssid_row);
    basic_g.add(&hidden_row);
    basic_g.add(&sec_row);
    basic_g.add(&auto_row);
    page.add(&basic_g);

    // Personal password group
    let psk_g = adw::PreferencesGroup::builder().title("Personal authentication").build();
    let psk_row = adw::PasswordEntryRow::builder().title("Password").build();
    psk_g.add(&psk_row);
    page.add(&psk_g);

    // 802.1X Enterprise credentials group
    let eap_g = adw::PreferencesGroup::builder()
        .title("802.1X Enterprise login")
        .description("Used for university (eduroam), corporate, and RADIUS Wi-Fi networks.")
        .build();
    let user_row = adw::EntryRow::builder().title("Username / Identity").build();
    let eap_pass_row = adw::PasswordEntryRow::builder().title("Password").build();
    let eap_method = adw::ComboRow::builder()
        .title("EAP method")
        .model(&gtk::StringList::new(&["PEAP", "TTLS", "PWD", "TLS"]))
        .selected(0)
        .build();
    let phase2_row = adw::ComboRow::builder()
        .title("Inner authentication (Phase 2)")
        .model(&gtk::StringList::new(&["MSCHAPv2", "PAP", "GTC", "MSCHAP"]))
        .selected(0)
        .build();
    let anon_row = adw::EntryRow::builder().title("Anonymous identity (optional)").build();
    let domain_row = adw::EntryRow::builder().title("Domain suffix match (optional)").build();
    let ca_row = adw::EntryRow::builder().title("CA certificate path (optional)").build();
    let ca_pick = gtk::Button::builder()
        .icon_name("document-open-symbolic")
        .tooltip_text("Choose CA certificate file")
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .build();
    ca_row.add_suffix(&ca_pick);
    {
        let ca_row_c = ca_row.clone();
        let win = ctx.window();
        ca_pick.connect_clicked(move |_| {
            let fd = gtk::FileDialog::builder().title("Select CA Certificate").build();
            let ca_row_c = ca_row_c.clone();
            fd.open(Some(&win), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res
                    && let Some(path) = file.path()
                {
                    ca_row_c.set_text(&path.to_string_lossy());
                }
            });
        });
    }
    eap_g.add(&user_row);
    eap_g.add(&eap_pass_row);
    eap_g.add(&eap_method);
    eap_g.add(&phase2_row);
    eap_g.add(&anon_row);
    eap_g.add(&domain_row);
    eap_g.add(&ca_row);
    page.add(&eap_g);

    // Optional IPv4 settings
    let ip_g = adw::PreferencesGroup::builder().title("IPv4 and DNS (optional)").build();
    let ip_mode = adw::ComboRow::builder()
        .title("IPv4 method")
        .model(&gtk::StringList::new(&["Automatic (DHCP)", "Manual (Static IP)"]))
        .selected(0)
        .build();
    let ip_addr = adw::EntryRow::builder().title("Address / CIDR (e.g. 192.168.1.50/24)").visible(false).build();
    let ip_gw = adw::EntryRow::builder().title("Gateway (e.g. 192.168.1.1)").visible(false).build();
    let ip_dns = adw::EntryRow::builder().title("Custom DNS (comma-separated, e.g. 1.1.1.1, 9.9.9.9)").build();
    ip_g.add(&ip_mode);
    ip_g.add(&ip_addr);
    ip_g.add(&ip_gw);
    ip_g.add(&ip_dns);
    page.add(&ip_g);

    let sync_sec = {
        let psk_g = psk_g.clone();
        let eap_g = eap_g.clone();
        move |idx: u32| {
            psk_g.set_visible(idx == 0 || idx == 1);
            eap_g.set_visible(idx == 2);
        }
    };
    sync_sec(sec_row.selected());
    sec_row.connect_selected_notify(move |r| sync_sec(r.selected()));

    {
        let ip_addr = ip_addr.clone();
        let ip_gw = ip_gw.clone();
        ip_mode.connect_selected_notify(move |r| {
            let manual = r.selected() == 1;
            ip_addr.set_visible(manual);
            ip_gw.set_visible(manual);
        });
    }

    toolbar.set_content(Some(&page));
    dialog.set_child(Some(&toolbar));

    {
        let d = dialog.clone();
        cancel.connect_clicked(move |_| {
            d.close();
        });
    }

    {
        let d = dialog.clone();
        let ctx = ctx.clone();
        let connect_btn = connect.clone();
        connect.connect_clicked(move |_| {
            let ssid = ssid_row.text().trim().to_owned();
            if ssid.is_empty() {
                ctx.toast("Enter a network name (SSID)");
                return;
            }
            let sec = sec_row.selected();
            let hidden = hidden_row.is_active();
            let autoconnect = auto_row.is_active();
            let psk = psk_row.text().to_string();
            let user = user_row.text().trim().to_owned();
            let eap_pass = eap_pass_row.text().to_string();
            let eap_m = match eap_method.selected() {
                1 => "ttls",
                2 => "pwd",
                3 => "tls",
                _ => "peap",
            };
            let phase2 = match phase2_row.selected() {
                1 => "pap",
                2 => "gtc",
                3 => "mschap",
                _ => "mschapv2",
            };
            let anon = anon_row.text().trim().to_owned();
            let domain = domain_row.text().trim().to_owned();
            let ca = ca_row.text().trim().to_owned();
            let manual_ip = ip_mode.selected() == 1;
            let addr = ip_addr.text().trim().to_owned();
            let gw = ip_gw.text().trim().to_owned();
            let dns = ip_dns.text().trim().to_owned();

            if (sec == 0 || sec == 1) && psk.is_empty() {
                ctx.toast("Enter a Wi-Fi password");
                return;
            }
            if sec == 2 && user.is_empty() {
                ctx.toast("Enter a username / identity for 802.1X");
                return;
            }
            if manual_ip && addr.is_empty() {
                ctx.toast("Enter a static IPv4 address (e.g. 192.168.1.50/24)");
                return;
            }

            connect_btn.set_sensitive(false);
            connect_btn.set_label("Connecting…");
            let dev = wifi_dev.clone();
            let ssid_toast = ssid.clone();
            let d = d.clone();
            let ctx = ctx.clone();
            let refresh = refresh.clone();
            let cb = connect_btn.downgrade();

            run_async(
                move || {
                    let mut args: Vec<String> = vec![
                        "connection".into(),
                        "add".into(),
                        "type".into(),
                        "wifi".into(),
                        "con-name".into(),
                        ssid.clone(),
                        "ssid".into(),
                        ssid.clone(),
                        "connection.autoconnect".into(),
                        if autoconnect { "yes".into() } else { "no".into() },
                    ];
                    if let Some(iface) = dev {
                        args.push("ifname".into());
                        args.push(iface);
                    }
                    if hidden {
                        args.push("wifi.hidden".into());
                        args.push("yes".into());
                    }
                    match sec {
                        0 => {
                            args.extend([
                                "wifi-sec.key-mgmt".into(),
                                "wpa-psk".into(),
                                "wifi-sec.psk".into(),
                                psk,
                            ]);
                        }
                        1 => {
                            args.extend([
                                "wifi-sec.key-mgmt".into(),
                                "sae".into(),
                                "wifi-sec.psk".into(),
                                psk,
                            ]);
                        }
                        2 => {
                            args.extend([
                                "wifi-sec.key-mgmt".into(),
                                "wpa-eap".into(),
                                "802-1x.eap".into(),
                                eap_m.into(),
                                "802-1x.identity".into(),
                                user,
                            ]);
                            if !eap_pass.is_empty() {
                                args.extend(["802-1x.password".into(), eap_pass]);
                            }
                            if eap_m == "peap" || eap_m == "ttls" {
                                args.extend(["802-1x.phase2-auth".into(), phase2.into()]);
                            }
                            if !anon.is_empty() {
                                args.extend(["802-1x.anonymous-identity".into(), anon]);
                            }
                            if !domain.is_empty() {
                                args.extend(["802-1x.domain-suffix-match".into(), domain]);
                            }
                            if !ca.is_empty() {
                                args.extend(["802-1x.ca-cert".into(), ca]);
                            }
                        }
                        _ => {}
                    }
                    if manual_ip {
                        args.extend(["ipv4.method".into(), "manual".into(), "ipv4.addresses".into(), addr]);
                        if !gw.is_empty() {
                            args.extend(["ipv4.gateway".into(), gw]);
                        }
                    }
                    if !dns.is_empty() {
                        args.extend(["ipv4.dns".into(), dns]);
                        if !manual_ip {
                            args.extend(["ipv4.ignore-auto-dns".into(), "yes".into()]);
                        }
                    }
                    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    nmcli(&refs)?;
                    nmcli(&["connection", "up", "id", &ssid])
                },
                move |res| {
                    if let Some(b) = cb.upgrade() {
                        b.set_sensitive(true);
                        b.set_label("Connect");
                    }
                    match res {
                        Ok(_) => {
                            ctx.toast(&format!("Connected to {ssid_toast}"));
                            d.close();
                            refresh(false);
                        }
                        Err(e) => {
                            ctx.toast(&format!("Connection failed: {e}"));
                            refresh(false);
                        }
                    }
                },
            );
        });
    }

    dialog.present(Some(&ctx.window()));
}

/// Edit an existing saved NetworkManager profile (auto-connect, priority, metered, MAC
/// randomization, IPv4 DHCP/Manual, custom DNS, and 802.1X credentials when applicable).
fn open_edit_profile_dialog(ctx: &Ctx, profile: &SavedProfile, refresh: Rc<dyn Fn(bool)>) {
    let uuid = profile.uuid.clone();
    let uuid_done = profile.uuid.clone();
    let name = profile.name.clone();
    let is_wifi = profile.kind == "802-11-wireless" || profile.kind == "wifi";
    let ctx_c = ctx.clone();

    run_async(
        move || {
            let raw = nmcli(&["-t", "--show-secrets", "connection", "show", "uuid", &uuid])?;
            let mut props = HashMap::new();
            for line in raw.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    props.insert(k.trim().to_owned(), v.trim().to_owned());
                }
            }
            Ok::<HashMap<String, String>, String>(props)
        },
        move |res| {
            let props = match res {
                Ok(p) => p,
                Err(e) => {
                    ctx_c.toast(&format!("Could not load profile: {e}"));
                    return;
                }
            };
            show_edit_dialog(&ctx_c, &name, &uuid_done, is_wifi, &props, refresh);
        },
    );
}

fn show_edit_dialog(
    ctx: &Ctx,
    name: &str,
    uuid: &str,
    is_wifi: bool,
    props: &HashMap<String, String>,
    refresh: Rc<dyn Fn(bool)>,
) {
    let get = |k: &str| props.get(k).cloned().unwrap_or_default();
    let clean = |v: String| if v == "--" { String::new() } else { v };

    let dialog = adw::Dialog::builder()
        .title(format!("Edit “{name}”"))
        .content_width(480)
        .content_height(600)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    let cancel = gtk::Button::builder().label("Cancel").build();
    let save = gtk::Button::builder().label("Save").css_classes(["suggested-action"]).build();
    header.pack_start(&cancel);
    header.pack_end(&save);
    toolbar.add_top_bar(&header);

    let page = adw::PreferencesPage::new();

    // General group
    let gen_g = adw::PreferencesGroup::builder().title("General").build();
    let auto_row = adw::SwitchRow::builder()
        .title("Connect automatically")
        .active(get("connection.autoconnect") != "no")
        .build();
    let prio_val: f64 = get("connection.autoconnect-priority").parse().unwrap_or(0.0);
    let prio_row = adw::SpinRow::builder()
        .title("Connection priority")
        .subtitle("Higher numbers are preferred when multiple networks are in range")
        .adjustment(&gtk::Adjustment::new(prio_val, -999.0, 999.0, 1.0, 10.0, 0.0))
        .build();
    let metered_idx = match get("connection.metered").as_str() {
        "yes" | "1" => 1,
        "no" | "2" => 2,
        _ => 0,
    };
    let metered_row = adw::ComboRow::builder()
        .title("Metered connection")
        .model(&gtk::StringList::new(&["Automatic", "Yes (metered)", "No"]))
        .selected(metered_idx)
        .build();
    gen_g.add(&auto_row);
    gen_g.add(&prio_row);
    gen_g.add(&metered_row);

    let mac_row = adw::ComboRow::builder()
        .title("MAC address randomization")
        .model(&gtk::StringList::new(&["Preserve", "Random", "Stable (per-network)", "Permanent"]))
        .selected(match get("802-11-wireless.cloned-mac-address").as_str() {
            "random" => 1,
            "stable" => 2,
            "permanent" => 3,
            _ => 0,
        })
        .visible(is_wifi)
        .build();
    if is_wifi {
        gen_g.add(&mac_row);
    }
    page.add(&gen_g);

    // IPv4 & DNS group
    let ip_g = adw::PreferencesGroup::builder().title("IPv4 and DNS").build();
    let is_manual = get("ipv4.method") == "manual";
    let ip_mode = adw::ComboRow::builder()
        .title("IPv4 method")
        .model(&gtk::StringList::new(&["Automatic (DHCP)", "Manual (Static IP)"]))
        .selected(u32::from(is_manual))
        .build();
    let ip_addr = adw::EntryRow::builder()
        .title("IPv4 address / CIDR")
        .text(clean(get("ipv4.addresses")))
        .visible(is_manual)
        .build();
    let ip_gw = adw::EntryRow::builder()
        .title("Gateway")
        .text(clean(get("ipv4.gateway")))
        .visible(is_manual)
        .build();
    let ip_dns = adw::EntryRow::builder()
        .title("Custom DNS servers")
        .text(clean(get("ipv4.dns")))
        .build();
    let ignore_dns = adw::SwitchRow::builder()
        .title("Ignore automatic DNS")
        .subtitle("Use only the custom DNS servers listed above")
        .active(get("ipv4.ignore-auto-dns") == "yes")
        .build();
    ip_g.add(&ip_mode);
    ip_g.add(&ip_addr);
    ip_g.add(&ip_gw);
    ip_g.add(&ip_dns);
    ip_g.add(&ignore_dns);
    page.add(&ip_g);

    {
        let ip_addr = ip_addr.clone();
        let ip_gw = ip_gw.clone();
        ip_mode.connect_selected_notify(move |r| {
            let m = r.selected() == 1;
            ip_addr.set_visible(m);
            ip_gw.set_visible(m);
        });
    }

    // 802.1X Enterprise credentials group (only if this profile uses wpa-eap)
    let is_eap = get("802-11-wireless-security.key-mgmt") == "wpa-eap" || !clean(get("802-1x.identity")).is_empty();
    let eap_user = adw::EntryRow::builder().title("Username / Identity").text(clean(get("802-1x.identity"))).build();
    let eap_pass = adw::PasswordEntryRow::builder().title("Password").text(clean(get("802-1x.password"))).build();
    let eap_anon = adw::EntryRow::builder()
        .title("Anonymous identity")
        .text(clean(get("802-1x.anonymous-identity")))
        .build();
    let eap_domain = adw::EntryRow::builder()
        .title("Domain suffix match")
        .text(clean(get("802-1x.domain-suffix-match")))
        .build();
    if is_eap {
        let eap_g = adw::PreferencesGroup::builder().title("802.1X Enterprise credentials").build();
        eap_g.add(&eap_user);
        eap_g.add(&eap_pass);
        eap_g.add(&eap_anon);
        eap_g.add(&eap_domain);
        page.add(&eap_g);
    }

    toolbar.set_content(Some(&page));
    dialog.set_child(Some(&toolbar));

    {
        let d = dialog.clone();
        cancel.connect_clicked(move |_| {
            d.close();
        });
    }

    {
        let d = dialog.clone();
        let ctx = ctx.clone();
        let uuid = uuid.to_owned();
        let name = name.to_owned();
        let save_btn = save.clone();
        save.connect_clicked(move |_| {
            let manual = ip_mode.selected() == 1;
            let addr = ip_addr.text().trim().to_owned();
            if manual && addr.is_empty() {
                ctx.toast("Enter a static IPv4 address or switch to Automatic (DHCP)");
                return;
            }
            let gw = ip_gw.text().trim().to_owned();
            let dns = ip_dns.text().trim().to_owned();
            let ign_dns = ignore_dns.is_active();
            let auto = auto_row.is_active();
            let prio = prio_row.value().round() as i32;
            let metered = match metered_row.selected() {
                1 => "yes",
                2 => "no",
                _ => "unknown",
            };
            let mac = match mac_row.selected() {
                1 => "random",
                2 => "stable",
                3 => "permanent",
                _ => "preserve",
            };
            let u_val = eap_user.text().trim().to_owned();
            let p_val = eap_pass.text().to_string();
            let a_val = eap_anon.text().trim().to_owned();
            let dom_val = eap_domain.text().trim().to_owned();

            save_btn.set_sensitive(false);
            let uuid_c = uuid.clone();
            let name_c = name.clone();
            let d = d.clone();
            let ctx = ctx.clone();
            let refresh = refresh.clone();
            let sb = save_btn.downgrade();

            run_async(
                move || {
                    let mut args: Vec<String> = vec![
                        "connection".into(),
                        "modify".into(),
                        "uuid".into(),
                        uuid_c.clone(),
                        "connection.autoconnect".into(),
                        if auto { "yes".into() } else { "no".into() },
                        "connection.autoconnect-priority".into(),
                        prio.to_string(),
                        "connection.metered".into(),
                        metered.into(),
                        "ipv4.method".into(),
                        if manual { "manual".into() } else { "auto".into() },
                        "ipv4.addresses".into(),
                        if manual { addr } else { String::new() },
                        "ipv4.gateway".into(),
                        if manual { gw } else { String::new() },
                        "ipv4.dns".into(),
                        dns,
                        "ipv4.ignore-auto-dns".into(),
                        if ign_dns { "yes".into() } else { "no".into() },
                    ];
                    if is_wifi {
                        args.extend(["802-11-wireless.cloned-mac-address".into(), mac.into()]);
                    }
                    if is_eap {
                        args.extend([
                            "802-1x.identity".into(),
                            u_val,
                            "802-1x.anonymous-identity".into(),
                            a_val,
                            "802-1x.domain-suffix-match".into(),
                            dom_val,
                        ]);
                        if !p_val.is_empty() {
                            args.extend(["802-1x.password".into(), p_val]);
                        }
                    }
                    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    nmcli(&refs)
                },
                move |res| {
                    if let Some(b) = sb.upgrade() {
                        b.set_sensitive(true);
                    }
                    match res {
                        Ok(_) => {
                            ctx.toast(&format!("Saved “{name_c}”"));
                            d.close();
                            refresh(false);
                        }
                        Err(e) => ctx.toast(&format!("Save failed: {e}")),
                    }
                },
            );
        });
    }

    dialog.present(Some(&ctx.window()));
}

fn confirm_forget_profile(ctx: &Ctx, name: &str, uuid: &str, refresh: Rc<dyn Fn(bool)>) {
    let alert = adw::AlertDialog::builder()
        .heading(format!("Forget “{name}”?"))
        .body("Saved passwords, 802.1X credentials, and IP settings for this connection will be removed.")
        .build();
    alert.add_response("cancel", "Cancel");
    alert.add_response("forget", "Forget");
    alert.set_response_appearance("forget", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");

    let uuid = uuid.to_owned();
    let name = name.to_owned();
    let ctx_c = ctx.clone();
    alert.connect_response(None, move |_, resp| {
        if resp != "forget" {
            return;
        }
        let u = uuid.clone();
        let n = name.clone();
        let ctx_c = ctx_c.clone();
        let refresh = refresh.clone();
        run_async(
            move || nmcli(&["connection", "delete", "uuid", &u]),
            move |res| {
                match res {
                    Ok(_) => ctx_c.toast(&format!("Forgot “{n}”")),
                    Err(e) => ctx_c.toast(&format!("Could not forget: {e}")),
                }
                refresh(false);
            },
        );
    });
    alert.present(Some(&ctx.window()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_nmcli_escaped_colons() {
        let parts = split_nmcli_escaped(r"*:My\:Home\:5G:78:WPA2:5180 MHz:BE\:FC\:E7\:5B\:66\:04");
        assert_eq!(parts, vec!["*", "My:Home:5G", "78", "WPA2", "5180 MHz", "BE:FC:E7:5B:66:04"]);
    }
}
