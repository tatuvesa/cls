//! `examples/config.toml` documents every option with its default value. These tests keep
//! it that way: a personal or test config pasted over it, or an option added without a
//! line in the example, fails here.

use std::collections::BTreeSet;
use std::path::Path;

use cls_config::{Config, toml};

const EXAMPLE: &str = include_str!("../../../examples/config.toml");

#[test]
fn example_holds_the_defaults() {
    let (config, _) = Config::from_toml(EXAMPLE, Path::new("examples/config.toml")).expect("example parses");
    assert!(
        config == Config::default(),
        "examples/config.toml has values that are not the defaults; it should list the defaults only"
    );
}

#[test]
fn example_lists_every_option() {
    let example: toml::Value = toml::from_str(EXAMPLE).unwrap();
    let defaults: toml::Value = toml::from_str(&Config::default().to_toml().unwrap()).unwrap();
    let (mut have, mut want) = (BTreeSet::new(), BTreeSet::new());
    keys(&example, "", &mut have);
    keys(&defaults, "", &mut want);
    let missing: Vec<_> = want.difference(&have).collect();
    assert!(missing.is_empty(), "examples/config.toml lacks these options (add them with their defaults): {missing:?}");
}

/// Dotted paths of every value; empty lists and tables (docks, window_rules, apps, ...)
/// are documented as commented examples instead, so they don't count.
fn keys(value: &toml::Value, path: &str, out: &mut BTreeSet<String>) {
    match value {
        toml::Value::Table(t) => {
            for (k, v) in t {
                keys(v, &if path.is_empty() { k.clone() } else { format!("{path}.{k}") }, out);
            }
        }
        toml::Value::Array(a) if a.iter().all(toml::Value::is_table) => {
            for v in a {
                keys(v, &format!("{path}[]"), out);
            }
        }
        _ => {
            out.insert(path.to_owned());
        }
    }
}
