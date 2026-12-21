//! Purpose:
//! Provides the assembler/linker facade used by the compiler pipeline.
//! Adapts legacy string options into a typed plan and orchestrates platform helpers.
//!
//! Called from:
//! - `crate::pipeline::compile()` after user and runtime object generation.
//! - `crate::cli` for table-driven bridge flag validation.
//!
//! Key details:
//! - The legacy `link()` API remains behavior-compatible while callers migrate to `LinkPlan`.
//! - Dependency resolution stays outside this module; the linker consumes typed paths only.

mod archive_dedup;
mod bridges;
mod bundle_contents;
mod chunked_assembly;
mod command;
pub mod in_tree;
pub mod libsystem_stub;
// The assembler is kept byte-identical to the feature branch that also cuts a listing into
// parallel slices (`Names::promoted`, `prefetch_build_version` and `Assembled::final_sect` serve
// that follow-up), so the parts this driver does not call yet are allowed to be unused.
#[allow(dead_code)]
mod inhouse;
mod object_compare;
mod locator;
mod native_packages;
mod pdo;
mod sdk;

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::codegen::platform::{AppleVariant, Arch, Platform, Target};
use crate::codegen::Emit;
use crate::link_plan::{LinkItem, LinkPlan};

use self::command::{LinkPaths, MacSdk};
pub(crate) use self::bundle_contents::bundle_archives;
pub(crate) use self::command::status_capturing_when_collecting;
pub(crate) use self::locator::{set_active as set_bridge_locator, source_tree_has_bridges, BridgeLocator};

/// Structured failure produced while preparing typed linker inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// A requested Elephc bridge archive could not be resolved to a regular file.
    MissingBridge {
        /// Authoritative bridge linker name that could not be materialized.
        name: String,
        /// Archive filename or exact path this bridge resolves to, when known.
        ///
        /// An unknown named bridge has no archive path or discovery metadata and renders
        /// only the first line. An unknown bridge with an exact archive path reports that
        /// path in `needs:` without inventing fallback locations.
        archive: Option<String>,
        /// Per-bridge directory override that takes priority over every search location.
        env_var: Option<String>,
        /// Directories that were consulted, in the order they were tried.
        searched: Vec<String>,
        /// The `env_var` directory, when it is what short-circuited discovery.
        ///
        /// An override does not join the search — it REPLACES it, returning before any
        /// fallback is consulted. So its presence changes what the message may claim: the
        /// fallbacks were not tried, and the fix is to correct or unset the variable rather
        /// than to place an archive next to the binary, which the override would ignore.
        override_dir: Option<String>,
    },
    /// An external tool (the linker, `xcrun` for the Apple SDK) failed; the message is
    /// complete and is printed as is.
    Tool {
        /// The tool's failure diagnostic, including its captured output in library mode.
        message: String,
    },
    /// The bridge bundle a library compilation resolves archives from could not be used, or
    /// does not carry the bridge for the compilation's target.
    Bundle {
        /// The bridge linker name that was needed.
        name: String,
        /// Why the bundle could not provide it.
        message: String,
        /// A command that resolves it.
        recovery: Option<String>,
    },
}

impl std::fmt::Display for LinkError {
    /// Formats an actionable linker-preparation diagnostic.
    ///
    /// "Actionable" means naming the way out, which the bare first line never did: a binary
    /// copied out of its build tree fails here with nothing to go on, and the archives simply
    /// have to travel with it (issue #517). So the message reports the archive it wanted, the
    /// directories it actually looked in, and the environment override — a resolution order
    /// that is otherwise only discoverable by reading `linker::bridges`.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingBridge {
                name,
                archive,
                env_var,
                searched,
                override_dir,
            } => {
                write!(formatter, "required Elephc bridge `{name}` could not be found")?;
                let Some(archive) = archive else {
                    return Ok(());
                };
                write!(formatter, "\n  needs: {archive}")?;
                if !searched.is_empty() {
                    write!(formatter, "\n  looked in:")?;
                    for directory in searched {
                        write!(formatter, "\n    {directory}")?;
                    }
                }
                let Some(env_var) = env_var else {
                    return Ok(());
                };
                // An override that short-circuited discovery gets the opposite advice: the
                // fallbacks were never consulted, so telling the user to put the archive next
                // to the binary would send them somewhere this run will not look.
                let invalid_file = invalid_archive_filename(archive);
                match (override_dir, invalid_file) {
                    (Some(override_dir), Some(filename)) => write!(
                        formatter,
                        "\n\n{env_var} is set to {override_dir}, which takes priority over every \
                         other location, so no other directory was consulted. Replace invalid \
                         archive {archive} with a non-empty regular file, point {env_var} to a \
                         directory containing a valid {filename}, or unset {env_var} to search \
                         the other locations again. `elephc --print-capabilities` lists every \
                         archive this binary can need."
                    ),
                    (Some(override_dir), None) => write!(
                        formatter,
                        "\n\n{env_var} is set to {override_dir}, which takes priority over every \
                         other location — the elephc binary's own directory, a sibling lib/ and \
                         the build tree were NOT consulted. Put {archive} in {override_dir}, \
                         point {env_var} somewhere that has it, or unset {env_var} to search \
                         those locations again. `elephc --print-capabilities` lists every \
                         archive this binary can need."
                    ),
                    (None, Some(filename)) => write!(
                        formatter,
                        "\n\nReplace invalid archive {archive} with a non-empty regular \
                         file, or set {env_var} to a directory containing a valid \
                         {filename}. `elephc --print-capabilities` lists every archive \
                         this binary can need."
                    ),
                    (None, None) => write!(
                        formatter,
                        "\n\nSet {env_var} to a directory containing {archive}, or keep the \
                         bridge archives next to the elephc binary (or in a sibling lib/). \
                         `elephc --print-capabilities` lists every archive this binary can need."
                    ),
                }
            }
            Self::Tool { message } => formatter.write_str(message),
            Self::Bundle { name, message, .. } => {
                write!(formatter, "required Elephc bridge `{name}` is not available: {message}")
            }
        }
    }
}

/// Returns the filename of `archive` when it is a full path to an entry that exists but is
/// not a usable archive, which is how the errors distinguish an invalid file from a missing
/// one: a missing archive is reported by its bare filename.
fn invalid_archive_filename(archive: &str) -> Option<&str> {
    Path::new(archive)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| *name != archive)
}

impl std::error::Error for LinkError {}

/// Resolves a `--with-<flag>` suffix to its bridge linker library name.
pub(crate) fn bridge_lib_for_flag(flag: &str) -> Option<&'static str> {
    bridges::bridge_lib_for_flag(flag)
}

/// Returns every accepted `--with-<flag>` suffix in bridge table order.
pub(crate) fn crate_flag_names() -> Vec<&'static str> {
    bridges::crate_flag_names()
}

/// Maps a `--with-<flag>` suffix to the archive filename it resolves to.
pub(crate) fn archive_filename_for_flag(flag: &str) -> Option<String> {
    bridges::archive_filename_for_flag(flag)
}

/// Returns the managed native packages a planned library set needs, in link order.
pub(crate) fn native_packages_for_libraries(link_libraries: &[String]) -> Vec<&'static str> {
    native_packages::native_packages_for_libraries(link_libraries)
}

/// Returns bridge library/flag pairs present in one planned named-library set.
pub(crate) fn bridges_in(
    link_libraries: &[String],
) -> Vec<(&'static str, &'static str)> {
    bridges::bridges_in(link_libraries)
}

/// The archive of the bridge named `lib_name` (`libelephc_<name>.a`), auto-built in a
/// source checkout. Hosted PHP extensions link the `elephc_zend` engine through it, after
/// their own archives.
pub(crate) fn bridge_archive(lib_name: &str) -> Result<std::path::PathBuf, LinkError> {
    bridges::locate_archive(lib_name)
}

/// Maps one bridge library name to the PHP extensions identified by linking that bridge.
pub(crate) fn php_extensions_for_lib(lib_name: &str) -> &'static [&'static str] {
    bridges::php_extensions_for_lib(lib_name)
}

/// Returns native libraries required by the selected optional PDO bridge profile.
pub(crate) fn pdo_system_libraries() -> Vec<&'static str> {
    pdo::system_libraries()
}

/// Builds the assembler invocation for a target, minus the input and output.
///
/// A Mach-O object records the platform it was built for, and `ld` refuses to
/// link a macOS-tagged object into an iOS image — the failure reads
/// *"building for 'iOS-simulator', but linking in object file built for
/// 'macOS'"*. Plain `as` has no way to say "iOS", so non-macOS Apple targets
/// assemble through `clang`, which stamps the platform from `-target` and needs
/// the matching SDK to resolve it.
///
/// Shared by the user object and the cached runtime object. Both must carry the
/// same platform or the link fails on whichever one disagrees, and they used to
/// build this command separately.
///
/// Fails only when an iOS target's SDK cannot be resolved; the message names the fix.
pub(crate) fn assembler_command(target: Target) -> Result<Command, String> {
    if target.platform == Platform::MacOS && target.apple_variant != AppleVariant::MacOS {
        let sdk_path = sdk::macos_sdk_path(target.apple_sdk_name())?;
        let mut assembler = Command::new("clang");
        assembler
            .arg("-c")
            .args(["-target", &target.apple_clang_triple()])
            .args(["-isysroot", &sdk_path]);
        return Ok(assembler);
    }
    let mut assembler = Command::new(target.assembler_cmd());
    if target.platform == Platform::MacOS {
        assembler.args(["-arch", target.darwin_arch_name()]);
    }
    Ok(assembler)
}

/// Assembles one generated assembly source file: in process on macOS AArch64 (see
/// [`in_tree`]), otherwise, or when the in-tree assembler refuses the listing, with the system
/// assembler.
///
/// Returns the diagnostic the command line prints when assembly fails: the system assembler's
/// own, as it stands, or an in-tree failure prefixed with `Assembler error:`.
pub(crate) fn assemble(target: Target, asm_path: &Path, obj_path: &Path) -> Result<(), String> {
    let system_failure = std::cell::RefCell::new(None);
    let system = |out: &Path| {
        assemble_with_system(target, asm_path, out).map_err(|message| {
            *system_failure.borrow_mut() = Some(message.clone());
            message
        })
    };
    match in_tree::assemble_file(target, asm_path, obj_path, &system) {
        Ok(_) => Ok(()),
        Err(error) => Err(system_failure
            .take()
            .unwrap_or_else(|| format!("Assembler error: {error}"))),
    }
}

/// Assembles a runtime listing file into a cache object, in process where the in-tree
/// assembler applies and with the system assembler otherwise or on refusal.
pub(crate) fn assemble_runtime_file(
    target: Target,
    asm_path: &Path,
    obj_path: &Path,
) -> Result<(), String> {
    let system = |out: &Path| {
        let mut assembler = assembler_command(target)?;
        assembler.arg("-o").arg(out).arg(asm_path);
        // The library API keeps the assembler's own output out of the host's terminal.
        let (status, output) = command::status_capturing_when_collecting(&mut assembler).map_err(|err| {
            format!(
                "failed to run runtime assembler '{}' for '{}': {}",
                target.assembler_cmd(),
                out.display(),
                err
            )
        })?;
        if status.success() {
            // Collected output of a successful run is a warning, as for every other tool.
            if !output.is_empty() {
                crate::errors::sink::emit_line(crate::errors::sink::LineSeverity::Warning, output);
            }
            Ok(())
        } else if output.is_empty() {
            Err("runtime assembler failed".to_string())
        } else {
            Err(format!("{output}\nruntime assembler failed"))
        }
    };
    in_tree::assemble_file(target, asm_path, obj_path, &system).map(|_| ())
}

/// The Apple SDK an Apple `target` assembles and links against, or the diagnostic naming how
/// to install it. Used by the library's preflight; the link resolves the same path itself.
pub(crate) fn apple_sdk_path(target: Target) -> Result<String, String> {
    sdk::macos_sdk_path(target.apple_sdk_name())
}

/// Invokes the target's system assembler for one generated assembly source file, through the
/// chunked path when the listing is large enough to need it.
///
/// Returns the diagnostic the command line prints when assembly fails.
fn assemble_with_system(target: Target, asm_path: &Path, obj_path: &Path) -> Result<(), String> {
    match chunked_assembly::try_assemble(target, asm_path, obj_path) {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(error) => return Err(format!("Assembler error: {error}")),
    }
    let mut assembler = assembler_command(target)?;
    assembler.arg("-o").arg(obj_path).arg(asm_path);
    command::run_tool("Assembler", &mut assembler)
}

/// Packs the compiled objects into a static library with `ar`.
///
/// This deliberately does not go through the link plan. An archive is not a
/// link: bridge staticlibs and managed native packages stay separate `.a` files
/// for the consuming project to link alongside this one, exactly as a C library
/// would leave its own dependencies to its consumer. Rolling them in would
/// duplicate every symbol the host also links directly.
///
/// `rcs` replaces the archive, creates it when absent, and writes the symbol
/// index in one step -- no separate `ranlib` pass is needed on either platform.
pub(crate) fn archive(archive_path: &Path, object: &Path, runtime_object: &Path) -> Result<(), String> {
    // A stale archive would otherwise keep members from the previous build,
    // because `r` replaces matching names but never removes vanished ones.
    let _ = std::fs::remove_file(archive_path);

    let mut ar = Command::new("ar");
    ar.arg("rcs").arg(archive_path).arg(object).arg(runtime_object);
    command::run_tool("ar", &mut ar)
}

/// Removes the symbol table from a linked executable.
///
/// Measured on this compiler's own output: 24 % of a `<?php echo 1;` binary and 28 % of a
/// realistic one, and the share grows with the program rather than shrinking — the symbol table
/// is roughly proportional to the number of declarations while `__text` is not. Nothing in a
/// compiled program reads its own symbols: `Throwable::getTrace()` is unimplemented and the
/// uncaught-exception report prints no stack trace, so the names are dead weight at run time.
///
/// NEVER strips a cdylib. Its exported symbols are its interface, and a host resolving one by
/// `dlsym` would get a null it may well read as "feature absent" rather than as an error.
///
/// Failure is not fatal: a missing or foreign `strip` leaves a larger binary, which is a worse
/// outcome than a failed build for something that is purely a size optimisation.
pub(crate) fn strip_symbols(target: Target, emit: Emit, bin_path: &Path) -> Result<(), String> {
    if emit != Emit::Executable {
        return Ok(());
    }
    let tool = target.strip_cmd();
    match status_capturing_when_collecting(Command::new(tool).arg(bin_path)) {
        Ok((status, _)) if status.success() => Ok(()),
        Ok((status, _)) => Err(format!("{tool} exited with {status}")),
        Err(error) => Err(format!("could not run {tool}: {error}")),
    }
}

/// Bakes macOS debug maps into a dSYM before temporary objects are removed.
pub(crate) fn bake_debug_info(target: Target, bin_path: &Path) -> bool {
    if target.platform != Platform::MacOS {
        return true;
    }
    let status = status_capturing_when_collecting(Command::new("dsymutil").arg(bin_path));
    matches!(status, Ok((status, _)) if status.success())
}

/// Links normally and returns exact archive paths plus bridge names for executable caches.
pub(crate) fn link_with_plan_and_inputs(
    target: Target,
    emit: Emit,
    bin_path: &Path,
    obj_path: &Path,
    runtime_object_path: &Path,
    plan: &LinkPlan,
    forced_whole_archive: &[String],
) -> Result<Vec<(PathBuf, Option<String>)>, LinkError> {
    let (linked, inputs) = with_link_command(
        target, emit, bin_path, obj_path, runtime_object_path, plan, forced_whole_archive,
        |rendered, macos_stub| match macos_stub {
            Some((sdk_path, sdk_version, eligible)) => {
                command::execute_macos_link(rendered, sdk_path, sdk_version, eligible, bin_path)
            }
            None => command::execute_link_command(rendered),
        },
    )?;
    linked.map_err(|message| LinkError::Tool { message })?;
    Ok(inputs)
}

/// Captures a staged fixture's real linker diagnostics without exiting its owning test process.
#[cfg(test)]
pub(crate) fn link_test_fixture(
    target: Target, bin_path: &Path, obj_path: &Path, runtime_object_path: &Path, plan: &LinkPlan,
) -> Result<std::process::Output, LinkError> {
    with_link_command(target, Emit::Executable, bin_path, obj_path, runtime_object_path, plan,
        &[], |rendered, _| command::capture_link_command(rendered)).map(|(output, _)| output)
}

/// Shares archive resolution, SDK selection and cleanup between normal and captured execution.
fn with_link_command<R>(
    target: Target, emit: Emit, bin_path: &Path, obj_path: &Path, runtime_object_path: &Path,
    plan: &LinkPlan, forced_whole_archive: &[String],
    execute: impl FnOnce(command::RenderedCommand, Option<(&str, &str, bool)>) -> R,
) -> Result<(R, Vec<(PathBuf, Option<String>)>), LinkError> {
    let resolved = bridges::resolve(plan, forced_whole_archive, target.platform)?;
    let inputs = resolved.plan.items().iter().filter_map(|item| match item {
        LinkItem::StaticArchive { path, origin, .. } => {
            let bridge = match origin {
                crate::link_plan::LinkOrigin::Bridge { name } => Some(name.clone()),
                _ => None,
            };
            Some((path.clone(), bridge))
        }
        _ => None,
    }).collect();
    // The SDK is selected by the target's Apple variant, not by the host: an
    // iOS build resolves the iOS SDK even though it runs on macOS. It is resolved
    // before the dedup scratch exists, so a missing SDK leaves nothing behind.
    let apple_sdk = target.apple_sdk_name();
    let sdk_path = match (target.platform == Platform::MacOS)
        .then(|| sdk::macos_sdk_path(apple_sdk))
        .transpose()
    {
        Ok(path) => path,
        Err(message) => return Err(LinkError::Tool { message }),
    };
    let prepared = (target.platform == Platform::MacOS)
        .then(|| archive_dedup::prepare(&resolved.plan));
    let render_plan = prepared
        .as_ref()
        .map(|prepared| &prepared.plan)
        .unwrap_or(&resolved.plan);
    let sdk_version = sdk_path
        .as_deref()
        .map(|path| sdk::macos_sdk_version(apple_sdk, path));
    let mac_sdk = sdk_path
        .as_deref()
        .zip(sdk_version.as_deref())
        .map(|(path, version)| MacSdk { path, version });
    let homebrew_paths = if target.platform == Platform::MacOS
        && render_plan.needs_default_macos_library_paths()
    {
        sdk::default_macos_library_paths()
    } else {
        Vec::new()
    };

    let mut rendered = command::render_link_command(
        target,
        emit,
        LinkPaths {
            bin: bin_path,
            object: obj_path,
            runtime: runtime_object_path,
        },
        render_plan,
        resolved.needs_libdl,
        mac_sdk,
        &homebrew_paths,
    );
    if let Some(real_ld) = sdk_path.as_deref().and_then(sdk::direct_linker) {
        rendered.use_program(real_ld);
    }
    let macos_stub = match (&sdk_path, &sdk_version) {
        (Some(sdk_path), Some(sdk_version)) if emit == Emit::Executable => {
            let eligible = target.apple_variant == AppleVariant::MacOS
                && target.arch == Arch::AArch64
                && libsystem_stub::plan_allows_stub(render_plan);
            Some((sdk_path.as_str(), sdk_version.as_str(), eligible))
        }
        _ => None,
    };
    let output = execute(rendered, macos_stub);

    if let Some(prepared) = prepared {
        prepared.cleanup();
    }
    Ok((output, inputs))
}

/// Rejects a cached host when an auto-built bridge has newer local source inputs.
pub(crate) fn cached_bridge_is_current(name: &str, archive: &Path) -> bool {
    bridges::cached_archive_is_current(name, archive)
}
