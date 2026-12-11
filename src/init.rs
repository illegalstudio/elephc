//! Purpose:
//! Implements `elephc init`: writes a documented `elephc.toml` template.
//!
//! Called from:
//! - `crate::entry::run()` for the `init` command.
//!
//! Key details:
//! - Never overwrites an existing manifest unless `--force` was passed.
//! - The template contains only valid TOML; every optional setting is commented.

use std::path::Path;

use crate::terminal_style::{self, Glyph, Role};

/// Default manifest written when `elephc init` is given no path.
pub(crate) const DEFAULT_MANIFEST: &str = "elephc.toml";

/// Template comments and tables for a fresh project manifest.
pub(crate) const TEMPLATE: &str = r#"# elephc project manifest.
# Every build under this directory reads the nearest elephc.toml.
#
# [ini] bakes PHP INI directives into the executable. A command-line --ini wins.
[ini]
# memory_limit = "128M"
# opcache.enable_cli = true

# [monitoring] embeds the profiler; [apm] embeds transaction monitoring.
# [monitoring]
# enabled = true
#
# [apm]
# enabled = true

# [budgets] holds the assertions `elephc monitor` checks against a capture.
# [budgets]
# rules = ["calls:build <= 1000"]
"#;

/// Writes the template to `path`, refusing an existing file unless `force` is set.
pub(crate) fn run(path: &str, force: bool) -> i32 {
    let path = Path::new(path);
    if path.exists() && !force {
        eprintln!(
            "{} {} already exists; pass --force to overwrite it",
            terminal_style::paint_err(Role::Error, terminal_style::glyph(Glyph::Cross)),
            path.display()
        );
        return 1;
    }
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        if let Err(error) = std::fs::create_dir_all(parent) {
            eprintln!(
                "{} cannot create {}: {error}",
                terminal_style::paint_err(Role::Error, terminal_style::glyph(Glyph::Cross)),
                parent.display()
            );
            return 1;
        }
    }
    match std::fs::write(path, TEMPLATE) {
        Ok(()) => {
            println!(
                "{} Created {}",
                terminal_style::paint(Role::Success, terminal_style::glyph(Glyph::Check)),
                path.display()
            );
            0
        }
        Err(error) => {
            eprintln!(
                "{} cannot write {}: {error}",
                terminal_style::paint_err(Role::Error, terminal_style::glyph(Glyph::Cross)),
                path.display()
            );
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The template parses as TOML and owns the expected tables.
    #[test]
    fn template_is_valid_toml() {
        let document: toml::Table = toml::from_str(TEMPLATE).expect("valid template TOML");
        assert!(document.contains_key("ini"));
    }

    /// Every commented example can be uncommented together and still parse as TOML.
    #[test]
    fn uncommented_examples_are_valid_toml() {
        let examples: Vec<&str> = TEMPLATE
            .lines()
            .filter_map(|line| {
                let content = line.strip_prefix("# ").unwrap_or(line);
                ((content.starts_with('[') && content.ends_with(']')) || content.contains('='))
                    .then_some(content)
            })
            .collect();
        let document: toml::Table =
            toml::from_str(&examples.join("\n")).expect("uncommented examples must be valid TOML");
        assert!(document.contains_key("budgets"));
        assert_eq!(
            document["budgets"]["rules"]
                .as_array()
                .expect("budgets rules array"),
            &vec![toml::Value::String("calls:build <= 1000".to_string())]
        );
    }

    /// An existing manifest is protected unless force is requested.
    #[test]
    fn existing_manifest_requires_force() {
        let root = std::env::temp_dir().join(format!("elephc-init-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("create fixture");
        let path = root.join("elephc.toml");
        std::fs::write(&path, "keep me").expect("write fixture");
        assert_eq!(run(path.to_str().unwrap(), false), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep me");
        assert_eq!(run(path.to_str().unwrap(), true), 0);
        assert!(std::fs::read_to_string(&path).unwrap().contains("[ini]"));
        let _ = std::fs::remove_dir_all(root);
    }
}
