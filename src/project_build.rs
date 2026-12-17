//! Purpose:
//! Reads the `[build]` table of the project's `elephc.toml`: `with = ["eval", "curl", ...]`, the
//! manifest spelling of the `--with-<name>` flags, so a project states once which capabilities
//! its builds carry (the interpreter above all) instead of repeating the flags on every command.
//!
//! Called from:
//! - `crate::entry::run` on the compile path, right after the command line is parsed, as
//!   `[ini]` and `[monitoring]` are.
//!
//! Key details:
//! - The manifest is the one `[ini]` uses, found the same way: the nearest `elephc.toml` walking
//!   up from the entry file's directory.
//! - Every name is validated like the CLI validates `--with-<name>`; an unknown one is an error
//!   listing nothing silently dropped. `web`, `apm` and `monitoring` have tables or flags of
//!   their own and are refused here with a pointer to them.
//! - Adding a name only ever adds a capability: the command line cannot remove one.

use std::path::Path;

use serde::Deserialize;

/// `[build]`: what every build of the project carries.
#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct BuildTable {
    /// Capability names, as `--with-<name>` spells them.
    with: Option<Vec<String>>,
}

/// Parses the `[build]` table of one manifest's text into validated capability names.
pub(crate) fn parse(text: &str) -> Result<Vec<String>, String> {
    let document: toml::Table = toml::from_str(text).map_err(|error| format!("invalid TOML: {error}"))?;
    let Some(value) = document.get("build") else {
        return Ok(Vec::new());
    };
    let table: BuildTable = value.clone().try_into().map_err(|error| format!("[build]: {error}"))?;
    let mut names = Vec::new();
    for name in table.with.unwrap_or_default() {
        match name.as_str() {
            "web" => return Err("[build] with: `web` is a build mode, not a capability: pass `--web`".to_string()),
            "apm" | "monitoring" => {
                return Err(format!("[build] with: `{name}` is configured by the [{name}] table"));
            }
            _ if crate::cli::with_flag_is_known(&name) => {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            _ => {
                return Err(format!(
                    "[build] with: unknown capability `{name}`: expected one of: {}",
                    crate::cli::with_flag_names().join(", ")
                ));
            }
        }
    }
    Ok(names)
}

/// The capabilities the nearest `elephc.toml` above `source` asks for, or none without a
/// manifest. An unreadable or invalid manifest is an error, as for `[ini]`.
pub(crate) fn project_capabilities(source: &Path) -> Result<Vec<String>, String> {
    let directory = source.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if std::fs::canonicalize(directory).is_err() {
        return Ok(Vec::new());
    }
    let Some(project) = crate::native_deps::discover_for_source(source).map_err(|error| error.to_string())? else {
        return Ok(Vec::new());
    };
    let text = std::fs::read_to_string(&project.manifest)
        .map_err(|error| format!("cannot read {}: {error}", project.manifest.display()))?;
    parse(&text).map_err(|message| format!("{}: {message}", project.manifest.display()))
}

/// Adds the manifest's capabilities to the build: each joins `with_crates`, and `eval` links the
/// interpreter, exactly as `--with-eval` does.
pub(crate) fn apply_to_build(config: &mut crate::cli::CliConfig) -> Result<(), String> {
    for name in project_capabilities(Path::new(&config.filename))? {
        if name == "eval" {
            config.no_interpreter = false;
        }
        config.with_crates.insert(name);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse;

    /// `with` names validate like the CLI flags and keep their order without duplicates.
    #[test]
    fn with_names_are_validated_like_the_cli_flags() {
        assert_eq!(parse("[build]\nwith = [\"eval\", \"curl\", \"eval\"]\n").unwrap(), ["eval", "curl"]);
        assert!(parse("[ini]\nx = 1\n").unwrap().is_empty());
        assert!(parse("[build]\nwith = [\"nonesuch\"]\n").unwrap_err().contains("unknown capability"));
        assert!(parse("[build]\nwith = [\"web\"]\n").unwrap_err().contains("--web"));
        assert!(parse("[build]\nwith = [\"apm\"]\n").unwrap_err().contains("[apm]"));
        assert!(parse("[build]\nwidth = []\n").is_err());
    }
}
