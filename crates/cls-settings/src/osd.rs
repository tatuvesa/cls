//! OSD settings page: position, timing, look and which events show an OSD pill.

use adw::prelude::*;
use cls_config::OsdPosition;

use crate::Ctx;
use crate::pages::sibling;
use crate::rows::{button_row, combo, group, spin, switch};

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    let g = group("On-screen display", Some("Short pill shown when volume, brightness, keyboard backlight, power profile, camera, airplane mode, touchpad, Caps Lock or Fn Lock state changes."));
    g.add(&switch(ctx, "Show OSD", "", |c| c.osd.enabled, |c, v| c.osd.enabled = v));
    let pos_labels: Vec<&str> = OsdPosition::ALL.iter().map(|(_, l)| *l).collect();
    g.add(&combo(
        ctx,
        "Position",
        "",
        &pos_labels,
        |c| OsdPosition::ALL.iter().position(|(p, _)| *p == c.osd.position).unwrap_or(0),
        |c, i| c.osd.position = OsdPosition::ALL[i].0,
    ));
    g.add(&spin(ctx, "Duration", "Milliseconds", (300.0, 10000.0, 100.0), 0,
        |c| f64::from(c.osd.duration_ms), |c, v| c.osd.duration_ms = v as u32));
    g.add(&spin(ctx, "Width", "Pixels", (140.0, 800.0, 10.0), 0,
        |c| f64::from(c.osd.width), |c, v| c.osd.width = v as u32));
    g.add(&spin(ctx, "Background opacity", "", (0.0, 1.0, 0.05), 2,
        |c| f64::from(c.osd.opacity), |c, v| c.osd.opacity = v as f32));
    g.add(&switch(ctx, "Border", "", |c| c.osd.border, |c, v| c.osd.border = v));
    g.add(&switch(ctx, "Show percentage", "", |c| c.osd.show_percentage, |c, v| c.osd.show_percentage = v));

    let ctx2 = ctx.clone();
    g.add(&button_row("Try it", "Show a sample OSD pill", "Test OSD", move || {
        let cls = sibling("cls");
        let cmd = format!("{cls} ipc osd test");
        match std::process::Command::new("sh").arg("-c").arg(cmd).spawn() {
            Ok(_) => {}
            Err(e) => ctx2.toast(&format!("Could not run cls: {e}")),
        }
    }));
    p.add(&g);

    let g = group("Events", None);
    g.add(&switch(ctx, "Volume", "", |c| c.osd.volume, |c, v| c.osd.volume = v));
    g.add(&switch(ctx, "Brightness", "", |c| c.osd.brightness, |c, v| c.osd.brightness = v));
    g.add(&switch(
        ctx,
        "Keyboard backlight",
        "Show when keyboard backlight brightness changes",
        |c| c.osd.keyboard_backlight,
        |c, v| c.osd.keyboard_backlight = v,
    ));
    g.add(&switch(ctx, "Power profile", "", |c| c.osd.power_profile, |c, v| c.osd.power_profile = v));
    g.add(&switch(
        ctx,
        "Camera privacy switch",
        "Show when the laptop camera is enabled or disabled",
        |c| c.osd.camera,
        |c, v| c.osd.camera = v,
    ));
    g.add(&switch(
        ctx,
        "Airplane mode",
        "Show when wireless radios enter or leave airplane mode",
        |c| c.osd.airplane_mode,
        |c, v| c.osd.airplane_mode = v,
    ));
    g.add(&switch(
        ctx,
        "Touchpad",
        "Show when the laptop trackpad is enabled or disabled",
        |c| c.osd.touchpad,
        |c, v| c.osd.touchpad = v,
    ));
    g.add(&switch(
        ctx,
        "Caps Lock",
        "Show when Caps Lock is toggled on or off",
        |c| c.osd.caps_lock,
        |c, v| c.osd.caps_lock = v,
    ));
    g.add(&switch(
        ctx,
        "Fn Lock",
        "Show when laptop Fn Lock is toggled on or off",
        |c| c.osd.fn_lock,
        |c, v| c.osd.fn_lock = v,
    ));
    p.add(&g);
    p
}
