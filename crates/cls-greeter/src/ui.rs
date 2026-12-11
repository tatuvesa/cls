//! GTK4 + gtk4-layer-shell login greeter UI.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{gdk, glib};
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::ipc::{GreetdClient, LoginOutcome};
use crate::power::{self, PowerAction};
use crate::sessions::Session;
use crate::theme::GreeterTheme;
use crate::users::{GreeterState, UserAccount};

#[derive(Debug, Clone)]
pub struct GreeterOptions {
    pub preview: bool,
    pub theme: GreeterTheme,
    pub users: Vec<UserAccount>,
    pub sessions: Vec<Session>,
    pub state: GreeterState,
}

enum AuthRequest {
    Login { username: String, password: String, cmd: Vec<String>, env: Vec<String> },
    Answer { response: String, cmd: Vec<String>, env: Vec<String> },
    Cancel,
}

enum AuthResult {
    Outcome(LoginOutcome),
    TransportError(String),
}

pub fn build(app: &gtk::Application, opts: Rc<GreeterOptions>) {
    install_css(&opts.theme);

    let display = gdk::Display::default();
    let monitors: Vec<gdk::Monitor> = display
        .as_ref()
        .map(|d| {
            let list = d.monitors();
            (0..list.n_items())
                .filter_map(|i| list.item(i).and_downcast::<gdk::Monitor>())
                .collect()
        })
        .unwrap_or_default();

    // Wallpaper background on every monitor so Hyprland blurs behind the login layer.
    if monitors.is_empty() {
        spawn_wallpaper_window(app, None, &opts.theme);
        spawn_login_window(app, None, &opts);
    } else {
        for (idx, mon) in monitors.iter().enumerate() {
            spawn_wallpaper_window(app, Some(mon), &opts.theme);
            if idx == 0 {
                spawn_login_window(app, Some(mon), &opts);
            } else {
                spawn_ambient_window(app, mon, &opts.theme);
            }
        }
    }
}

fn install_css(theme: &GreeterTheme) {
    let provider = gtk::CssProvider::new();
    provider.connect_parsing_error(|_, section, error| {
        eprintln!("cls-greeter: CSS line {}: {error}", section.start_location().lines() + 1);
    });
    provider.load_from_string(&theme.css());
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    if let Some(settings) = gtk::Settings::default() {
        let icon_theme = theme.icon_theme.trim();
        if !icon_theme.is_empty() {
            settings.set_gtk_icon_theme_name(Some(icon_theme));
        }
    }
}

fn configure_fullscreen_layer(win: &gtk::ApplicationWindow, monitor: Option<&gdk::Monitor>, layer: Layer, ns: &str) {
    win.init_layer_shell();
    win.set_layer(layer);
    win.set_namespace(Some(ns));
    if let Some(mon) = monitor {
        win.set_monitor(Some(mon));
    }
    win.set_exclusive_zone(-1);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        win.set_anchor(edge, true);
    }
}

fn spawn_wallpaper_window(app: &gtk::Application, monitor: Option<&gdk::Monitor>, theme: &GreeterTheme) {
    let win = gtk::ApplicationWindow::builder().application(app).decorated(false).build();
    win.add_css_class("cls-greeter-bg");
    configure_fullscreen_layer(&win, monitor, Layer::Background, "cls-greeter-bg");
    win.set_keyboard_mode(KeyboardMode::None);

    if !theme.wallpaper.is_empty() {
        let pic = gtk::Picture::for_filename(&theme.wallpaper);
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_hexpand(true);
        pic.set_vexpand(true);
        win.set_child(Some(&pic));
    }
    win.present();
}

fn spawn_ambient_window(app: &gtk::Application, monitor: &gdk::Monitor, theme: &GreeterTheme) {
    let win = gtk::ApplicationWindow::builder().application(app).decorated(false).build();
    win.add_css_class("cls-greeter");
    configure_fullscreen_layer(&win, Some(monitor), Layer::Top, "cls-greeter-ambient");
    win.set_keyboard_mode(KeyboardMode::None);

    let vbox = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .spacing(4)
        .build();
    let clock = gtk::Label::builder().css_classes(["greeter-clock"]).build();
    let date = gtk::Label::builder().css_classes(["greeter-date"]).build();
    vbox.append(&clock);
    vbox.append(&date);
    win.set_child(Some(&vbox));

    attach_clock(&clock, &date, theme.clock_format.clone(), theme.date_format.clone());
    win.present();
}

fn spawn_login_window(app: &gtk::Application, monitor: Option<&gdk::Monitor>, opts: &Rc<GreeterOptions>) {
    let win = gtk::ApplicationWindow::builder().application(app).decorated(false).build();
    win.add_css_class("cls-greeter");
    win.add_css_class("entering");
    configure_fullscreen_layer(&win, monitor, Layer::Top, "cls-greeter");
    win.set_keyboard_mode(KeyboardMode::Exclusive);

    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["greeter-root"])
        .hexpand(true)
        .vexpand(true)
        .build();

    // ---- Top bar: hostname + preview badge + session picker ----
    let topbar = gtk::CenterBox::builder().css_classes(["greeter-topbar"]).hexpand(true).build();

    let host_box = gtk::Box::builder().spacing(8).css_classes(["greeter-pill"]).valign(gtk::Align::Center).build();
    host_box.append(&gtk::Image::from_icon_name("computer-symbolic"));
    host_box.append(&gtk::Label::builder().label(hostname()).css_classes(["greeter-hostname"]).build());
    topbar.set_start_widget(Some(&host_box));

    if opts.preview {
        let badge = gtk::Label::builder()
            .label("Preview mode — press Esc to close")
            .css_classes(["greeter-preview-badge"])
            .valign(gtk::Align::Center)
            .build();
        topbar.set_center_widget(Some(&badge));
    }

    let session_names: Vec<&str> = opts.sessions.iter().map(|s| s.name.as_str()).collect();
    let session_model = gtk::StringList::new(&session_names);
    let session_dd = gtk::DropDown::builder()
        .model(&session_model)
        .css_classes(["greeter-dropdown"])
        .valign(gtk::Align::Center)
        .tooltip_text("Desktop session")
        .build();
    let initial_session_idx = opts
        .sessions
        .iter()
        .position(|s| s.id == opts.state.last_session || s.name == opts.state.last_session)
        .unwrap_or(0);
    session_dd.set_selected(initial_session_idx as u32);
    topbar.set_end_widget(Some(&session_dd));
    root.append(&topbar);

    // ---- Center: big clock + frosted login card ----
    let center = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .vexpand(true)
        .spacing(4)
        .build();

    let clock = gtk::Label::builder().css_classes(["greeter-clock"]).build();
    let date = gtk::Label::builder().css_classes(["greeter-date"]).build();
    attach_clock(&clock, &date, opts.theme.clock_format.clone(), opts.theme.date_format.clone());
    center.append(&clock);
    center.append(&date);

    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .halign(gtk::Align::Center)
        .css_classes(["greeter-card"])
        .build();

    // Avatar + user selector
    let avatar_holder = gtk::Box::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(["greeter-avatar"])
        .build();
    card.append(&avatar_holder);

    let initial_user_idx = opts
        .users
        .iter()
        .position(|u| u.username == opts.state.last_user)
        .unwrap_or(0);

    let user_title = gtk::Label::builder().css_classes(["greeter-username"]).halign(gtk::Align::Center).build();
    let user_handle = gtk::Label::builder().css_classes(["greeter-user-handle"]).halign(gtk::Align::Center).build();
    let manual_user_entry = gtk::Entry::builder()
        .placeholder_text("Username")
        .css_classes(["greeter-password"])
        .visible(opts.users.is_empty())
        .build();

    let user_dd = if opts.users.len() > 1 {
        let labels: Vec<String> = opts
            .users
            .iter()
            .map(|u| {
                if u.display_name == u.username {
                    u.username.clone()
                } else {
                    format!("{} ({})", u.display_name, u.username)
                }
            })
            .collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let dd = gtk::DropDown::builder()
            .model(&gtk::StringList::new(&refs))
            .selected(initial_user_idx as u32)
            .halign(gtk::Align::Center)
            .css_classes(["greeter-dropdown"])
            .build();
        card.append(&dd);
        Some(dd)
    } else {
        card.append(&user_title);
        card.append(&user_handle);
        card.append(&manual_user_entry);
        None
    };

    let render_user = {
        let avatar_holder = avatar_holder.clone();
        let user_title = user_title.clone();
        let user_handle = user_handle.clone();
        let users = opts.users.clone();
        move |idx: usize| {
            while let Some(child) = avatar_holder.first_child() {
                avatar_holder.remove(&child);
            }
            if let Some(u) = users.get(idx) {
                if let Some(path) = &u.avatar {
                    let pic = gtk::Picture::for_filename(path);
                    pic.set_content_fit(gtk::ContentFit::Cover);
                    pic.set_size_request(72, 72);
                    pic.add_css_class("greeter-avatar-pic");
                    avatar_holder.append(&pic);
                } else {
                    let lbl = gtk::Label::builder()
                        .label(u.initial())
                        .hexpand(true)
                        .vexpand(true)
                        .halign(gtk::Align::Center)
                        .valign(gtk::Align::Center)
                        .build();
                    avatar_holder.append(&lbl);
                }
                user_title.set_text(&u.display_name);
                user_handle.set_text(&format!("@{}", u.username));
                user_handle.set_visible(u.display_name != u.username);
            } else {
                let icon = gtk::Image::builder()
                    .icon_name("avatar-default-symbolic")
                    .pixel_size(36)
                    .hexpand(true)
                    .vexpand(true)
                    .halign(gtk::Align::Center)
                    .valign(gtk::Align::Center)
                    .build();
                avatar_holder.append(&icon);
                user_title.set_visible(false);
                user_handle.set_visible(false);
            }
        }
    };
    render_user(initial_user_idx);
    if let Some(dd) = &user_dd {
        let render_user = render_user.clone();
        dd.connect_selected_notify(move |d| render_user(d.selected() as usize));
    }

    // Password / PAM response input
    let password_entry = gtk::PasswordEntry::builder()
        .placeholder_text("Password")
        .show_peek_icon(true)
        .css_classes(["greeter-password"])
        .hexpand(true)
        .build();
    let visible_entry = gtk::Entry::builder()
        .placeholder_text("Response")
        .css_classes(["greeter-password"])
        .hexpand(true)
        .visible(false)
        .build();
    card.append(&password_entry);
    card.append(&visible_entry);

    let caps_label = gtk::Label::builder()
        .label("Caps Lock is on")
        .css_classes(["greeter-caps"])
        .halign(gtk::Align::Center)
        .visible(false)
        .build();
    card.append(&caps_label);

    let submit_btn = gtk::Button::builder()
        .label("Sign in")
        .css_classes(["greeter-submit"])
        .hexpand(true)
        .build();
    card.append(&submit_btn);

    let status_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    let spinner = gtk::Spinner::builder()
        .css_classes(["greeter-spinner"])
        .spinning(false)
        .visible(false)
        .build();
    let status_label = gtk::Label::builder()
        .css_classes(["greeter-status"])
        .halign(gtk::Align::Center)
        .wrap(true)
        .max_width_chars(38)
        .build();
    status_row.append(&spinner);
    status_row.append(&status_label);
    card.append(&status_row);

    center.append(&card);
    root.append(&center);

    // ---- Bottom bar: power actions ----
    let powerbar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .halign(gtk::Align::Center)
        .spacing(12)
        .css_classes(["greeter-powerbar"])
        .build();
    for action in [PowerAction::Suspend, PowerAction::Reboot, PowerAction::PowerOff] {
        powerbar.append(&power_button(action, opts.preview, &status_label));
    }
    root.append(&powerbar);
    win.set_child(Some(&root));

    // ---- Background greetd worker thread (only started in live mode) ----
    let (req_tx, res_rx) = if opts.preview {
        (None, None)
    } else {
        let (rtx, rrx) = mpsc::channel::<AuthRequest>();
        let (stx, srx) = mpsc::channel::<AuthResult>();
        thread::spawn(move || auth_worker(rrx, stx));
        (Some(rtx), Some(Rc::new(RefCell::new(srx))))
    };

    let busy = Rc::new(Cell::new(false));
    let in_challenge = Rc::new(Cell::new(false));

    let current_username: Rc<dyn Fn() -> String> = {
        let users = opts.users.clone();
        let user_dd = user_dd.clone();
        let manual = manual_user_entry.clone();
        Rc::new(move || {
            if users.is_empty() {
                manual.text().trim().to_owned()
            } else {
                let idx = user_dd.as_ref().map(|d| d.selected() as usize).unwrap_or(0);
                users.get(idx).map(|u| u.username.clone()).unwrap_or_default()
            }
        })
    };

    let current_session: Rc<dyn Fn() -> Session> = {
        let sessions = opts.sessions.clone();
        let dd = session_dd.clone();
        Rc::new(move || {
            let idx = dd.selected() as usize;
            sessions.get(idx).or_else(|| sessions.first()).cloned().unwrap()
        })
    };

    let do_submit: Rc<dyn Fn()> = {
        let app = app.clone();
        let win = win.clone();
        let password_entry = password_entry.clone();
        let visible_entry = visible_entry.clone();
        let submit_btn = submit_btn.clone();
        let spinner = spinner.clone();
        let status_label = status_label.clone();
        let busy = busy.clone();
        let in_challenge = in_challenge.clone();
        let current_username = current_username.clone();
        let current_session = current_session.clone();
        let preview = opts.preview;
        let req_tx = req_tx.clone();
        let res_rx = res_rx.clone();

        Rc::new(move || {
            if busy.get() {
                return;
            }
            let username = current_username();
            if username.is_empty() {
                set_error(&status_label, &password_entry, "Enter a username first");
                return;
            }
            let session = current_session();
            let secret = if WidgetExt::is_visible(&visible_entry) {
                visible_entry.text().to_string()
            } else {
                password_entry.text().to_string()
            };

            if preview {
                if secret.is_empty() {
                    set_error(&status_label, &password_entry, "Enter any password to test login");
                    return;
                }
                password_entry.remove_css_class("error");
                status_label.remove_css_class("error");
                spinner.set_visible(true);
                spinner.start();
                status_label.set_text(&format!("Preview: starting {} as {username}…", session.name));
                submit_btn.set_sensitive(false);
                win.add_css_class("leaving");
                let app2 = app.clone();
                glib::timeout_add_local_once(Duration::from_millis(320), move || app2.quit());
                return;
            }

            let Some(tx) = &req_tx else { return };
            busy.set(true);
            submit_btn.set_sensitive(false);
            submit_btn.set_label("Signing in…");
            password_entry.set_sensitive(false);
            visible_entry.set_sensitive(false);
            password_entry.remove_css_class("error");
            status_label.remove_css_class("error");
            spinner.set_visible(true);
            spinner.start();
            status_label.set_text("Authenticating…");

            let launch_cmd = silent_session_cmd(&session.exec);
            let req = if in_challenge.get() {
                AuthRequest::Answer { response: secret, cmd: launch_cmd, env: session.env() }
            } else {
                AuthRequest::Login {
                    username: username.clone(),
                    password: secret,
                    cmd: launch_cmd,
                    env: session.env(),
                }
            };
            if tx.send(req).is_err() {
                busy.set(false);
                spinner.stop();
                spinner.set_visible(false);
                restore_inputs(&submit_btn, &password_entry, &visible_entry, false);
                set_error(&status_label, &password_entry, "Lost connection to greetd");
                return;
            }

            if let Some(rx) = &res_rx {
                let rx = rx.clone();
                let app = app.clone();
                let win = win.clone();
                let busy = busy.clone();
                let in_challenge = in_challenge.clone();
                let submit_btn = submit_btn.clone();
                let spinner = spinner.clone();
                let password_entry = password_entry.clone();
                let visible_entry = visible_entry.clone();
                let status_label = status_label.clone();
                let session_id = session.id.clone();

                glib::timeout_add_local(Duration::from_millis(25), move || {
                    let msg = match rx.borrow().try_recv() {
                        Ok(m) => m,
                        Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            AuthResult::TransportError("greetd worker stopped".into())
                        }
                    };
                    busy.set(false);
                    match msg {
                        AuthResult::Outcome(LoginOutcome::Started) => {
                            GreeterState { last_user: username.clone(), last_session: session_id.clone() }.save();
                            status_label.set_text("Starting session…");
                            win.add_css_class("leaving");
                            let app2 = app.clone();
                            glib::timeout_add_local_once(Duration::from_millis(240), move || app2.quit());
                        }
                        AuthResult::Outcome(LoginOutcome::Challenge { secret, prompt, info }) => {
                            spinner.stop();
                            spinner.set_visible(false);
                            in_challenge.set(true);
                            password_entry.set_text("");
                            visible_entry.set_text("");
                            restore_inputs(&submit_btn, &password_entry, &visible_entry, !secret);
                            let prompt_clean = prompt.trim().trim_end_matches(':');
                            if secret {
                                password_entry.set_placeholder_text(Some(if prompt_clean.is_empty() {
                                    "Password"
                                } else {
                                    prompt_clean
                                }));
                                password_entry.grab_focus();
                            } else {
                                visible_entry.set_placeholder_text(Some(if prompt_clean.is_empty() {
                                    "Response"
                                } else {
                                    prompt_clean
                                }));
                                visible_entry.grab_focus();
                            }
                            status_label.remove_css_class("error");
                            status_label.set_text(info.as_deref().unwrap_or(prompt.trim()));
                        }
                        AuthResult::Outcome(LoginOutcome::Failed { message, .. }) => {
                            spinner.stop();
                            spinner.set_visible(false);
                            in_challenge.set(false);
                            password_entry.set_text("");
                            visible_entry.set_text("");
                            password_entry.set_placeholder_text(Some("Password"));
                            restore_inputs(&submit_btn, &password_entry, &visible_entry, false);
                            set_error(&status_label, &password_entry, &message);
                            password_entry.grab_focus();
                        }
                        AuthResult::TransportError(err) => {
                            spinner.stop();
                            spinner.set_visible(false);
                            in_challenge.set(false);
                            restore_inputs(&submit_btn, &password_entry, &visible_entry, false);
                            set_error(&status_label, &password_entry, &err);
                            password_entry.grab_focus();
                        }
                    }
                    glib::ControlFlow::Break
                });
            }
        })
    };

    {
        let s = do_submit.clone();
        password_entry.connect_activate(move |_| s());
    }
    {
        let s = do_submit.clone();
        visible_entry.connect_activate(move |_| s());
    }
    {
        let s = do_submit.clone();
        submit_btn.connect_clicked(move |_| s());
    }

    // Keyboard controller: Escape to close preview / reset challenge + Caps Lock detection
    let keys = gtk::EventControllerKey::new();
    {
        let app = app.clone();
        let preview = opts.preview;
        let caps_label = caps_label.clone();
        let password_entry = password_entry.clone();
        let visible_entry = visible_entry.clone();
        let submit_btn = submit_btn.clone();
        let status_label = status_label.clone();
        let in_challenge = in_challenge.clone();
        let req_tx = req_tx.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            let mut caps = state.contains(gdk::ModifierType::LOCK_MASK);
            if key == gdk::Key::Caps_Lock {
                caps = !caps;
            }
            caps_label.set_visible(caps);

            if key == gdk::Key::Escape {
                if preview {
                    app.quit();
                } else {
                    if in_challenge.replace(false) {
                        if let Some(tx) = &req_tx {
                            let _ = tx.send(AuthRequest::Cancel);
                        }
                    }
                    password_entry.set_text("");
                    visible_entry.set_text("");
                    password_entry.set_placeholder_text(Some("Password"));
                    restore_inputs(&submit_btn, &password_entry, &visible_entry, false);
                    password_entry.remove_css_class("error");
                    status_label.remove_css_class("error");
                    status_label.set_text("");
                    password_entry.grab_focus();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(keys);

    win.present();

    let win_enter = win.downgrade();
    glib::timeout_add_local_once(Duration::from_millis(16), move || {
        if let Some(w) = win_enter.upgrade() {
            w.remove_css_class("entering");
        }
    });

    let focus_target = if opts.users.is_empty() {
        manual_user_entry.upcast::<gtk::Widget>()
    } else {
        password_entry.upcast::<gtk::Widget>()
    };
    glib::idle_add_local_once(move || {
        focus_target.grab_focus();
    });
}

fn auth_worker(rx: mpsc::Receiver<AuthRequest>, tx: mpsc::Sender<AuthResult>) {
    let mut active_client: Option<GreetdClient> = None;
    for req in rx {
        match req {
            AuthRequest::Cancel => {
                if let Some(mut c) = active_client.take() {
                    c.cancel();
                }
            }
            AuthRequest::Login { username, password, cmd, env } => {
                if let Some(mut old) = active_client.take() {
                    old.cancel();
                }
                let mut client = match GreetdClient::connect_env() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tx.send(AuthResult::TransportError(e.to_string()));
                        continue;
                    }
                };
                match client.login_with_password(&username, &password, &cmd, &env) {
                    Ok(outcome) => {
                        if matches!(outcome, LoginOutcome::Challenge { .. }) {
                            active_client = Some(client);
                        }
                        let _ = tx.send(AuthResult::Outcome(outcome));
                    }
                    Err(e) => {
                        let _ = tx.send(AuthResult::TransportError(e.to_string()));
                    }
                }
            }
            AuthRequest::Answer { response, cmd, env } => {
                let Some(mut client) = active_client.take() else {
                    let _ = tx.send(AuthResult::TransportError("No active PAM session".into()));
                    continue;
                };
                match client.answer_challenge(&response, &cmd, &env) {
                    Ok(outcome) => {
                        if matches!(outcome, LoginOutcome::Challenge { .. }) {
                            active_client = Some(client);
                        }
                        let _ = tx.send(AuthResult::Outcome(outcome));
                    }
                    Err(e) => {
                        let _ = tx.send(AuthResult::TransportError(e.to_string()));
                    }
                }
            }
        }
    }
}

fn restore_inputs(
    submit_btn: &gtk::Button,
    password_entry: &gtk::PasswordEntry,
    visible_entry: &gtk::Entry,
    show_visible: bool,
) {
    submit_btn.set_sensitive(true);
    submit_btn.set_label("Sign in");
    password_entry.set_sensitive(true);
    visible_entry.set_sensitive(true);
    WidgetExt::set_visible(password_entry, !show_visible);
    WidgetExt::set_visible(visible_entry, show_visible);
}

fn set_error(status: &gtk::Label, entry: &gtk::PasswordEntry, message: &str) {
    entry.add_css_class("error");
    status.add_css_class("error");
    status.set_text(message);
}

fn power_button(action: PowerAction, preview: bool, status: &gtk::Label) -> gtk::Button {
    let content = gtk::Box::builder().spacing(8).halign(gtk::Align::Center).build();
    content.append(&gtk::Image::from_icon_name(action.icon()));
    let lbl = gtk::Label::new(Some(action.label()));
    content.append(&lbl);

    let btn = gtk::Button::builder()
        .child(&content)
        .css_classes(["greeter-power-btn"])
        .build();

    let needs_confirm = matches!(action, PowerAction::Reboot | PowerAction::PowerOff);
    let armed = Rc::new(Cell::new(false));
    let status = status.clone();

    btn.connect_clicked(move |b| {
        if preview {
            status.remove_css_class("error");
            status.set_text(&format!("Preview: would trigger {}", action.label()));
            return;
        }
        if needs_confirm && !armed.get() {
            armed.set(true);
            b.add_css_class("armed");
            lbl.set_text(&format!("Confirm {}", action.label().to_lowercase()));
            let armed2 = armed.clone();
            let b_weak = b.downgrade();
            let lbl_weak = lbl.downgrade();
            glib::timeout_add_local_once(Duration::from_secs(4), move || {
                armed2.set(false);
                if let Some(b) = b_weak.upgrade() {
                    b.remove_css_class("armed");
                }
                if let Some(l) = lbl_weak.upgrade() {
                    l.set_text(action.label());
                }
            });
            return;
        }
        armed.set(false);
        b.remove_css_class("armed");
        lbl.set_text(action.label());
        if let Err(err) = power::trigger(action) {
            status.add_css_class("error");
            status.set_text(&err);
        }
    });
    btn
}

fn attach_clock(clock: &gtk::Label, date: &gtk::Label, clock_fmt: String, date_fmt: String) {
    let update = {
        let clock = clock.downgrade();
        let date = date.downgrade();
        move || {
            let (Some(clock), Some(date)) = (clock.upgrade(), date.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            if let Ok(now) = glib::DateTime::now_local() {
                if let Ok(s) = now.format(&clock_fmt) {
                    clock.set_text(&s);
                }
                if let Ok(s) = now.format(&date_fmt) {
                    date.set_text(&s);
                }
            }
            glib::ControlFlow::Continue
        }
    };
    update();
    glib::timeout_add_seconds_local(1, update);
}

fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| glib::host_name().to_string())
}

/// Clear VT1, hide the blinking TTY cursor, and silence compositor stdout/stderr to the
/// raw console via `cls-greeter --exec-silent` (no shell quoting, so it works with both
/// `greetd`'s `source_profile = true` and `source_profile = false`).
fn silent_session_cmd(cmd: &[String]) -> Vec<String> {
    let Ok(exe) = std::env::current_exe() else {
        return cmd.to_vec();
    };
    silent_session_cmd_with(&exe.to_string_lossy(), cmd)
}

fn silent_session_cmd_with(exe: &str, cmd: &[String]) -> Vec<String> {
    if cmd.is_empty() {
        return Vec::new();
    }
    let safe_token = |s: &str| {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-:@+=,".contains(&b))
    };
    if !safe_token(exe) || !cmd.iter().all(|s| safe_token(s)) {
        return cmd.to_vec();
    }
    let mut out = Vec::with_capacity(cmd.len() + 2);
    out.push(exe.to_owned());
    out.push("--exec-silent".into());
    out.extend(cmd.iter().cloned());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_session_command_silently() {
        let wrapped = silent_session_cmd_with("/usr/local/bin/cls-greeter", &["/usr/bin/start-hyprland".into()]);
        assert_eq!(wrapped, vec!["/usr/local/bin/cls-greeter", "--exec-silent", "/usr/bin/start-hyprland"]);
        // Tokens with spaces/shell metachars fall back untouched.
        let unsafe_cmd = vec!["/usr/bin/env".into(), "FOO=bar baz".into(), "start-hyprland".into()];
        assert_eq!(silent_session_cmd_with("/usr/local/bin/cls-greeter", &unsafe_cmd), unsafe_cmd);
    }
}
