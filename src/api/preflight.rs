//! Purpose:
//! Checks, before any compilation work, that the external tools a build for the configured
//! target and artifact kind needs are present: assembler, linker, archiver, Apple SDK, PHP SDK.
//!
//! Called from:
//! - `crate::api::Compiler::preflight`.
//!
//! Key details:
//! - Tools are looked up on `PATH` without running them; the Apple SDK is resolved through
//!   `xcrun` exactly as the link resolves it. Nothing is written.
//! - A tool that is present can still fail at link time (a wrong architecture, a broken
//!   install); preflight answers whether a build can start, not whether it will succeed.

use crate::codegen_support::platform::TargetToolchain;
use std::path::Path;

use super::options::{ArtifactKind, Target};
use crate::codegen::platform::Platform;

/// One requirement of a build and whether this machine meets it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolCheck {
    /// What the tool is for: `assembler`, `linker`, `archiver`, `Apple SDK`, `PHP SDK`,
    /// `C compiler`.
    pub role: String,
    /// The command or SDK looked for, such as `as` or `iphoneos`.
    pub tool: String,
    /// Why the requirement is not met, `None` when it is.
    pub problem: Option<String>,
}

impl ToolCheck {
    /// Whether the requirement is met.
    pub fn is_ok(&self) -> bool {
        self.problem.is_none()
    }
}

/// The requirements of a build for one target and artifact kind.
///
/// ```no_run
/// let preflight = elephc::Compiler::new().preflight();
/// for problem in preflight.problems() {
///     eprintln!("{} ({}): {}", problem.role, problem.tool, problem.problem.as_deref().unwrap_or(""));
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Preflight {
    /// The target the checks were made for.
    pub target: Target,
    /// Every requirement, met or not.
    pub checks: Vec<ToolCheck>,
}

impl Preflight {
    /// Whether every requirement is met.
    pub fn is_ready(&self) -> bool {
        self.checks.iter().all(ToolCheck::is_ok)
    }

    /// The requirements that are not met.
    pub fn problems(&self) -> impl Iterator<Item = &ToolCheck> {
        self.checks.iter().filter(|check| !check.is_ok())
    }
}

/// Checks the tools a build of `artifact` for `target` needs; `php_config` is the SDK the
/// options chose for a PHP extension.
pub(crate) fn check(target: Target, artifact: ArtifactKind, php_config: Option<&Path>) -> Preflight {
    let internal = target.internal();
    let mut checks = Vec::new();
    let assembler = if internal.is_ios() { "clang" } else { internal.assembler_cmd() };
    checks.push(command_check("assembler", assembler));
    checks.push(command_check("linker", internal.linker_cmd()));
    if artifact == ArtifactKind::StaticLibrary {
        checks.push(command_check("archiver", "ar"));
    }
    if internal.platform == Platform::MacOS {
        let sdk = internal.apple_sdk_name();
        checks.push(ToolCheck {
            role: "Apple SDK".to_string(),
            tool: sdk.to_string(),
            problem: crate::linker::apple_sdk_path(internal).err(),
        });
    }
    if artifact == ArtifactKind::PhpExtension {
        let php_config = crate::phpext::php_config_path(php_config);
        checks.push(command_check("PHP SDK", &php_config.to_string_lossy()));
        let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
        let compiler = compiler.split_whitespace().next().unwrap_or("cc").to_string();
        checks.push(command_check("C compiler", &compiler));
    }
    Preflight { target, checks }
}

/// Checks that `command` can be started: a path to an executable file, or a name found on
/// `PATH`.
fn command_check(role: &str, command: &str) -> ToolCheck {
    let found = if command.contains('/') {
        is_executable(Path::new(command))
    } else {
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|directory| is_executable(&directory.join(command)))
        })
    };
    ToolCheck {
        role: role.to_string(),
        tool: command.to_string(),
        problem: (!found).then(|| format!("`{command}` was not found on PATH")),
    }
}

/// Whether `path` is a file this process could execute.
fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shell is on every Unix `PATH`; an invented command is not.
    #[test]
    fn commands_are_found_on_path() {
        assert!(command_check("shell", "sh").is_ok());
        let missing = command_check("tool", "elephc-no-such-tool-anywhere");
        assert!(!missing.is_ok());
        assert!(missing.problem.as_deref().is_some_and(|problem| problem.contains("not found")));
    }

    /// The checks follow the artifact kind: an archiver for a static library, the PHP SDK and
    /// a C compiler for an extension, neither for an executable.
    #[test]
    fn checks_follow_the_artifact_kind() {
        let target = Target::parse("linux-x86_64").expect("target");
        let roles = |artifact| -> Vec<String> {
            check(target, artifact, None).checks.into_iter().map(|check| check.role).collect()
        };
        assert_eq!(roles(ArtifactKind::Executable), ["assembler", "linker"]);
        assert_eq!(roles(ArtifactKind::StaticLibrary), ["assembler", "linker", "archiver"]);
        assert_eq!(
            roles(ArtifactKind::PhpExtension),
            ["assembler", "linker", "PHP SDK", "C compiler"]
        );
    }
}
