//! CLS Greeter — a fast, low-memory GTK4 login greeter for `greetd` + Hyprland.

mod ipc;
mod power;
mod sessions;
mod theme;
mod ui;
mod users;

use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;

const HELP: &str = "\
cls-greeter — Coasting Larp Shell login greeter for greetd

USAGE:
    cls-greeter [--preview] [--config PATH]

OPTIONS:
    --preview       Run as a fullscreen preview inside your current Wayland session (Esc closes)
    --config PATH   Load theme TOML from PATH instead of /var/cache/cls-greeter/theme.toml
    -V, --version   Print version
    -h, --help      Print this help
";

fn main() -> ExitCode {
    let mut preview = false;
    let mut config_path: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--preview" => preview = true,
            "--config" => {
                let Some(p) = args.next() else {
                    eprintln!("cls-greeter: --config requires a path");
                    return ExitCode::from(2);
                };
                config_path = Some(PathBuf::from(p));
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("cls-greeter {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("cls-greeter: unknown argument {other:?}\n\n{HELP}");
                return ExitCode::from(2);
            }
        }
    }

    if !preview && std::env::var_os("GREETD_SOCK").is_none() {
        eprintln!("cls-greeter: GREETD_SOCK is not set. Run under greetd, or pass --preview.");
        return ExitCode::FAILURE;
    }

    let theme = theme::GreeterTheme::load(config_path.as_deref(), preview);
    let users = users::discover();
    let sessions = sessions::discover();
    let state = users::GreeterState::load();
    let opts = Rc::new(ui::GreeterOptions { preview, theme, users, sessions, state });

    let app = gtk::Application::builder()
        .application_id("dev.cls.Greeter")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| {
        ui::build(app, opts.clone());
    });
    // Pass empty argv to GTK so our CLI flags aren't rejected by GApplication.
    let code = app.run_with_args::<&str>(&[]);
    if code == gtk::glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
