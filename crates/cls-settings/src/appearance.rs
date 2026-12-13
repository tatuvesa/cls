//! Settings → Appearance: live wallpaper + shell preview, starter wallpaper strip,
//! System / Auto / Dark / Light mode, Matugen wallpaper colours, visual colour swatches,
//! and DMS-style surface/border/elevation controls.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use cls_config::presets::{self, THEMES};
use cls_config::{
    AnimationEffect, AnimationSpeed, Config, Density, Edge, MatugenScheme, ThemeColors, ThemeMode, WidgetStyle,
    WorkspaceIndicator, bundled_wallpapers,
};
use gtk4 as gtk;
use gtk4::{cairo, gdk, gdk_pixbuf::Pixbuf};

use crate::Ctx;
use crate::pages::sibling;
use crate::rows::{button_row, color, combo, entry, group, index_of, spin, switch};
use crate::theme_mode;

const PREVIEW_H: i32 = 200;

pub fn page(ctx: &Ctx) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::new();

    // ---- 1. Live Desktop Preview + Starter Wallpapers + Mode Switch ----
    let preview_group = group(
        "Desktop look",
        Some("Live preview of your wallpaper, bar, panels and accent colours."),
    );

    let cached_wall: Rc<RefCell<(Option<PathBuf>, Option<Pixbuf>)>> = Rc::new(RefCell::new((None, None)));
    let preview = gtk::DrawingArea::builder()
        .content_height(PREVIEW_H)
        .hexpand(true)
        .css_classes(["card"])
        .build();
    {
        let ctx = ctx.clone();
        let cached_wall = cached_wall.clone();
        preview.set_draw_func(move |_, cr, w, h| {
            let cfg = ctx.get(|c| c.clone());
            draw_preview(cr, w, h, &cfg, &cached_wall);
        });
    }
    preview_group.add(&preview);

    // Starter wallpaper strip
    let bundled = bundled_wallpapers();
    if !bundled.is_empty() {
        let strip = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(false)
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(5)
            .column_spacing(8)
            .row_spacing(8)
            .margin_top(10)
            .build();
        let active_path = theme_mode::active_wallpaper_path(&ctx.get(|c| c.clone()));
        let thumbs_btns: Rc<RefCell<Vec<(PathBuf, gtk::Button)>>> = Rc::new(RefCell::new(Vec::new()));
        for path in &bundled {
            let btn = gtk::Button::builder().css_classes(["flat"]).build();
            let box_ = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(4)
                .build();
            let pic = gtk::Picture::builder()
                .content_fit(gtk::ContentFit::Cover)
                .can_shrink(true)
                .width_request(112)
                .height_request(64)
                .build();
            if let Ok(pb) = Pixbuf::from_file_at_scale(path, 224, 128, true) {
                pic.set_paintable(Some(&gdk::Texture::for_pixbuf(&pb)));
            }
            let frame = gtk::Frame::builder().child(&pic).build();
            let raw_name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Wallpaper")
                .replace('-', " ");
            let label = gtk::Label::builder()
                .label(title_case(&raw_name))
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            label.add_css_class("caption");
            box_.append(&frame);
            box_.append(&label);
            btn.set_child(Some(&box_));
            if active_path.as_ref() == Some(path) {
                btn.add_css_class("suggested-action");
            }
            thumbs_btns.borrow_mut().push((path.clone(), btn.clone()));
            let child = gtk::FlowBoxChild::builder().focusable(false).child(&btn).build();
            strip.insert(&child, -1);
        }

        // Wire clicks on starter wallpaper thumbnails
        for (path, btn) in thumbs_btns.borrow().iter() {
            let path = path.clone();
            let ctx = ctx.clone();
            let preview = preview.clone();
            let all = thumbs_btns.clone();
            btn.connect_clicked(move |_| {
                let p_str = path.to_string_lossy().into_owned();
                ctx.edit(|c| c.wallpaper.default = p_str.clone());
                for (other_p, other_b) in all.borrow().iter() {
                    if *other_p == path {
                        other_b.add_css_class("suggested-action");
                    } else {
                        other_b.remove_css_class("suggested-action");
                    }
                }
                preview.queue_draw();
            });
        }
        preview_group.add(&strip);
    }

    // Theme Mode segmented control (System | Auto | Dark | Light)
    let mode_row = adw::ActionRow::builder()
        .title("Theme mode")
        .subtitle(theme_mode::mode_status_label(&ctx.get(|c| c.clone())))
        .build();
    let linked = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .homogeneous(false)
        .hexpand(true)
        .margin_top(6)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .css_classes(["linked"])
        .build();
    let current_mode = ctx.get(|c| c.theme.mode);
    let mut first_btn: Option<gtk::ToggleButton> = None;
    let mode_buttons: Rc<RefCell<Vec<(ThemeMode, gtk::ToggleButton)>>> = Rc::new(RefCell::new(Vec::new()));
    for (m, label) in ThemeMode::ALL {
        let btn = gtk::ToggleButton::builder().label(label).hexpand(true).active(m == current_mode).build();
        if let Some(first) = first_btn.as_ref() {
            btn.set_group(Some(first));
        } else {
            first_btn = Some(btn.clone());
        }
        linked.append(&btn);
        mode_buttons.borrow_mut().push((m, btn));
    }
    let default_mode = crate::rows::default_of(|c| c.theme.mode);
    let mode_reset = crate::rows::reset_button(
        ThemeMode::ALL.iter().find(|(m, _)| *m == default_mode).map(|(_, l)| *l).unwrap_or("System"),
    );
    crate::rows::add_reset(&mode_row, &mode_reset);
    mode_reset.set_visible(current_mode != default_mode);
    if let Some((_, b)) = mode_buttons.borrow().iter().find(|(m, _)| *m == default_mode) {
        // Weak, or the buttons and this button would keep each other alive.
        let b = b.downgrade();
        mode_reset.connect_clicked(move |_| {
            if let Some(b) = b.upgrade() {
                b.set_active(true);
            }
        });
    }
    for (m, btn) in mode_buttons.borrow().iter() {
        let m = *m;
        let ctx = ctx.clone();
        let mode_row = mode_row.clone();
        let preview = preview.clone();
        let mode_reset = mode_reset.clone();
        btn.connect_toggled(move |b| {
            if b.is_active() {
                mode_reset.set_visible(m != default_mode);
                ctx.edit(|c| c.theme.mode = m);
                mode_row.set_subtitle(&theme_mode::mode_status_label(&ctx.get(|c| c.clone())));
                preview.queue_draw();
            }
        });
    }
    let mode_btns_row = adw::PreferencesRow::builder().activatable(false).focusable(false).build();
    mode_btns_row.set_child(Some(&linked));
    preview_group.add(&mode_row);
    preview_group.add(&mode_btns_row);
    preview_group.add(&switch(
        ctx,
        "Sync system color-scheme",
        "Mirror CLS dark/light mode to gsettings org.gnome.desktop.interface",
        |c| c.theme.sync_gtk_color_scheme,
        |c, v| c.theme.sync_gtk_color_scheme = v,
    ));
    p.add(&preview_group);

    // ---- 2. Dynamic Wallpaper Colours (Matugen) ----
    let mg = group(
        "Wallpaper colours (Matugen)",
        Some("Extract a Material You palette from the active wallpaper (Auto mode uses matugen -m smart)."),
    );
    let installed = std::process::Command::new("sh")
        .args(["-c", "command -v matugen >/dev/null 2>&1"])
        .status()
        .is_ok_and(|s| s.success());
    mg.add(&adw::ActionRow::builder()
        .title("matugen binary")
        .subtitle(if installed { "Installed" } else { "Not found on PATH — install `matugen` to enable" })
        .build());
    mg.add(&switch(
        ctx,
        "Use wallpaper colours",
        "Overrides custom colours below while enabled",
        |c| c.matugen.enabled,
        |c, v| c.matugen.enabled = v,
    ));
    let schemes: Vec<MatugenScheme> = MatugenScheme::ALL.iter().map(|(s, _)| *s).collect();
    let scheme_labels: Vec<&str> = MatugenScheme::ALL.iter().map(|(_, l)| *l).collect();
    mg.add(&combo(
        ctx,
        "Scheme",
        "",
        &scheme_labels,
        {
            let schemes = schemes.clone();
            move |c| index_of(&schemes, &c.matugen.scheme)
        },
        move |c, i| c.matugen.scheme = schemes[i],
    ));
    mg.add(&spin(
        ctx,
        "Contrast",
        "-1.0 softer, 0.0 standard, 1.0 higher",
        (-1.0, 1.0, 0.05),
        2,
        |c| f64::from(c.matugen.contrast),
        |c, v| c.matugen.contrast = v as f32,
    ));
    mg.add(&switch(
        ctx,
        "Apply to Hyprland window borders",
        "Updates active and inactive border colours live",
        |c| c.matugen.hyprland_borders,
        |c, v| c.matugen.hyprland_borders = v,
    ));
    mg.add(&switch(
        ctx,
        "Export app themes (GTK4, GTK3, terminals, Fastfetch, btop and Hyprlock)",
        "Writes cls-colors.css for Nautilus/polkit-gnome and themes for Ghostty, Kitty, Foot, Fastfetch, btop and Hyprlock",
        |c| c.matugen.gtk_colors,
        |c, v| c.matugen.gtk_colors = v,
    ));
    let ctx_link = ctx.clone();
    mg.add(&button_row(
        "Link app themes",
        "Idempotently links GTK4/GTK3, installed terminals, Fastfetch and btop to CLS themes",
        "Link now",
        move || {
            let cls = crate::pages::sibling("cls");
            let cmd = format!("{cls} theme link");
            match std::process::Command::new("sh").arg("-c").arg(cmd).status() {
                Ok(s) if s.success() => ctx_link.toast("Linked GTK4, GTK3 and terminal themes"),
                Ok(_) => ctx_link.toast("Linking app themes reported an error"),
                Err(e) => ctx_link.toast(&format!("Could not run cls: {e}")),
            }
        },
    ));
    mg.add(&switch(
        ctx,
        "Run your matugen templates",
        "Off runs matugen with --dry-run so ~/.config/matugen templates are not overwritten",
        |c| c.matugen.run_user_templates,
        |c, v| c.matugen.run_user_templates = v,
    ));
    let ctx2 = ctx.clone();
    mg.add(&button_row("Generate now", "Re-run matugen on the current wallpaper", "Generate", move || {
        let cls = crate::pages::sibling("cls");
        let cmd = format!("{cls} ipc theme matugen");
        match std::process::Command::new("sh").arg("-c").arg(cmd).spawn() {
            Ok(_) => ctx2.toast("Generating wallpaper colours…"),
            Err(e) => ctx2.toast(&format!("Could not run cls: {e}")),
        }
    }));
    p.add(&mg);

    // ---- 3. Visual Colour Swatches + Custom Colours ----
    let cg = group("Colour palette", Some("Pick a quick accent swatch or fine-tune each slot below."));
    let swatches = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .activate_on_single_click(false)
        .homogeneous(false)
        .min_children_per_line(3)
        .max_children_per_line(7)
        .column_spacing(8)
        .row_spacing(8)
        .margin_top(6)
        .margin_bottom(10)
        .build();
    for theme in THEMES {
        let btn = gtk::Button::builder()
            .tooltip_text(theme.name)
            .css_classes(["flat"])
            .build();
        let chip = gtk::DrawingArea::builder()
            .content_width(44)
            .content_height(28)
            .build();
        let surf = parse_rgba(theme.surface);
        let prim = parse_rgba(theme.primary);
        let active = ctx.get(|c| c.theme.surface == theme.surface && c.theme.primary == theme.primary);
        chip.set_draw_func(move |_, cr, w, h| {
            let (wf, hf) = (f64::from(w), f64::from(h));
            rounded_rect(cr, 1.5, 1.5, wf - 3.0, hf - 3.0, 8.0);
            cr.set_source_rgba(surf.red().into(), surf.green().into(), surf.blue().into(), 1.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(prim.red().into(), prim.green().into(), prim.blue().into(), if active { 1.0 } else { 0.45 });
            cr.set_line_width(if active { 2.5 } else { 1.2 });
            let _ = cr.stroke();
            cr.arc(wf * 0.65, hf * 0.5, 7.0, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(prim.red().into(), prim.green().into(), prim.blue().into(), 1.0);
            let _ = cr.fill();
        });
        btn.set_child(Some(&chip));
        let ctx = ctx.clone();
        btn.connect_clicked(move |_| {
            ctx.edit(|c| {
                presets::apply_theme(c, &theme);
                c.matugen.enabled = false;
            });
            ctx.reload_ui();
        });
        let child = gtk::FlowBoxChild::builder().focusable(false).child(&btn).build();
        swatches.insert(&child, -1);
    }
    let swatch_row = adw::PreferencesRow::builder().activatable(false).focusable(false).build();
    swatch_row.set_child(Some(&swatches));
    cg.add(&swatch_row);

    cg.add(&color(ctx, "Surface (background)", |c| c.theme.surface.clone(), |c, v| c.theme.surface = v));
    cg.add(&color(ctx, "Text", |c| c.theme.on_surface.clone(), |c, v| c.theme.on_surface = v));
    cg.add(&color(ctx, "Muted text", |c| c.theme.muted.clone(), |c, v| c.theme.muted = v));
    cg.add(&color(ctx, "Accent (primary)", |c| c.theme.primary.clone(), |c, v| c.theme.primary = v));
    cg.add(&color(ctx, "Text on accent", |c| c.theme.on_primary.clone(), |c, v| c.theme.on_primary = v));
    cg.add(&color(ctx, "Urgent", |c| c.theme.urgent.clone(), |c, v| c.theme.urgent = v));
    cg.add(&color(ctx, "Outline", |c| c.theme.outline.clone(), |c, v| c.theme.outline = v));
    p.add(&cg);

    // ---- 4. Surfaces, Borders & Elevation (DMS Customization) ----
    let sg = group("Surfaces, borders and elevation", None);
    sg.add(&spin(ctx, "Panel opacity", "Control center, flyouts and cards", (0.20, 1.0, 0.05), 2,
        |c| f64::from(c.theme.panel_opacity), |c, v| c.theme.panel_opacity = v as f32));
    sg.add(&spin(ctx, "Surface tint", "Subtle lift on cards and toggles", (0.0, 0.35, 0.02), 2,
        |c| f64::from(c.theme.surface_tint), |c, v| c.theme.surface_tint = v as f32));
    sg.add(&spin(ctx, "Border width", "Pixels (0–4)", (0.0, 4.0, 1.0), 0,
        |c| f64::from(c.theme.border_width), |c, v| c.theme.border_width = v as u32));
    sg.add(&spin(ctx, "Border opacity", "", (0.0, 1.0, 0.02), 2,
        |c| f64::from(c.theme.border_opacity), |c, v| c.theme.border_opacity = v as f32));
    sg.add(&switch(ctx, "Drop shadows", "Soft shadow on floating panels and OSD",
        |c| c.theme.shadow, |c, v| c.theme.shadow = v));
    sg.add(&spin(ctx, "Corner radius", "Pixels", (0.0, 40.0, 1.0), 0,
        |c| f64::from(c.theme.radius), |c, v| c.theme.radius = v as u32));
    sg.add(&spin(ctx, "Pill radius", "999 = full capsule", (0.0, 999.0, 2.0), 0,
        |c| f64::from(c.theme.pill_radius), |c, v| c.theme.pill_radius = v as u32));
    let ws_inds: Vec<WorkspaceIndicator> = WorkspaceIndicator::ALL.iter().map(|(w, _)| *w).collect();
    let ws_labels: Vec<&str> = WorkspaceIndicator::ALL.iter().map(|(_, l)| *l).collect();
    sg.add(&combo(
        ctx,
        "Workspace indicator",
        "",
        &ws_labels,
        {
            let ws_inds = ws_inds.clone();
            move |c| index_of(&ws_inds, &c.theme.workspace_indicator)
        },
        move |c, i| c.theme.workspace_indicator = ws_inds[i],
    ));
    let densities: Vec<Density> = Density::ALL.iter().map(|(d, _)| *d).collect();
    let density_labels: Vec<&str> = Density::ALL.iter().map(|(_, l)| *l).collect();
    sg.add(&combo(
        ctx,
        "Interface density",
        "Controls padding inside launcher, flyouts and overlays",
        &density_labels,
        {
            let densities = densities.clone();
            move |c| index_of(&densities, &c.theme.density)
        },
        move |c, i| c.theme.density = densities[i],
    ));
    sg.add(&switch(
        ctx,
        "Dim background behind modals",
        "Darkens the backdrop behind the launcher, power menu and process monitor",
        |c| c.theme.modal_darken_background,
        |c, v| c.theme.modal_darken_background = v,
    ));
    p.add(&sg);

    // ---- 4b. Lockscreen & Greeter ----
    let gg = group(
        "Lockscreen and greeter",
        Some("Corner rounding for the cls-greeter login screen. Sync applies changes to the boot greeter."),
    );
    let g_square = switch(
        ctx,
        "Square corners",
        "Force sharp 0 px corners on the login card, inputs, pills and avatar",
        |c| c.greeter.square_corners,
        |c, v| c.greeter.square_corners = v,
    );
    let g_match = switch(
        ctx,
        "Match shell corner radius",
        "Follow Appearance corner and pill radius automatically",
        |c| c.greeter.match_theme_radius,
        |c, v| c.greeter.match_theme_radius = v,
    );
    let g_radius = spin(
        ctx,
        "Lockscreen corner radius",
        "Card, password field and sign-in button (px)",
        (0.0, 40.0, 1.0),
        0,
        |c| f64::from(c.greeter.radius),
        |c, v| c.greeter.radius = v as u32,
    );
    let g_pill = spin(
        ctx,
        "Lockscreen pill radius",
        "Top bar, session picker and power buttons (999 = full capsule)",
        (0.0, 999.0, 2.0),
        0,
        |c| f64::from(c.greeter.pill_radius),
        |c, v| c.greeter.pill_radius = v as u32,
    );
    let g_avatar = switch(
        ctx,
        "Match avatar to corner radius",
        "Use the lockscreen corner radius for the user avatar instead of a circle",
        |c| c.greeter.square_avatar,
        |c, v| c.greeter.square_avatar = v,
    );
    {
        let (sq, mt) = ctx.get(|c| (c.greeter.square_corners, c.greeter.match_theme_radius));
        g_match.set_sensitive(!sq);
        g_radius.set_sensitive(!sq && !mt);
        g_pill.set_sensitive(!sq && !mt);
        g_avatar.set_sensitive(!sq);
    }
    gg.add(&g_square);
    gg.add(&g_match);
    gg.add(&g_radius);
    gg.add(&g_pill);
    gg.add(&g_avatar);
    gg.add(&button_row(
        "Preview lockscreen",
        "Open cls-greeter in preview mode with your current settings (Esc to close)",
        "Preview",
        {
            let ctx = ctx.clone();
            move || {
                let _ = ctx.get(|c| c.clone()).save(&cls_config::config_path());
                let cls = sibling("cls");
                if let Err(e) = std::process::Command::new(&cls).args(["greeter", "preview"]).spawn() {
                    ctx.toast(&format!("Could not launch preview: {e}"));
                }
            }
        },
    ));
    gg.add(&button_row(
        "Apply to boot greeter",
        "Sync theme, wallpaper and corner rounding to /var/cache/cls-greeter",
        "Sync",
        {
            let ctx = ctx.clone();
            move || {
                let _ = ctx.get(|c| c.clone()).save(&cls_config::config_path());
                let cls = sibling("cls");
                let home = cls_config::home_dir().to_string_lossy().into_owned();
                let xdg_cfg = std::env::var("XDG_CONFIG_HOME")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("{home}/.config"));
                let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
                std::thread::spawn(move || {
                    let res = std::process::Command::new("pkexec")
                        .args([
                            "sh",
                            "-c",
                            r#"HOME="$1" XDG_CONFIG_HOME="$2" "$3" greeter sync && { if id -u greeter >/dev/null 2>&1; then chown -R greeter:greeter /var/cache/cls-greeter; elif id -u _greetd >/dev/null 2>&1; then chown -R _greetd:_greetd /var/cache/cls-greeter; fi; }"#,
                            "cls-greeter-sync",
                            &home,
                            &xdg_cfg,
                            &cls,
                        ])
                        .output()
                        .map_err(|e| format!("running pkexec: {e}"))
                        .and_then(|out| {
                            if out.status.success() {
                                Ok(())
                            } else {
                                let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                                Err(if msg.is_empty() { format!("exited with {}", out.status) } else { msg })
                            }
                        });
                    let _ = tx.send(res);
                });
                let ctx = ctx.clone();
                gtk::glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
                    match rx.try_recv() {
                        Ok(Ok(())) => {
                            ctx.toast("Synced lockscreen theme to boot greeter");
                            gtk::glib::ControlFlow::Break
                        }
                        Ok(Err(e)) => {
                            ctx.toast(&format!("Greeter sync failed: {e}"));
                            gtk::glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => gtk::glib::ControlFlow::Break,
                    }
                });
            }
        },
    ));
    p.add(&gg);

    // ---- 5. Text & Motion ----
    let tg = group("Typography and motion", None);
    tg.add(&entry(ctx, "Font family", |c| c.theme.font_family.clone(), |c, v| c.theme.font_family = v));
    tg.add(&entry(ctx, "Monospace font family", |c| c.theme.mono_font_family.clone(), |c, v| {
        c.theme.mono_font_family = v
    }));
    tg.add(&spin(ctx, "Font size", "Pixels", (8.0, 32.0, 0.5), 1,
        |c| f64::from(c.theme.font_size), |c, v| c.theme.font_size = v as f32));
    tg.add(&spin(ctx, "Font scale", "Global multiplier (0.75–1.5)", (0.75, 1.5, 0.05), 2,
        |c| f64::from(c.theme.font_scale), |c, v| c.theme.font_scale = v as f32));
    tg.add(&spin(ctx, "Emphasis weight", "Clock and workspace numbers", (100.0, 900.0, 100.0), 0,
        |c| f64::from(c.theme.font_weight), |c, v| c.theme.font_weight = v as u16));
    let effects: Vec<AnimationEffect> = AnimationEffect::ALL.iter().map(|(e, _)| *e).collect();
    let effect_labels: Vec<&str> = AnimationEffect::ALL.iter().map(|(_, l)| *l).collect();
    tg.add(&combo(
        ctx,
        "Animation style",
        "DMS entrance curve for launcher, flyouts and overlays",
        &effect_labels,
        {
            let effects = effects.clone();
            move |c| index_of(&effects, &c.theme.animation_effect)
        },
        move |c, i| c.theme.animation_effect = effects[i],
    ));
    let speeds: Vec<AnimationSpeed> = AnimationSpeed::ALL.iter().map(|(s, _)| *s).collect();
    let speed_labels: Vec<&str> = AnimationSpeed::ALL.iter().map(|(_, l)| *l).collect();
    tg.add(&combo(
        ctx,
        "Animation speed",
        "",
        &speed_labels,
        {
            let speeds = speeds.clone();
            move |c| index_of(&speeds, &c.theme.animation_speed)
        },
        move |c, i| c.theme.animation_speed = speeds[i],
    ));
    tg.add(&spin(ctx, "Custom animation length", "Used when Animation speed is Custom (ms)", (0.0, 1000.0, 10.0), 0,
        |c| f64::from(c.theme.animation_ms), |c, v| c.theme.animation_ms = v as u32));
    tg.add(&switch(ctx, "Reduce motion", "Turn off all transitions",
        |c| c.theme.reduce_motion, |c, v| c.theme.reduce_motion = v));
    tg.add(&entry(ctx, "Icon theme (empty = system default)",
        |c| c.theme.icon_theme.clone(), |c, v| c.theme.icon_theme = v));
    p.add(&tg);

    {
        let preview_w = preview.downgrade();
        let mode_row_w = mode_row.downgrade();
        let g_match_w = g_match.downgrade();
        let g_radius_w = g_radius.downgrade();
        let g_pill_w = g_pill.downgrade();
        let g_avatar_w = g_avatar.downgrade();
        let ctx_w = ctx.clone();
        ctx.on_edit(move || {
            let (Some(pr), Some(mr)) = (preview_w.upgrade(), mode_row_w.upgrade()) else {
                return false;
            };
            let cfg = ctx_w.get(|c| c.clone());
            mr.set_subtitle(&theme_mode::mode_status_label(&cfg));
            let sq = cfg.greeter.square_corners;
            let mt = cfg.greeter.match_theme_radius;
            if let Some(w) = g_match_w.upgrade() { w.set_sensitive(!sq); }
            if let Some(w) = g_radius_w.upgrade() { w.set_sensitive(!sq && !mt); }
            if let Some(w) = g_pill_w.upgrade() { w.set_sensitive(!sq && !mt); }
            if let Some(w) = g_avatar_w.upgrade() { w.set_sensitive(!sq); }
            pr.queue_draw();
            true
        });
    }

    p
}

pub(crate) fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut ch = w.chars();
            match ch.next() {
                Some(c) => format!("{}{}", c.to_uppercase(), ch.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn parse_rgba(s: &str) -> gdk::RGBA {
    gdk::RGBA::parse(s).unwrap_or_else(|_| gdk::RGBA::new(0.2, 0.2, 0.25, 1.0))
}

pub(crate) fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
    cr.close_path();
}

pub(crate) fn draw_preview(
    cr: &cairo::Context,
    w: i32,
    h: i32,
    cfg: &Config,
    cached_wall: &Rc<RefCell<(Option<PathBuf>, Option<Pixbuf>)>>,
) {
    let (wf, hf) = (f64::from(w), f64::from(h));
    if wf <= 10.0 || hf <= 10.0 {
        return;
    }

    // Resolve effective colours (Matugen cache if enabled, else theme adapted to dark/light)
    let dark = theme_mode::resolve_is_dark(cfg);
    let mut eff = cfg.theme.clone();
    if cfg.matugen.enabled
        && let Some(c) = ThemeColors::load_cached()
    {
        eff.use_colors(&c);
    } else {
        eff.adapt_static(dark);
    }
    let surf = parse_rgba(&eff.surface);
    let fg = parse_rgba(&eff.on_surface);
    let prim = parse_rgba(&eff.primary);
    let outl = parse_rgba(&eff.outline);
    let cc = &eff.colors;
    let bar_bg = parse_rgba(cls_config::CustomColors::pick(&cc.bar_bg, &eff.surface));
    let bar_fg = parse_rgba(cls_config::CustomColors::pick(&cc.bar_fg, &eff.on_surface));
    let bar_outl = parse_rgba(cls_config::CustomColors::pick(&cc.bar_border, &eff.outline));
    let ws_acc = parse_rgba(cls_config::CustomColors::pick(&cc.workspaces_active_bg, &eff.primary));

    cr.save().ok();
    rounded_rect(cr, 0.0, 0.0, wf, hf, 12.0);
    cr.clip();

    // Wallpaper background
    let wall_path = theme_mode::active_wallpaper_path(cfg);
    {
        let mut cache = cached_wall.borrow_mut();
        if cache.0 != wall_path {
            let pb = wall_path.as_deref().and_then(|p| Pixbuf::from_file_at_scale(p, 640, 360, true).ok());
            *cache = (wall_path.clone(), pb);
        }
    }
    if let Some(pb) = cached_wall.borrow().1.as_ref() {
        let (iw, ih) = (f64::from(pb.width()), f64::from(pb.height()));
        let scale = (wf / iw).max(hf / ih);
        let (dw, dh) = (iw * scale, ih * scale);
        let (dx, dy) = ((wf - dw) / 2.0, (hf - dh) / 2.0);
        let _ = cr.save();
        cr.translate(dx, dy);
        cr.scale(scale, scale);
        cr.set_source_pixbuf(pb, 0.0, 0.0);
        let _ = cr.paint();
        let _ = cr.restore();
    } else {
        cr.set_source_rgba(surf.red().into(), surf.green().into(), surf.blue().into(), 1.0);
        let _ = cr.paint();
    }

    // Miniature bar
    if let Some(bar) = cfg.bars.iter().find(|b| b.enabled) {
        let edge = bar.edge;
        let bar_alpha = if bar.no_background { 0.0 } else { f64::from(bar.opacity) };
        let bar_rad = if bar.square_corners || bar.style == cls_config::BarStyle::Full {
            0.0
        } else {
            f64::from(cfg.theme.radius).min(10.0)
        };
        let inset = if bar.style == cls_config::BarStyle::Full { 0.0 } else { 8.0 };
        let (bx, by, bw, bh) = match edge {
            Edge::Top => (inset, inset, wf - inset * 2.0, 22.0),
            Edge::Bottom => (inset, hf - 22.0 - inset, wf - inset * 2.0, 22.0),
            Edge::Left => (inset, inset, 22.0, hf - inset * 2.0),
            Edge::Right => (wf - 22.0 - inset, inset, 22.0, hf - inset * 2.0),
        };
        if bar_alpha > 0.001 {
            rounded_rect(cr, bx, by, bw, bh, bar_rad);
            cr.set_source_rgba(bar_bg.red().into(), bar_bg.green().into(), bar_bg.blue().into(), bar_alpha);
            let _ = cr.fill_preserve();
            if cfg.theme.border_width > 0 {
                cr.set_source_rgba(bar_outl.red().into(), bar_outl.green().into(), bar_outl.blue().into(), f64::from(cfg.theme.border_opacity));
                cr.set_line_width(1.0);
                let _ = cr.stroke();
            } else {
                cr.new_path();
            }
        }

        // Active workspace chip in bar
        if !edge.is_vertical() {
            let chip_r = match cfg.theme.workspace_indicator {
                WorkspaceIndicator::Pill => 7.0,
                WorkspaceIndicator::Underline => 2.0,
                WorkspaceIndicator::Box => 4.0,
            };
            rounded_rect(cr, bx + 10.0, by + 4.0, 22.0, 14.0, chip_r);
            cr.set_source_rgba(ws_acc.red().into(), ws_acc.green().into(), ws_acc.blue().into(), 0.92);
            let _ = cr.fill();

            if bar.widget_style == WidgetStyle::Pills {
                rounded_rect(cr, bx + bw - 68.0, by + 4.0, 60.0, 14.0, 7.0);
                cr.set_source_rgba(bar_fg.red().into(), bar_fg.green().into(), bar_fg.blue().into(), 0.16);
                let _ = cr.fill();
            } else {
                rounded_rect(cr, bx + bw - 56.0, by + 7.0, 44.0, 8.0, 4.0);
                cr.set_source_rgba(bar_fg.red().into(), bar_fg.green().into(), bar_fg.blue().into(), 0.35);
                let _ = cr.fill();
            }
        } else {
            rounded_rect(cr, bx + 4.0, by + 10.0, 14.0, 20.0, 6.0);
            cr.set_source_rgba(ws_acc.red().into(), ws_acc.green().into(), ws_acc.blue().into(), 0.92);
            let _ = cr.fill();
        }
    }

    // Miniature floating window with Hyprland border
    let has_dock = cfg.docks.iter().any(|d| d.enabled);
    let bottom_pad = if has_dock { 36.0 } else { 20.0 };
    let (wx, wy, ww, wh) = (32.0, 42.0, wf * 0.42, (hf - 42.0 - bottom_pad).max(40.0));
    let win_r = f64::from(cfg.theme.radius).min(14.0);
    rounded_rect(cr, wx, wy, ww, wh, win_r);
    cr.set_source_rgba(surf.red().into(), surf.green().into(), surf.blue().into(), 0.88);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(prim.red().into(), prim.green().into(), prim.blue().into(), 0.95);
    cr.set_line_width(2.0);
    let _ = cr.stroke();

    // Miniature floating Control Center card on right
    let (cx, cy, cw, ch) = (wf - 148.0, 40.0, 130.0, (hf - 40.0 - bottom_pad).max(44.0));
    if cfg.theme.shadow {
        rounded_rect(cr, cx + 2.0, cy + 4.0, cw, ch, f64::from(cfg.theme.radius).min(14.0));
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.28);
        let _ = cr.fill();
    }
    rounded_rect(cr, cx, cy, cw, ch, f64::from(cfg.theme.radius).min(14.0));
    cr.set_source_rgba(surf.red().into(), surf.green().into(), surf.blue().into(), f64::from(cfg.theme.panel_opacity));
    let _ = cr.fill_preserve();
    if cfg.theme.border_width > 0 {
        cr.set_source_rgba(outl.red().into(), outl.green().into(), outl.blue().into(), f64::from(cfg.theme.border_opacity));
        cr.set_line_width(f64::from(cfg.theme.border_width.min(3)));
        let _ = cr.stroke();
    } else {
        cr.new_path();
    }
    // Mini toggles inside Control Center preview
    let toggle_r = f64::from(cfg.theme.radius).min(10.0);
    rounded_rect(cr, cx + 10.0, cy + 12.0, 50.0, 22.0, toggle_r);
    cr.set_source_rgba(prim.red().into(), prim.green().into(), prim.blue().into(), 0.95);
    let _ = cr.fill();
    rounded_rect(cr, cx + 68.0, cy + 12.0, 50.0, 22.0, toggle_r);
    cr.set_source_rgba(fg.red().into(), fg.green().into(), fg.blue().into(), 0.12);
    let _ = cr.fill();
    rounded_rect(cr, cx + 10.0, cy + 42.0, 108.0, 8.0, 4.0);
    cr.set_source_rgba(prim.red().into(), prim.green().into(), prim.blue().into(), 0.75);
    let _ = cr.fill();

    // Miniature dock when enabled
    if let Some(dock) = cfg.docks.iter().find(|d| d.enabled) {
        let dock_r = f64::from(cfg.theme.radius).min(12.0);
        let dock_alpha = f64::from(dock.opacity);
        let (dx, dy, dw, dh, horiz) = match dock.edge {
            Edge::Bottom => ((wf - 128.0) / 2.0, hf - 26.0, 128.0, 20.0, true),
            Edge::Top => ((wf - 128.0) / 2.0, 34.0, 128.0, 20.0, true),
            Edge::Left => (6.0, (hf - 96.0) / 2.0, 20.0, 96.0, false),
            Edge::Right => (wf - 26.0, (hf - 96.0) / 2.0, 20.0, 96.0, false),
        };
        rounded_rect(cr, dx, dy, dw, dh, dock_r);
        cr.set_source_rgba(surf.red().into(), surf.green().into(), surf.blue().into(), dock_alpha);
        let _ = cr.fill_preserve();
        if dock.border {
            cr.set_source_rgba(outl.red().into(), outl.green().into(), outl.blue().into(), 0.25);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        } else {
            cr.new_path();
        }
        for i in 0..5 {
            let (ix, iy) = if horiz {
                (dx + 12.0 + f64::from(i) * 22.0, dy + 4.0)
            } else {
                (dx + 4.0, dy + 8.0 + f64::from(i) * 16.5)
            };
            rounded_rect(cr, ix, iy, 12.0, 12.0, 3.5);
            if i == 0 {
                cr.set_source_rgba(prim.red().into(), prim.green().into(), prim.blue().into(), 0.92);
            } else {
                cr.set_source_rgba(fg.red().into(), fg.green().into(), fg.blue().into(), 0.45);
            }
            let _ = cr.fill();
        }
    }

    let _ = cr.restore();
}
