//! Purpose:
//! Drives the in-tree AArch64 Mach-O assembler (`crate::linker::inhouse`) for both the CLI and
//! the test harness: decides whether it applies, falls back to the system assembler when a
//! listing is outside its subset, counts successes and fallbacks, and cross-checks its object
//! against the system assembler's on request.
//!
//! Called from:
//! - `crate::linker::assemble()` for the user object of a CLI build, and
//!   `crate::linker::assemble_runtime_file()` for the cached runtime object.
//! - `tests/codegen/support/runner.rs` for the runtime object and every harness-assembled
//!   listing, through [`assemble_text`] re-exported (doc-hidden) as `elephc::asm_driver`.
//!
//! Key details:
//! - Applies to macOS AArch64 only (not the iOS variants, whose objects `clang` stamps with a
//!   different platform). Every other target never reaches the in-tree code.
//! - `ELEPHC_ASM=system` forces the system assembler; `ELEPHC_ASM_VERIFY=1` assembles with both
//!   and fails loudly when the two objects differ; `ELEPHC_ASM_TRACE=1` reports every in-tree
//!   success and fallback (with the `Unsupported` reason) on stderr, and `ELEPHC_ASM_TRACE=<path>`
//!   appends the same tab-separated lines to that file, which is how a whole test run is totalled.
//! - A listing the in-tree assembler refuses costs speed, never correctness: the system
//!   assembler handles it exactly as before.
//! - Verification compares exactly first (a Mach-O object carries no timestamp, and the in-tree
//!   writer copies the `LC_BUILD_VERSION` out of an object `as` itself wrote); a difference that
//!   is only the `ltmpN` section symbols and the symbol-table order is accepted and counted
//!   separately (see `object_compare` for the normalization), anything else fails.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use elephc_core::platform::{AppleVariant, Arch, Platform, Target};

use super::inhouse;
use super::object_compare::{compare, Comparison};

/// Which assembler a caller wants for one listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsmMode {
    /// The in-tree assembler where it applies, the system assembler otherwise or on refusal.
    Auto,
    /// The system assembler only.
    System,
    /// Both; any difference between the two objects is an error.
    Verify,
}

impl AsmMode {
    /// Reads the CLI switches: `ELEPHC_ASM=system` forces `as`, `ELEPHC_ASM_VERIFY=1` verifies.
    pub fn from_cli_env() -> Self {
        if matches!(std::env::var("ELEPHC_ASM").as_deref(), Ok("system")) {
            return Self::System;
        }
        match std::env::var("ELEPHC_ASM_VERIFY").as_deref() {
            Ok("") | Ok("0") | Err(_) => Self::Auto,
            Ok(_) => Self::Verify,
        }
    }

    /// Parses a harness switch value (`system`, `both`); anything else, or none, is `Auto`.
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("system") => Self::System,
            Some("both") => Self::Verify,
            _ => Self::Auto,
        }
    }
}

/// How one listing was assembled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsmOutcome {
    /// True when the object came from the in-tree assembler.
    pub in_tree: bool,
    /// Why the in-tree assembler refused the listing, when it applied and refused.
    pub fallback_reason: Option<String>,
}

/// Running totals of what the in-tree assembler did in this process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AsmCounters {
    /// Listings the in-tree assembler assembled.
    pub in_tree: usize,
    /// Listings it refused, which the system assembler then handled.
    pub fallbacks: usize,
    /// Fallbacks grouped by the refusal's category (the text before the first `:`).
    pub reasons: Vec<(String, usize)>,
    /// Verification: objects byte-identical to the system assembler's.
    pub verified_exact: usize,
    /// Verification: objects equal after the normalization in `object_compare`.
    pub verified_normalized: usize,
}

/// Count of listings assembled in process.
static IN_TREE: AtomicUsize = AtomicUsize::new(0);
/// Count of listings handed back to the system assembler.
static FALLBACKS: AtomicUsize = AtomicUsize::new(0);
/// Fallback count per refusal category.
static REASONS: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());
/// Verified objects that were byte-identical to the system assembler's.
static VERIFIED_EXACT: AtomicUsize = AtomicUsize::new(0);
/// Verified objects equal to the system assembler's after the documented normalization.
static VERIFIED_NORMALIZED: AtomicUsize = AtomicUsize::new(0);

/// Returns this process's in-tree success and fallback totals.
pub fn counters() -> AsmCounters {
    let reasons = REASONS.lock().map(|map| map.iter().map(|(k, v)| (k.clone(), *v)).collect());
    AsmCounters {
        in_tree: IN_TREE.load(Ordering::Relaxed),
        fallbacks: FALLBACKS.load(Ordering::Relaxed),
        reasons: reasons.unwrap_or_default(),
        verified_exact: VERIFIED_EXACT.load(Ordering::Relaxed),
        verified_normalized: VERIFIED_NORMALIZED.load(Ordering::Relaxed),
    }
}

/// Whether the in-tree assembler can produce objects for `target` at all: macOS arm64.
pub fn applies_to(target: Target) -> bool {
    target.platform == Platform::MacOS
        && target.apple_variant == AppleVariant::MacOS
        && target.arch == Arch::AArch64
}

/// Appends one trace record to stderr or to the file named by `ELEPHC_ASM_TRACE`, if set.
fn trace(kind: &str, detail: &str, label: &str) {
    let Ok(destination) = std::env::var("ELEPHC_ASM_TRACE") else {
        return;
    };
    let detail: String = detail.chars().filter(|c| !c.is_control()).take(200).collect();
    let line = format!("{kind}\t{detail}\t{label}\n");
    if destination.is_empty() || destination == "1" {
        eprint!("asm-trace {line}");
    } else if let Ok(mut file) =
        std::fs::OpenOptions::new().create(true).append(true).open(&destination)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Records one in-tree success.
fn record_success(bytes: usize, label: &str) {
    IN_TREE.fetch_add(1, Ordering::Relaxed);
    trace("ok", &bytes.to_string(), label);
}

/// Records one refusal under its category and reports it.
fn record_fallback(reason: &str, label: &str) {
    FALLBACKS.fetch_add(1, Ordering::Relaxed);
    let category = reason.split(':').next().unwrap_or(reason).trim().to_string();
    if let Ok(mut map) = REASONS.lock() {
        *map.entry(category.clone()).or_insert(0) += 1;
    }
    trace("fallback", reason, label);
}

/// Assembles `text` into `obj_path` according to `mode`.
///
/// `system` assembles the same listing with the system assembler into the path it is given; it
/// is the fallback, the `System` mode, and the reference of `Verify` mode. `label` names the
/// listing in trace records and diagnostics.
pub fn assemble_with(
    target: Target,
    text: &str,
    obj_path: &Path,
    mode: AsmMode,
    label: &str,
    system: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<AsmOutcome, String> {
    if mode == AsmMode::System || !applies_to(target) {
        system(obj_path)?;
        return Ok(AsmOutcome { in_tree: false, fallback_reason: None });
    }
    match inhouse::assemble(text) {
        Ok(object) => {
            record_success(object.len(), label);
            if mode == AsmMode::Verify {
                verify_against_system(&object, obj_path, label, system)?;
            }
            std::fs::write(obj_path, object)
                .map_err(|error| format!("could not write {}: {error}", obj_path.display()))?;
            Ok(AsmOutcome { in_tree: true, fallback_reason: None })
        }
        Err(inhouse::Unsupported(reason)) => {
            record_fallback(&reason, label);
            system(obj_path)?;
            Ok(AsmOutcome { in_tree: false, fallback_reason: Some(reason) })
        }
    }
}

/// Assembles the same listing with the system assembler and fails when its object differs.
///
/// The two objects are kept next to `obj_path` (`.intree` and `.system` suffixes) on a mismatch
/// so they can be compared with `cmp` and `otool`.
fn verify_against_system(
    object: &[u8],
    obj_path: &Path,
    label: &str,
    system: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let reference_path = sibling(obj_path, "system");
    system(&reference_path)?;
    let reference = std::fs::read(&reference_path)
        .map_err(|error| format!("could not read {}: {error}", reference_path.display()))?;
    let difference = match compare(&reference, object) {
        Comparison::Identical => {
            VERIFIED_EXACT.fetch_add(1, Ordering::Relaxed);
            trace("verified-exact", &object.len().to_string(), label);
            let _ = std::fs::remove_file(&reference_path);
            return Ok(());
        }
        Comparison::Equivalent => {
            VERIFIED_NORMALIZED.fetch_add(1, Ordering::Relaxed);
            trace("verified-normalized", &object.len().to_string(), label);
            // `ELEPHC_ASM_VERIFY_KEEP=1` keeps both objects of a normalized pair for `cmp`/`nm`.
            if std::env::var_os("ELEPHC_ASM_VERIFY_KEEP").is_some() {
                let _ = std::fs::write(sibling(obj_path, "intree"), object);
            } else {
                let _ = std::fs::remove_file(&reference_path);
            }
            return Ok(());
        }
        Comparison::Different(difference) => difference,
    };
    let ours_path = sibling(obj_path, "intree");
    let _ = std::fs::write(&ours_path, object);
    trace("MISMATCH", &difference, label);
    Err(format!(
        "ELEPHC_ASM_VERIFY: the in-tree assembler's object differs from the system assembler's \
         for {label}: {difference} (in-tree {} bytes, system {} bytes); kept {} and {}",
        object.len(),
        reference.len(),
        ours_path.display(),
        reference_path.display()
    ))
}

/// `obj_path` with `suffix` appended to its file name.
fn sibling(obj_path: &Path, suffix: &str) -> PathBuf {
    let mut name = obj_path.as_os_str().to_os_string();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

/// Assembles the listing file `asm_path` into `obj_path` for the CLI, honouring the CLI
/// switches ([`AsmMode::from_cli_env`]). `system` is the system assembler run on that file.
pub fn assemble_file(
    target: Target,
    asm_path: &Path,
    obj_path: &Path,
    system: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<AsmOutcome, String> {
    let mode = AsmMode::from_cli_env();
    if mode != AsmMode::System && applies_to(target) {
        if let Ok(text) = std::fs::read_to_string(asm_path) {
            return assemble_with(
                target,
                &text,
                obj_path,
                mode,
                &asm_path.display().to_string(),
                system,
            );
        }
    }
    system(obj_path)?;
    Ok(AsmOutcome { in_tree: false, fallback_reason: None })
}

/// Assembles an in-memory listing into `obj_path`, piping it to the system assembler's stdin
/// when that is needed. This is the entry the test harness uses for user and runtime listings.
pub fn assemble_text(
    target: Target,
    text: &str,
    obj_path: &Path,
    mode: AsmMode,
) -> Result<AsmOutcome, String> {
    let system = |out: &Path| system_assemble_stdin(target, text, out);
    assemble_with(target, text, obj_path, mode, &obj_path.display().to_string(), &system)
}

/// Pipes `text` to the target's system assembler, writing `obj_path`.
fn system_assemble_stdin(target: Target, text: &str, obj_path: &Path) -> Result<(), String> {
    let mut command = super::assembler_command(target)?;
    if target.platform == Platform::MacOS && target.apple_variant != AppleVariant::MacOS {
        command.args(["-x", "assembler"]);
    }
    command.arg("-o").arg(obj_path).arg("-");
    command.stdin(Stdio::piped());
    let mut child = command.spawn().map_err(|error| format!("failed to spawn assembler: {error}"))?;
    let written = child
        .stdin
        .as_mut()
        .ok_or_else(|| "assembler stdin missing".to_string())?
        .write_all(text.as_bytes());
    if let Err(error) = written {
        return Err(format!("failed to feed assembler: {error}"));
    }
    let status = child.wait().map_err(|error| format!("failed to wait for assembler: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("assembler failed".to_string())
    }
}


