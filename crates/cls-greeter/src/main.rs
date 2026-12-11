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
            "--exec-silent" => {
                let cmd: Vec<String> = args.collect();
                return exec_silent(&cmd);
            }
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

    if let Some(icd_files) = cls_config::preferred_igpu_vulkan_icd_files() {
        // SAFETY: called before GTK or any other thread is started.
        unsafe { std::env::set_var("VK_DRIVER_FILES", icd_files) };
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

/// Clear VT1, hide the blinking console cursor, silence stdout/stderr to `/dev/null`,
/// and `exec` the target desktop session in-place. Used by `cls-greeter` so `greetd`
/// never splits shell syntax when `source_profile = true`.
fn exec_silent(cmd: &[String]) -> ExitCode {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let Some((prog, rest)) = cmd.split_first() else {
        eprintln!("cls-greeter: --exec-silent requires a command");
        return ExitCode::from(2);
    };
    let _ = std::io::stdout().write_all(b"\x1b[2J\x1b[H\x1b[?25l");
    let _ = std::io::stdout().flush();

    if let Ok(devnull) = std::fs::OpenOptions::new().write(true).open("/dev/null") {
        let fd = devnull.as_raw_fd();
        unsafe extern "C" {
            fn dup2(oldfd: i32, newfd: i32) -> i32;
        }
        unsafe {
            dup2(fd, 1);
            dup2(fd, 2);
        }
    }

    let err = std::process::Command::new(prog).args(rest).exec();
    eprintln!("cls-greeter: failed to exec {prog}: {err}");
    ExitCode::FAILURE
}
