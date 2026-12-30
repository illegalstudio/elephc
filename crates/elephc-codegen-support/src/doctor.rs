//! Purpose:
//! Implements `elephc doctor`: a read-only check of the host toolchain and the
//! nearest project manifest, with a non-zero status when a required tool is missing.
//!
//! Called from:
//! - `crate::entry::run()` for the `doctor` command.
//!
//! Key details:
//! - Checks never mutate the project, the cache, or the filesystem.
//! - Tool probes run `--version`; a missing tool is a failure, an absent project
//!   manifest is an optional note because one-off builds do not need it.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::platform::Target;
use crate::platform::TargetToolchain;
use elephc_core::terminal_style::{self, Glyph, Role};

/// Runs the doctor report and returns the process exit status.
pub fn run() -> i32 {
    let target = Target::detect_host();
    println!(
        "{} {}",
        terminal_style::paint(Role::Brand, "elephc doctor"),
        terminal_style::paint(Role::Muted, &format!("{}", target)),
    );

    let mut failures = 0;
    println!(
        "{} elephc {}",
        ok_marker(),
        env!("CARGO_PKG_VERSION"),
    );
    println!("{} target {}", ok_marker(), target);

    for (label, command) in [
        ("assembler", target.assembler_cmd()),
        ("linker", target.linker_cmd()),
        ("C compiler", "cc"),
    ] {
        if command_available(command) {
            println!("{} {}: {}", ok_marker(), label, command);
        } else {
            failures += 1;
            println!("{} {}: {} not found", fail_marker(), label, command);
        }
    }

    match find_manifest(&std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))) {
        Some(path) => println!(
            "{} project manifest: {}",
            ok_marker(),
            path.display()
        ),
        None => println!(
            "{} project manifest: not found (optional; run `elephc init`)",
            terminal_style::paint(Role::Warning, terminal_style::glyph(Glyph::Warning))
        ),
    }

    if failures == 0 {
        println!("{}", terminal_style::paint(Role::Success, "all required tools are available"));
    } else {
        println!(
            "{}",
            terminal_style::paint(
                Role::Error,
                &format!("{failures} required tool(s) missing"),
            )
        );
    }
    doctor_exit_code(failures)
}

/// Maps the missing-tool count to the documented status (1 when any are missing).
fn doctor_exit_code(failures: usize) -> i32 {
    i32::from(failures > 0)
}

/// Returns a green check or the ASCII `ok` fallback.
fn ok_marker() -> String {
    terminal_style::paint(
        Role::Success,
        terminal_style::glyph(Glyph::Check),
    )
}

/// Returns a red cross or the ASCII `x` fallback.
fn fail_marker() -> String {
    terminal_style::paint(
        Role::Error,
        terminal_style::glyph(Glyph::Cross),
    )
}

/// Returns whether `command --version` (or the older `-v`) starts successfully.
fn command_available(command: &str) -> bool {
    for flag in ["--version", "-v"] {
        if Command::new(command)
            .arg(flag)
            .output()
            .is_ok_and(|output| output.status.success())
        {
            return true;
        }
    }
    false
}

/// Finds the nearest `elephc.toml` at `start` or one of its ancestors.
fn find_manifest(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .map(|directory| directory.join("elephc.toml"))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A manifest in the current directory is found before walking further up.
    #[test]
    fn manifest_lookup_finds_the_nearer_file() {
        let root = std::env::temp_dir().join(format!("elephc-doctor-{}", std::process::id()));
        let nested = root.join("project/sub");
        std::fs::create_dir_all(&nested).expect("create fixture");
        std::fs::write(root.join("project/elephc.toml"), "[ini]\n").expect("write manifest");
        assert_eq!(
            find_manifest(&nested),
            Some(root.join("project/elephc.toml"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// The report exits 1 for any missing required tool, regardless of the count.
    #[test]
    fn missing_tools_map_to_status_one() {
        assert_eq!(doctor_exit_code(0), 0);
        assert_eq!(doctor_exit_code(1), 1);
        assert_eq!(doctor_exit_code(3), 1);
        assert!(!command_available(
            "elephc-definitely-missing-tool-for-doctor-test"
        ));
    }

    /// A missing manifest is not a hard failure for a one-off build.
    #[test]
    fn missing_manifest_is_optional() {
        let root = std::env::temp_dir().join(format!("elephc-doctor-none-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("create fixture");
        assert_eq!(find_manifest(&root), None);
        let _ = std::fs::remove_dir_all(root);
    }
}
