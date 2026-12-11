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

use crate::codegen::platform::{AppleVariant, Arch, Platform, Target};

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
pub(crate) fn assemble_file(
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
    let mut command = super::assembler_command(target);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Serializes the tests that read the process-wide counters and environment.
    static LOCK: Mutex<()> = Mutex::new(());

    /// The macOS arm64 target the in-tree assembler applies to.
    fn mac_arm() -> Target {
        Target::new(Platform::MacOS, Arch::AArch64)
    }

    /// A scratch directory unique to one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("elephc_in_tree_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// `ELEPHC_TEST_ASM` values map onto modes; anything unknown is `Auto`.
    #[test]
    fn harness_switch_values_map_onto_modes() {
        assert_eq!(AsmMode::parse(None), AsmMode::Auto);
        assert_eq!(AsmMode::parse(Some("system")), AsmMode::System);
        assert_eq!(AsmMode::parse(Some("both")), AsmMode::Verify);
        assert_eq!(AsmMode::parse(Some("nonsense")), AsmMode::Auto);
    }

    /// The in-tree assembler applies to macOS arm64 and to no other target.
    #[test]
    fn only_macos_aarch64_is_in_tree() {
        assert!(applies_to(mac_arm()));
        assert!(!applies_to(Target::new(Platform::Linux, Arch::AArch64)));
        assert!(!applies_to(Target::new(Platform::Linux, Arch::X86_64)));
        assert!(!applies_to(Target::new(Platform::MacOS, Arch::X86_64)));
    }

    /// A target the in-tree assembler does not cover goes straight to the system closure and
    /// never touches the counters.
    #[test]
    fn other_targets_use_only_the_system_assembler() {
        let _guard = LOCK.lock().unwrap();
        let before = counters();
        let called = std::cell::Cell::new(0);
        let system = |_: &Path| {
            called.set(called.get() + 1);
            Ok(())
        };
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let outcome =
            assemble_with(target, "nop\n", Path::new("/nonexistent"), AsmMode::Auto, "t", &system)
                .unwrap();
        assert!(!outcome.in_tree);
        assert_eq!(called.get(), 1);
        assert_eq!(counters(), before);
    }

    /// A directive the in-tree assembler does not model (`.cfi_startproc`, in a balanced frame
    /// that `as` accepts silently) is refused, counted as a fallback and handed to the system
    /// closure, whose non-empty object is the one left behind.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn an_unsupported_directive_falls_back_to_the_system_assembler() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("fallback");
        let object = dir.join("out.o");
        let listing =
            ".globl _main\n.p2align 2\n_main:\n.cfi_startproc\n    ret\n.cfi_endproc\n";
        let before = counters();
        let outcome = assemble_text(mac_arm(), listing, &object, AsmMode::Auto)
            .unwrap_or_else(|error| panic!("{error}"));
        let after = counters();
        assert!(!outcome.in_tree);
        let reason = outcome.fallback_reason.expect("the refusal is reported");
        assert_eq!(reason, "directive: .cfi_startproc");
        assert_eq!(after.in_tree, before.in_tree);
        assert_eq!(after.fallbacks, before.fallbacks + 1);
        let size = std::fs::metadata(&object).expect("the system assembler wrote the object").len();
        assert!(size > 0, "the object is empty");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A listing with a directive the in-tree assembler refuses (`.subsections_via_symbols`)
    /// falls back to `as`, and the object that results still links and runs.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_fallback_listing_still_links_and_runs() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("fallback_run");
        let object = dir.join("out.o");
        let listing = ".globl _main\n.p2align 2\n_main:\n    mov x0, #7\n    ret\n.subsections_via_symbols\n";
        let outcome = assemble_text(mac_arm(), listing, &object, AsmMode::Auto)
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(!outcome.in_tree);
        let reason = outcome.fallback_reason.expect("the refusal is reported");
        assert!(reason.contains("subsections_via_symbols"), "{reason}");
        let exe = dir.join("prog");
        let link = std::process::Command::new("cc").arg(&object).arg("-o").arg(&exe).output().unwrap();
        assert!(link.status.success(), "{}", String::from_utf8_lossy(&link.stderr));
        let run = std::process::Command::new(&exe).status().unwrap();
        assert_eq!(run.code(), Some(7));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A supported listing is assembled in process, counted, and verified byte-for-byte against
    /// the system assembler in `Verify` mode.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn verify_mode_accepts_a_supported_listing_and_counts_it() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("verify");
        let object = dir.join("out.o");
        let listing = ".globl _main\n.p2align 2\n_main:\n    mov x0, #7\n    bl _other\n    ret\n";
        let before = counters();
        let outcome = assemble_text(mac_arm(), listing, &object, AsmMode::Verify).unwrap();
        assert!(outcome.in_tree);
        assert_eq!(counters().in_tree, before.in_tree + 1);
        assert!(!sibling(&object, "system").exists(), "a verified pair leaves no reference file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The forms main's emitter writes that the branch's did not: trailing `;` and `//`
    /// comments on instructions and labels, `.comm` symbols (undefined externals carrying their
    /// size in the object, as `as` writes them), forward references to local labels, and several
    /// undefined and exported symbols whose table order `as` decides.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn comments_commons_and_symbol_order_match_the_system_assembler() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("forms");
        let object = dir.join("out.o");
        let listing = "\
.text
.globl _main
.p2align 2
_main:
    bl _helper                     ; forward reference to a local symbol
    adrp x0, _counter@PAGE         // a common symbol
    add x0, x0, _counter@PAGEOFF
    bl _undefined_b
    bl _undefined_a
    ret
_helper: ; a label with a comment
    ret
.globl _zed
_zed:
    ret
.globl _alpha
_alpha:
    ret
.data
.p2align 3
_table:
    .quad _helper
    .quad _undefined_a
.comm _counter, 8, 3
";
        let before = counters();
        let outcome = assemble_text(mac_arm(), listing, &object, AsmMode::Verify)
            .unwrap_or_else(|error| panic!("{error}"));
        let after = counters();
        assert!(outcome.in_tree, "fell back: {:?}", outcome.fallback_reason);
        assert!(
            after.verified_exact + after.verified_normalized
                > before.verified_exact + before.verified_normalized
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A label and a directive on one line, with a comment marker inside the string, is never
    /// assembled into a different object: in `Verify` mode the call either yields an object equal
    /// to `as`'s or falls back to `as`.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_label_and_string_directive_on_one_line_never_differs_from_the_system_assembler() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("label_string");
        for (name, line) in [
            ("semi", "Lstr: .ascii \"a;b\""),
            ("slashes", "Lstr: .ascii \"a//b\""),
            ("comment", "Lstr: .ascii \"ab\" ; note"),
        ] {
            let object = dir.join(format!("{name}.o"));
            let listing = format!(".globl _main\n.p2align 2\n_main:\n    ret\n.data\n{line}\n");
            let outcome = assemble_text(mac_arm(), &listing, &object, AsmMode::Verify)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(
                outcome.in_tree || outcome.fallback_reason.is_some(),
                "{name}: neither verified nor refused"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Verify mode reports a difference loudly: with a reference closure that writes other
    /// bytes, the call fails, names both objects and keeps them for inspection.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn verify_mode_fails_loudly_on_a_difference() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("mismatch");
        let object = dir.join("out.o");
        let listing = ".globl _main\n.p2align 2\n_main:\n    ret\n";
        let liar = |out: &Path| std::fs::write(out, b"not the same").map_err(|e| e.to_string());
        let error = assemble_with(mac_arm(), listing, &object, AsmMode::Verify, "liar", &liar)
            .expect_err("a differing reference must fail");
        assert!(error.contains("ELEPHC_ASM_VERIFY"), "{error}");
        assert!(sibling(&object, "intree").exists());
        assert!(sibling(&object, "system").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
