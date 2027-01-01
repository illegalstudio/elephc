//! Purpose:
//! The `elephc bridges` command: fetch, locate, list and prune bridge bundles, and the
//! release workflow's `pack` and `index` steps.
//!
//! Called from:
//! - `crate::cli::parse_args` (parsing) and `crate::entry::run` (execution).
//!
//! Key details:
//! - `fetch`, `path` and `prune` read `ELEPHC_BRIDGE_CACHE`, `ELEPHC_BRIDGE_BUNDLE_URL` and
//!   `ELEPHC_BRIDGE_OFFLINE`, the same settings a compilation uses.
//! - Results go to stdout, one path per line; errors to stderr with status 1.

use std::path::PathBuf;

use super::pack::Packed;
use super::BundleSettings;
use crate::codegen::platform::Target;

/// Scoped help for `elephc bridges`.
pub(crate) const BRIDGES_HELP: &str = "Usage: elephc bridges fetch [--target TARGET]
       elephc bridges path [--target TARGET]
       elephc bridges list [--target TARGET]
       elephc bridges prune
       elephc bridges pack --target TARGET --archives DIR [--notices NAME=DIR]... --out DIR
       elephc bridges index --out DIR BUNDLE...

Manage bridge bundles: the archives behind --with-<name> capabilities, published
per target with each release and kept in a local cache.

Commands:
  fetch                   Download, verify and install the bundle for TARGET
                          (default: the host), then print its library directory
  path                    Print the installed bundle's library directory, or
                          exit 1 when it is not installed
  list                    Print the archives the bundle of TARGET carries
  prune                   Remove bundles of other elephc versions and leftovers
  pack                    Pack the bundle of TARGET from built archives (release)
  index                   Write the release index and SHA256SUMS of the bundles
                          packed by this compiler (release)

Environment:
  ELEPHC_BRIDGE_CACHE       Cache root (default: ~/.cache/elephc/bridges)
  ELEPHC_BRIDGE_BUNDLE_URL  Where releases are fetched from: an https:// or file://
                            location holding the release assets
  ELEPHC_BRIDGE_OFFLINE     Set to 1 to refuse downloads

Examples:
  elephc bridges fetch --target ios-arm64
  elephc bridges path --target linux-aarch64
";

/// One parsed `elephc bridges` invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BridgesCommand {
    /// Install the bundle of a target and print its library directory.
    Fetch { target: Target },
    /// Print the installed library directory of a target.
    Path { target: Target },
    /// Print the archive file names the bundle of a target carries.
    List { target: Target },
    /// Remove other versions and leftovers.
    Prune,
    /// Pack a bundle from built archives.
    Pack { target: Target, archives: PathBuf, notices: Vec<(String, PathBuf)>, out: PathBuf },
    /// Write the release index and checksums.
    Index { out: PathBuf, bundles: Vec<PathBuf> },
}

/// What `parse_bridges_args` found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BridgesParseOutcome {
    /// A command to run.
    Command(BridgesCommand),
    /// A help request.
    Help,
}

/// Parses the arguments after `elephc bridges`.
pub(crate) fn parse_bridges_args(args: &[String]) -> Result<BridgesParseOutcome, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(BridgesParseOutcome::Help);
    }
    let Some((command, rest)) = args.split_first() else {
        return Err("error: `elephc bridges` needs a command: fetch, path, list, prune, pack or index.".to_string());
    };
    let mut target = None;
    let mut archives = None;
    let mut out = None;
    let mut notices = Vec::new();
    let mut positional = Vec::new();
    let mut index = 0;
    while index < rest.len() {
        let arg = rest[index].as_str();
        let mut value = |name: &str| -> Result<String, String> {
            index += 1;
            rest.get(index)
                .cloned()
                .ok_or_else(|| format!("error: {name} needs a value."))
        };
        match arg {
            "--target" => {
                let name = value("--target")?;
                target = Some(Target::parse(&name).map_err(|message| format!("error: {message}"))?);
            }
            "--archives" => archives = Some(PathBuf::from(value("--archives")?)),
            "--out" => out = Some(PathBuf::from(value("--out")?)),
            "--notices" => {
                let pair = value("--notices")?;
                let (name, dir) = pair
                    .split_once('=')
                    .filter(|(name, dir)| !name.is_empty() && !dir.is_empty() && !name.contains('/'))
                    .ok_or_else(|| format!("error: --notices takes NAME=DIR, got '{pair}'."))?;
                notices.push((name.to_string(), PathBuf::from(dir)));
            }
            other if other.starts_with('-') => {
                return Err(format!("error: unknown bridges option '{other}'."));
            }
            other => positional.push(PathBuf::from(other)),
        }
        index += 1;
    }
    let allow = |allowed: &[&str]| -> Result<(), String> {
        let used = [
            ("--target", target.is_some()),
            ("--archives", archives.is_some()),
            ("--out", out.is_some()),
            ("--notices", !notices.is_empty()),
        ];
        for (name, present) in used {
            if present && !allowed.contains(&name) {
                return Err(format!("error: `elephc bridges {command}` does not take {name}."));
            }
        }
        Ok(())
    };
    let command = match command.as_str() {
        "fetch" | "path" | "list" => {
            allow(&["--target"])?;
            if !positional.is_empty() {
                return Err(format!("error: `elephc bridges {command}` takes no positional arguments."));
            }
            let target = target.unwrap_or_else(Target::detect_host);
            match command.as_str() {
                "fetch" => BridgesCommand::Fetch { target },
                "path" => BridgesCommand::Path { target },
                _ => BridgesCommand::List { target },
            }
        }
        "prune" => {
            allow(&[])?;
            if !positional.is_empty() {
                return Err("error: `elephc bridges prune` takes no arguments.".to_string());
            }
            BridgesCommand::Prune
        }
        "pack" => {
            allow(&["--target", "--archives", "--out", "--notices"])?;
            if !positional.is_empty() {
                return Err("error: `elephc bridges pack` takes no positional arguments.".to_string());
            }
            BridgesCommand::Pack {
                target: target.ok_or("error: `elephc bridges pack` needs --target.")?,
                archives: archives.ok_or("error: `elephc bridges pack` needs --archives.")?,
                notices,
                out: out.ok_or("error: `elephc bridges pack` needs --out.")?,
            }
        }
        "index" => {
            allow(&["--out"])?;
            if positional.is_empty() {
                return Err("error: `elephc bridges index` needs at least one bundle.".to_string());
            }
            BridgesCommand::Index {
                out: out.ok_or("error: `elephc bridges index` needs --out.")?,
                bundles: positional,
            }
        }
        other => return Err(format!("error: unknown bridges command '{other}'.")),
    };
    Ok(BridgesParseOutcome::Command(command))
}

/// Runs one `elephc bridges` command and returns the process status.
pub(crate) fn run(command: BridgesCommand) -> i32 {
    match execute(command) {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            0
        }
        Err(message) => {
            eprintln!("error: {message}");
            1
        }
    }
}

/// Executes a command and returns the lines to print.
fn execute(command: BridgesCommand) -> Result<Vec<String>, String> {
    let settings = BundleSettings::from_environment();
    match command {
        BridgesCommand::Fetch { target } => super::ensure(target, &settings)
            .map(|lib| vec![lib.display().to_string()])
            .map_err(|error| error.to_string()),
        BridgesCommand::Path { target } => super::installed_lib_dir(target, &settings)
            .map(|lib| vec![lib.display().to_string()])
            .ok_or_else(|| {
                format!(
                    "the elephc {} bridge bundle for {} is not installed in '{}'\nrecovery: elephc bridges fetch --target {}",
                    super::version(),
                    target.as_str(),
                    settings.cache_root.display(),
                    target.as_str()
                )
            }),
        BridgesCommand::List { target } => Ok(super::expected_archives(target)),
        BridgesCommand::Prune => super::prune(&settings)
            .map(|removed| removed.iter().map(|path| path.display().to_string()).collect())
            .map_err(|error| error.to_string()),
        BridgesCommand::Pack { target, archives, notices, out } => {
            super::pack::pack(target, &archives, &notices, &out)
                .map(|Packed { bundle, size, sha256 }| vec![format!("{}\t{size}\t{sha256}", bundle.display())])
                .map_err(|error| error.to_string())
        }
        BridgesCommand::Index { out, bundles } => {
            let (index, sums) = super::index::ReleaseIndex::from_bundles(&bundles).map_err(|error| error.to_string())?;
            std::fs::create_dir_all(&out).map_err(|error| format!("cannot create '{}': {error}", out.display()))?;
            let index_path = out.join(super::index_file_name());
            let sums_path = out.join(super::sums_file_name());
            std::fs::write(&index_path, index.to_json())
                .map_err(|error| format!("cannot write '{}': {error}", index_path.display()))?;
            std::fs::write(&sums_path, sums).map_err(|error| format!("cannot write '{}': {error}", sums_path.display()))?;
            Ok(vec![index_path.display().to_string(), sums_path.display().to_string()])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses `words` as the arguments after `elephc bridges`.
    fn parse(words: &[&str]) -> Result<BridgesParseOutcome, String> {
        parse_bridges_args(&words.iter().map(|word| word.to_string()).collect::<Vec<_>>())
    }

    /// Every command parses with its options; `fetch` and `path` default to the host.
    #[test]
    fn commands_parse_with_their_options() {
        let host = Target::detect_host();
        assert_eq!(parse(&["fetch"]), Ok(BridgesParseOutcome::Command(BridgesCommand::Fetch { target: host })));
        let ios = Target::parse("ios-arm64").expect("target");
        assert_eq!(
            parse(&["path", "--target", "ios-arm64"]),
            Ok(BridgesParseOutcome::Command(BridgesCommand::Path { target: ios }))
        );
        assert_eq!(parse(&["list"]), Ok(BridgesParseOutcome::Command(BridgesCommand::List { target: host })));
        assert_eq!(parse(&["prune"]), Ok(BridgesParseOutcome::Command(BridgesCommand::Prune)));
        assert_eq!(
            parse(&["pack", "--target", "ios-arm64", "--archives", "a", "--notices", "mb=n", "--out", "o"]),
            Ok(BridgesParseOutcome::Command(BridgesCommand::Pack {
                target: ios,
                archives: PathBuf::from("a"),
                notices: vec![("mb".to_string(), PathBuf::from("n"))],
                out: PathBuf::from("o"),
            }))
        );
        assert_eq!(
            parse(&["index", "--out", "dist", "x.tar.gz", "y.tar.gz"]),
            Ok(BridgesParseOutcome::Command(BridgesCommand::Index {
                out: PathBuf::from("dist"),
                bundles: vec![PathBuf::from("x.tar.gz"), PathBuf::from("y.tar.gz")],
            }))
        );
        assert_eq!(parse(&["fetch", "-h"]), Ok(BridgesParseOutcome::Help));
    }

    /// Missing commands, unknown commands and options, misplaced options, missing required
    /// options and malformed values are refused with a message.
    #[test]
    fn malformed_invocations_are_refused() {
        for (words, needle) in [
            (&[][..], "needs a command"),
            (&["unpack"][..], "unknown bridges command"),
            (&["fetch", "--frobnicate"][..], "unknown bridges option"),
            (&["fetch", "--target"][..], "needs a value"),
            (&["fetch", "--target", "mars-z80"][..], "mars-z80"),
            (&["prune", "--target", "ios-arm64"][..], "does not take --target"),
            (&["fetch", "extra"][..], "no positional"),
            (&["pack", "--target", "ios-arm64", "--out", "o"][..], "needs --archives"),
            (&["pack", "--target", "ios-arm64", "--archives", "a", "--notices", "bad", "--out", "o"][..], "NAME=DIR"),
            (&["index", "--out", "o"][..], "at least one bundle"),
            (&["index", "x.tar.gz"][..], "needs --out"),
        ] {
            let error = parse(words).expect_err("refused");
            assert!(error.contains(needle), "{words:?}: {error}");
        }
    }
}
