//! Which environment puts an app on the discrete graphics card. Asks switcheroo-control
//! (what GNOME uses) once, on the first launch that needs it.

use std::cell::OnceCell;

use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::{Props, prop};

thread_local! {
    /// None: switcheroo-control is not running, or there is only one GPU.
    static DISCRETE: OnceCell<Option<Vec<(String, String)>>> = const { OnceCell::new() };
}

/// Environment variables for the discrete GPU, if the system has one besides the default.
pub fn discrete_env() -> Option<Vec<(String, String)>> {
    DISCRETE.with(|d| d.get_or_init(query).clone())
}

/// What to set when the user asked for the discrete GPU: switcheroo's answer, or the Mesa
/// variable that works on most hybrid laptops.
pub fn discrete_env_or_default() -> Vec<(String, String)> {
    discrete_env().unwrap_or_else(|| vec![("DRI_PRIME".into(), "1".into())])
}

fn query() -> Option<Vec<(String, String)>> {
    let conn = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok()?;
    let reply = conn
        .call_sync(
            Some("net.hadess.SwitcherooControl"),
            "/net/hadess/SwitcherooControl",
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&("net.hadess.SwitcherooControl", "GPUs").to_variant()),
            Some(glib::VariantTy::new("(v)").expect("valid type")),
            gio::DBusCallFlags::NO_AUTO_START,
            1000,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let gpus = reply.child_value(0).as_variant()?.get::<Vec<Props>>()?;
    pick(&gpus)
}

/// The first GPU that is not the default one (switcheroo lists the default first).
fn pick(gpus: &[Props]) -> Option<Vec<(String, String)>> {
    let gpu = gpus.iter().find(|g| !prop::<bool>(g, "Default").unwrap_or(false))?;
    // A flat list: name, value, name, value, ...
    let flat = prop::<Vec<String>>(gpu, "Environment")?;
    let env: Vec<(String, String)> = flat.chunks_exact(2).map(|p| (p[0].clone(), p[1].clone())).collect();
    (!env.is_empty()).then_some(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_non_default_gpu() {
        let gpu = |default: bool, env: &[&str]| -> Props {
            [
                ("Default".to_owned(), default.to_variant()),
                ("Environment".to_owned(), env.iter().map(|s| s.to_string()).collect::<Vec<_>>().to_variant()),
            ]
            .into()
        };
        let gpus = [gpu(true, &[]), gpu(false, &["DRI_PRIME", "pci-0000_01_00_0", "__GLX_VENDOR_LIBRARY_NAME", "mesa"])];
        assert_eq!(
            pick(&gpus),
            Some(vec![("DRI_PRIME".into(), "pci-0000_01_00_0".into()), ("__GLX_VENDOR_LIBRARY_NAME".into(), "mesa".into())])
        );
        assert_eq!(pick(&gpus[..1]), None);
    }
}
