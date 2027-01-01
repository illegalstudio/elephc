//! Purpose:
//! Builds and caches a flat `libSystem.tbd` for the macOS arm64 link: every symbol the SDK's
//! `libSystem.B.tbd` umbrella and its re-exported libraries export for arm64, in one file, so
//! `ld` reads one text file instead of the umbrella plus about forty re-exported ones.
//!
//! Called from:
//! - `crate::linker::link_with_plan_and_inputs()` for every macOS executable link.
//! - `tests/codegen/support/runner.rs` for the harness link, through `elephc::libsystem`.
//!
//! Key details:
//! - Only `-syslibroot` changes (to a cache directory holding `usr/lib/libSystem.tbd`); the
//!   install name and versions are copied from the SDK, so the output's `LC_LOAD_DYLIB` and
//!   every bind are what the real SDK produces. A link that needs any other SDK library or a
//!   framework never uses the stub (`plan_allows_stub`), because `-syslibroot` also roots those.
//! - Fails open everywhere: unreadable tbd, unknown tbd version, a `$ld$` directive that could
//!   apply to the deployment target, a cache that cannot be written, or a link that fails with
//!   the stub all end in the exact link against the real SDK that was used before.
//! - `ELEPHC_LIBSYSTEM=sdk` forces the real SDK; `ELEPHC_LIBSYSTEM_VERIFY=1` links both ways and
//!   fails when the outputs differ beyond `LC_UUID` and the code-signature blob;
//!   `ELEPHC_LIBSYSTEM_TRACE=1|<path>` reports every stub link and fallback.
//! - The stub is keyed by SDK path, SDK version, and the size and mtime of the SDK's tbd, and is
//!   published with write-to-temp plus rename so concurrent links never see a partial file.
//! - The stub directory lives under the runtime-object cache directory, owner-checked and
//!   restricted to 0700 on every call before any stub is trusted; no usable directory is a
//!   fallback to the real SDK.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::link_plan::{LinkItem, LinkPlan};

/// Which libSystem the macOS link reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StubMode {
    /// The cached flat stub where it applies, the real SDK otherwise or on any failure.
    Auto,
    /// The real SDK only (`ELEPHC_LIBSYSTEM=sdk`).
    Sdk,
    /// Both; any difference beyond UUID and signature is an error.
    Verify,
}

impl StubMode {
    /// Reads `ELEPHC_LIBSYSTEM` and `ELEPHC_LIBSYSTEM_VERIFY`.
    pub fn from_env() -> Self {
        if matches!(std::env::var("ELEPHC_LIBSYSTEM").as_deref(), Ok("sdk")) {
            return Self::Sdk;
        }
        match std::env::var("ELEPHC_LIBSYSTEM_VERIFY").as_deref() {
            Ok("") | Ok("0") | Err(_) => Self::Auto,
            Ok(_) => Self::Verify,
        }
    }
}

/// Links that used the stub in this process.
static STUB_LINKS: AtomicUsize = AtomicUsize::new(0);
/// Links that fell back to the real SDK after trying, or declining, the stub.
static FALLBACKS: AtomicUsize = AtomicUsize::new(0);
/// Links verified identical to the real-SDK link.
static VERIFIED: AtomicUsize = AtomicUsize::new(0);

/// Returns `(stub links, fallbacks, verified)` for this process.
pub fn counters() -> (usize, usize, usize) {
    (
        STUB_LINKS.load(Ordering::Relaxed),
        FALLBACKS.load(Ordering::Relaxed),
        VERIFIED.load(Ordering::Relaxed),
    )
}

/// Appends one record to stderr or to the file named by `ELEPHC_LIBSYSTEM_TRACE`, if set.
fn trace(kind: &str, detail: &str) {
    let Ok(destination) = std::env::var("ELEPHC_LIBSYSTEM_TRACE") else {
        return;
    };
    let detail: String = detail.chars().filter(|c| !c.is_control()).take(200).collect();
    let line = format!("{kind}\t{detail}\n");
    if destination.is_empty() || destination == "1" {
        eprint!("libsystem-trace {line}");
    } else if let Ok(mut file) =
        std::fs::OpenOptions::new().create(true).append(true).open(&destination)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Whether a plan can link against a stub root: it needs no SDK library other than libSystem and
/// no framework, since `-syslibroot` roots those lookups too. Archives by path are unaffected.
pub fn plan_allows_stub(plan: &LinkPlan) -> bool {
    plan.items().iter().all(|item| match item {
        LinkItem::NamedLibrary { name, .. } => name == "System",
        LinkItem::Framework(_) => false,
        LinkItem::StaticArchive { .. } | LinkItem::SearchPath(_) | LinkItem::UndefinedSymbol { .. } => true,
    })
}

/// The exported names of one flattened library, by tbd key.
#[derive(Default, Debug)]
struct Exports {
    symbols: BTreeSet<String>,
    weak: BTreeSet<String>,
    tls: BTreeSet<String>,
    objc_classes: BTreeSet<String>,
    objc_eh_types: BTreeSet<String>,
    objc_ivars: BTreeSet<String>,
}

/// One tbd document: the fields the flattening needs.
#[derive(Default, Debug)]
struct Doc {
    install_name: String,
    current_version: Option<String>,
    compatibility_version: Option<String>,
    reexported: Vec<String>,
    exports: Exports,
}

/// Whether a tbd target list applies to an arm64 macOS link.
fn targets_apply(targets: &[String]) -> bool {
    targets.iter().any(|t| t == "arm64e-macos" || t == "arm64-macos")
}

/// Splits the text of a YAML flow list (`[ a, 'b', c ]`, after the `[`) into its elements.
/// Returns the elements and whether the closing `]` was found on this text.
fn split_flow(text: &str, out: &mut Vec<String>) -> bool {
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    let push = |current: &mut String, out: &mut Vec<String>| {
        let item = current.trim().to_string();
        if !item.is_empty() {
            out.push(item);
        }
        current.clear();
    };
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => {
                if chars.peek() == Some(&q) {
                    current.push(q);
                    chars.next();
                } else {
                    quote = None;
                }
            }
            Some(_) => current.push(c),
            None => match c {
                '\'' | '"' => quote = Some(c),
                ',' => push(&mut current, out),
                ']' => {
                    push(&mut current, out);
                    return true;
                }
                _ => current.push(c),
            },
        }
    }
    push(&mut current, out);
    false
}

/// Reads a flow list whose first line is `rest` (the text after `key:`), consuming further lines
/// until `]`. A block list or scalar is refused: the flattening only understands what it can
/// prove it read completely.
fn read_flow(rest: &str, lines: &mut std::iter::Peekable<std::str::Lines<'_>>) -> Result<Vec<String>, String> {
    let rest = rest.trim();
    let Some(body) = rest.strip_prefix('[') else {
        return Err(format!("tbd list is not a flow list: '{rest}'"));
    };
    let mut out = Vec::new();
    let mut done = split_flow(body, &mut out);
    while !done {
        let line = lines.next().ok_or("tbd flow list is not closed")?;
        done = split_flow(line, &mut out);
    }
    Ok(out)
}

/// Strips one level of quotes from a scalar.
fn scalar(value: &str) -> String {
    value.trim().trim_matches('\'').trim_matches('"').to_string()
}

/// Parses every document of a tbd v4 file; any construct it does not know is an error.
fn parse_tbd(text: &str) -> Result<Vec<Doc>, String> {
    let mut docs: Vec<Doc> = Vec::new();
    let mut lines = text.lines().peekable();
    let mut section = String::new();
    let mut entry_applies = false;
    while let Some(line) = lines.next() {
        if line.starts_with("--- ") {
            docs.push(Doc::default());
            section.clear();
            continue;
        }
        if line.starts_with("...") || line.trim().is_empty() {
            continue;
        }
        let Some(doc) = docs.last_mut() else {
            return Err("tbd text before the first document".into());
        };
        let trimmed = line.trim_start();
        let body = trimmed.strip_prefix("- ").unwrap_or(trimmed);
        let Some((key, rest)) = body.split_once(':') else { continue };
        if !line.starts_with(' ') && !line.starts_with('\t') {
            section = key.to_string();
            match key {
                "tbd-version" if scalar(rest) != "4" => {
                    return Err(format!("unsupported tbd-version {}", scalar(rest)));
                }
                "install-name" => doc.install_name = scalar(rest),
                "current-version" => doc.current_version = Some(scalar(rest)),
                "compatibility-version" => doc.compatibility_version = Some(scalar(rest)),
                "targets" => {
                    read_flow(rest, &mut lines)?;
                }
                _ => {}
            }
            continue;
        }
        let collects = matches!(section.as_str(), "exports" | "reexports");
        if key == "targets" && (collects || section == "reexported-libraries") {
            entry_applies = targets_apply(&read_flow(rest, &mut lines)?);
            continue;
        }
        if section == "reexported-libraries" && key == "libraries" {
            let libs = read_flow(rest, &mut lines)?;
            if entry_applies {
                doc.reexported.extend(libs);
            }
            continue;
        }
        if collects {
            let target = match key {
                "symbols" => Some(&mut doc.exports.symbols),
                "weak-symbols" => Some(&mut doc.exports.weak),
                "thread-local-symbols" => Some(&mut doc.exports.tls),
                "objc-classes" => Some(&mut doc.exports.objc_classes),
                "objc-eh-types" => Some(&mut doc.exports.objc_eh_types),
                "objc-ivars" => Some(&mut doc.exports.objc_ivars),
                _ => None,
            };
            if let Some(set) = target {
                let names = read_flow(rest, &mut lines)?;
                if entry_applies {
                    set.extend(names);
                }
            }
        }
    }
    Ok(docs)
}

/// Rejects a `$ld$` directive that could change resolution for a deployment target `min_os`.
/// Directives name the OS they apply to (`$os10.12$`); one without a version, or for a version
/// at or above the target, is something the flattening cannot reproduce.
fn check_ld_directives(names: &BTreeSet<String>, min_os: &str) -> Result<(), String> {
    let target: u32 = min_os.split('.').next().and_then(|m| m.parse().ok()).ok_or("unparsable minimum OS")?;
    for name in names.iter().filter(|n| n.starts_with("$ld$")) {
        let major = name
            .split('$')
            .find_map(|part| part.strip_prefix("os"))
            .and_then(|v| v.split('.').next())
            .and_then(|m| m.parse::<u32>().ok());
        match major {
            Some(major) if major < target => {}
            _ => return Err(format!("$ld$ directive may apply to {min_os}: {name}")),
        }
    }
    Ok(())
}

/// Renders the flat stub for `root_install_name` from the parsed documents of the umbrella tbd.
fn flatten(docs: &[Doc], root_install_name: &str, min_os: &str) -> Result<String, String> {
    let find = |name: &str| docs.iter().find(|d| d.install_name == name);
    let root = find(root_install_name).ok_or("umbrella document not found")?;
    let mut seen: Vec<&str> = vec![root.install_name.as_str()];
    let mut queue: Vec<&Doc> = vec![root];
    let mut all = Exports::default();
    while let Some(doc) = queue.pop() {
        all.symbols.extend(doc.exports.symbols.iter().cloned());
        all.weak.extend(doc.exports.weak.iter().cloned());
        all.tls.extend(doc.exports.tls.iter().cloned());
        all.objc_classes.extend(doc.exports.objc_classes.iter().cloned());
        all.objc_eh_types.extend(doc.exports.objc_eh_types.iter().cloned());
        all.objc_ivars.extend(doc.exports.objc_ivars.iter().cloned());
        for library in &doc.reexported {
            if seen.contains(&library.as_str()) {
                continue;
            }
            let next = find(library).ok_or_else(|| format!("re-exported library {library} not in the umbrella tbd"))?;
            seen.push(next.install_name.as_str());
            queue.push(next);
        }
    }
    for set in [&all.symbols, &all.weak, &all.tls] {
        check_ld_directives(set, min_os)?;
    }
    all.symbols.retain(|n| !n.starts_with("$ld$"));
    all.weak.retain(|n| !n.starts_with("$ld$"));
    all.tls.retain(|n| !n.starts_with("$ld$"));
    let mut out = String::from("--- !tapi-tbd\ntbd-version:     4\ntargets:         [ arm64-macos ]\n");
    out.push_str(&format!("install-name:    '{}'\n", root.install_name));
    if let Some(version) = &root.current_version {
        out.push_str(&format!("current-version: {version}\n"));
    }
    if let Some(version) = &root.compatibility_version {
        out.push_str(&format!("compatibility-version: {version}\n"));
    }
    out.push_str("exports:\n  - targets:         [ arm64-macos ]\n");
    for (key, set) in [
        ("symbols", &all.symbols),
        ("weak-symbols", &all.weak),
        ("thread-local-symbols", &all.tls),
        ("objc-classes", &all.objc_classes),
        ("objc-eh-types", &all.objc_eh_types),
        ("objc-ivars", &all.objc_ivars),
    ] {
        if set.is_empty() {
            continue;
        }
        out.push_str(&format!("    {key}:"));
        for (index, name) in set.iter().enumerate() {
            out.push_str(if index == 0 { " [ " } else { ",\n      " });
            out.push('\'');
            out.push_str(&name.replace('\'', "''"));
            out.push('\'');
        }
        out.push_str(" ]\n");
    }
    out.push_str("...\n");
    Ok(out)
}

/// Returns the cache directory name for one SDK state: path, version, and the tbd's size/mtime.
pub fn cache_key(sdk_path: &str, version: &str, tbd_len: u64, tbd_mtime_ns: u128) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let material = format!("libsystem-stub-v1\0{sdk_path}\0{version}\0{tbd_len}\0{tbd_mtime_ns}");
    for byte in material.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Returns a `-syslibroot` directory whose `usr/lib/libSystem.tbd` is the flat stub for the SDK,
/// generating and publishing it on first use.
///
/// The stubs live in `libsystem-stub` inside the runtime-object cache directory
/// (`ELEPHC_RUNTIME_CACHE_DIR` or the cache root), which is checked and hardened on every call,
/// before any stub already present is trusted: a directory another user pre-created could
/// otherwise plant a `libSystem.tbd`. When it is unusable the per-user temporary fallback is
/// used, and when neither is, the error sends the caller to the real SDK.
pub fn stub_root(sdk_path: &str, version: &str, min_os: &str) -> Result<PathBuf, String> {
    let (requested, fallback) = crate::runtime_cache::runtime_object_cache_candidates();
    stub_root_in(requested, fallback, sdk_path, version, min_os)
}

/// Same as [`stub_root`] with the requested cache directory and its fallback given by the
/// caller; the hardening decision runs here, before the published-stub early return.
fn stub_root_in(
    requested: PathBuf,
    fallback: PathBuf,
    sdk_path: &str,
    version: &str,
    min_os: &str,
) -> Result<PathBuf, String> {
    let stubs = crate::runtime_cache::usable_cache_dir_in(requested, fallback)?.join("libsystem-stub");
    let tbd = Path::new(sdk_path).join("usr/lib/libSystem.tbd");
    let meta = std::fs::metadata(&tbd).map_err(|e| format!("cannot stat {}: {e}", tbd.display()))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let root = stubs.join(cache_key(sdk_path, version, meta.len(), mtime));
    let target = root.join("usr/lib/libSystem.tbd");
    if target.is_file() {
        return Ok(root);
    }
    let text = std::fs::read_to_string(&tbd).map_err(|e| format!("cannot read {}: {e}", tbd.display()))?;
    let docs = parse_tbd(&text)?;
    let first = docs.first().ok_or("empty tbd")?;
    let stub = flatten(&docs, &first.install_name.clone(), min_os)?;
    let dir = root.join("usr/lib");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let temporary = dir.join(format!(
        ".libSystem.tbd.{}.{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
    ));
    // `create_new` refuses an existing path, a planted symlink included, instead of writing
    // through it with this user's permissions.
    let write_exclusive = || -> std::io::Result<()> {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary)?;
        file.write_all(stub.as_bytes())
    };
    if let Err(e) = write_exclusive() {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("cannot write stub: {e}"));
    }
    std::fs::rename(&temporary, &target).map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        format!("cannot publish stub: {e}")
    })?;
    Ok(root)
}

/// Zeroes `LC_UUID` and the `LC_CODE_SIGNATURE` blob of a 64-bit little-endian Mach-O image.
fn normalize_macho(image: &[u8]) -> Result<Vec<u8>, String> {
    let word = |at: usize| -> Result<u32, String> {
        image.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "truncated Mach-O".to_string())
    };
    if word(0)? != 0xfeed_facf {
        return Err("not a 64-bit little-endian Mach-O".into());
    }
    let mut out = image.to_vec();
    let (ncmds, mut at) = (word(16)?, 32usize);
    for _ in 0..ncmds {
        let (cmd, size) = (word(at)?, word(at + 4)? as usize);
        match cmd {
            0x1b => out.get_mut(at + 8..at + 24).ok_or("truncated LC_UUID")?.fill(0),
            0x1d => {
                let (off, len) = (word(at + 8)? as usize, word(at + 12)? as usize);
                out.get_mut(off..off + len).ok_or("LC_CODE_SIGNATURE outside the file")?.fill(0);
            }
            _ => {}
        }
        if size == 0 {
            return Err("zero-sized load command".into());
        }
        at += size;
    }
    Ok(out)
}

/// Compares two linked images, ignoring only `LC_UUID` and the code-signature blob.
pub fn images_match(a: &[u8], b: &[u8]) -> Result<(), String> {
    let (a, b) = (normalize_macho(a)?, normalize_macho(b)?);
    if a.len() != b.len() {
        return Err(format!("sizes differ: {} vs {}", a.len(), b.len()));
    }
    match a.iter().zip(&b).position(|(x, y)| x != y) {
        None => Ok(()),
        Some(offset) => Err(format!("first difference at byte {offset}")),
    }
}

/// Returns a fresh private directory and, inside it, the path of the `ELEPHC_LIBSYSTEM_VERIFY`
/// probe link for the output `out`.
///
/// The probe keeps the output's file name, because the ad-hoc signature embeds it as the
/// identifier. Its directory is private (unpredictable name, created exclusively, mode `0700`):
/// a predictable one beside the output could be pre-created as a symlink by another user, and
/// the second link would then write through it. The caller removes the directory.
fn verify_probe_path(out: &Path) -> Result<(PathBuf, PathBuf), String> {
    let probe_dir = crate::linker::archive_dedup::create_private_dir("elephc-libsystem-verify-")
        .ok_or("cannot create a private directory for the ELEPHC_LIBSYSTEM_VERIFY probe")?;
    let probe = probe_dir.join(out.file_name().unwrap_or_default());
    Ok((probe_dir, probe))
}

/// Links once through `run` according to `mode`, with the stub where it applies.
///
/// `run(syslibroot, out)` performs one complete link of the caller's command with that SDK root
/// and output path. `sdk_path` is the real SDK. The returned output is the real link's whenever
/// the stub link was not used or failed, so diagnostics are exactly the pre-stub ones.
pub fn link_with_stub(
    mode: StubMode,
    eligible: bool,
    sdk_path: &str,
    version: &str,
    out: &Path,
    run: &dyn Fn(&OsStr, &Path) -> std::io::Result<Output>,
) -> Result<Output, String> {
    let real = |out: &Path| run(OsStr::new(sdk_path), out).map_err(|e| format!("failed to run the linker: {e}"));
    if mode == StubMode::Sdk || !eligible {
        return real(out);
    }
    let root = match stub_root(sdk_path, version, version) {
        Ok(root) => root,
        Err(reason) => {
            FALLBACKS.fetch_add(1, Ordering::Relaxed);
            trace("fallback", &reason);
            return real(out);
        }
    };
    if mode == StubMode::Verify {
        let reference = real(out)?;
        if !reference.status.success() {
            return Ok(reference);
        }
        let (probe_dir, probe) = verify_probe_path(out)?;
        let stubbed = run(root.as_os_str(), &probe).map_err(|e| format!("failed to run the linker: {e}"))?;
        let verdict = if stubbed.status.success() {
            match (std::fs::read(out), std::fs::read(&probe)) {
                (Ok(a), Ok(b)) => images_match(&a, &b),
                _ => Err("cannot read the linked images".to_string()),
            }
        } else {
            Err(format!("the stub link failed: {}", String::from_utf8_lossy(&stubbed.stderr)))
        };
        let _ = std::fs::remove_dir_all(&probe_dir);
        verdict.map_err(|why| format!("ELEPHC_LIBSYSTEM_VERIFY: the stub link differs from the SDK link: {why}"))?;
        VERIFIED.fetch_add(1, Ordering::Relaxed);
        return Ok(reference);
    }
    match run(root.as_os_str(), out) {
        Ok(output) if output.status.success() => {
            STUB_LINKS.fetch_add(1, Ordering::Relaxed);
            trace("stub", "ok");
            Ok(output)
        }
        other => {
            FALLBACKS.fetch_add(1, Ordering::Relaxed);
            let why = match other {
                Ok(output) => String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or("").to_string(),
                Err(error) => error.to_string(),
            };
            trace("fallback", &format!("stub link failed: {why}"));
            real(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UMBRELLA: &str = "--- !tapi-tbd\ntbd-version:     4\ntargets:         [ x86_64-macos, arm64e-macos ]\ninstall-name:    '/usr/lib/libSystem.B.dylib'\ncurrent-version: 1359.40.3\nreexported-libraries:\n  - targets:         [ x86_64-macos, arm64e-macos ]\n    libraries:       [ '/usr/lib/system/libfoo.dylib' ]\nexports:\n  - targets:         [ x86_64-macos ]\n    symbols:         [ _x86_only ]\n  - targets:         [ arm64e-macos ]\n    symbols:         [ _umbrella,\n                       '_quoted' ]\n--- !tapi-tbd\ntbd-version:     4\ntargets:         [ arm64e-macos ]\ninstall-name:    '/usr/lib/system/libfoo.dylib'\nparent-umbrella:\n  - targets:         [ arm64e-macos ]\n    umbrella:        System\nexports:\n  - targets:         [ arm64e-macos ]\n    symbols:         [ _foo ]\n    weak-symbols:    [ _weakfoo ]\n    thread-local-symbols: [ _tlsfoo ]\n...\n";

    /// The flat stub holds arm64 symbols of the umbrella and its re-exports, by kind, and drops others.
    #[test]
    fn flatten_unions_arm64_exports_across_reexported_libraries() {
        let docs = parse_tbd(UMBRELLA).unwrap();
        let stub = flatten(&docs, "/usr/lib/libSystem.B.dylib", "27.2").unwrap();
        for wanted in ["'_umbrella'", "'_quoted'", "'_foo'", "'_weakfoo'", "'_tlsfoo'", "weak-symbols:", "thread-local-symbols:"] {
            assert!(stub.contains(wanted), "{wanted} missing from:\n{stub}");
        }
        assert!(!stub.contains("_x86_only"));
        assert!(stub.contains("install-name:    '/usr/lib/libSystem.B.dylib'"));
        assert!(stub.contains("current-version: 1359.40.3"));
    }

    /// An unreadable or unsupported tbd is an error (the caller then links the real SDK).
    #[test]
    fn unsupported_tbd_input_is_an_error() {
        assert!(parse_tbd(&UMBRELLA.replace("tbd-version:     4", "tbd-version:     3")).is_err());
        let block = UMBRELLA.replace("symbols:         [ _foo ]", "symbols:\n      - _foo");
        assert!(parse_tbd(&block).is_err());
        let missing = UMBRELLA.replace("/usr/lib/system/libfoo.dylib' ]\nexports", "/usr/lib/system/libbar.dylib' ]\nexports");
        let docs = parse_tbd(&missing).unwrap();
        assert!(flatten(&docs, "/usr/lib/libSystem.B.dylib", "27.2").is_err());
        let result = stub_root("/nonexistent/elephc/MacOSX.sdk", "27.2", "27.2");
        assert!(result.is_err());
    }

    /// `$ld$` directives for old OSes are dropped; ones that may apply to the target refuse the stub.
    #[test]
    fn ld_directives_are_dropped_for_old_os_and_refused_otherwise() {
        let old = UMBRELLA.replace("_foo ]", "_foo, '$ld$add$os10.12$_old' ]");
        let stub = flatten(&parse_tbd(&old).unwrap(), "/usr/lib/libSystem.B.dylib", "27.2").unwrap();
        assert!(!stub.contains("$ld$"));
        let new = UMBRELLA.replace("_foo ]", "_foo, '$ld$hide$os27.2$_x' ]");
        assert!(flatten(&parse_tbd(&new).unwrap(), "/usr/lib/libSystem.B.dylib", "27.2").is_err());
        let unversioned = UMBRELLA.replace("_foo ]", "_foo, '$ld$previous$/usr/lib/x.dylib$$1$3.0$5.0$_y' ]");
        assert!(flatten(&parse_tbd(&unversioned).unwrap(), "/usr/lib/libSystem.B.dylib", "27.2").is_err());
    }

    /// The cache key changes with the SDK path, version, and the tbd's size or mtime.
    #[test]
    fn cache_key_changes_with_the_sdk() {
        let base = cache_key("/sdk/A.sdk", "27.2", 100, 5);
        assert_eq!(base, cache_key("/sdk/A.sdk", "27.2", 100, 5));
        for other in [
            cache_key("/sdk/B.sdk", "27.2", 100, 5),
            cache_key("/sdk/A.sdk", "27.3", 100, 5),
            cache_key("/sdk/A.sdk", "27.2", 101, 5),
            cache_key("/sdk/A.sdk", "27.2", 100, 6),
        ] {
            assert_ne!(base, other);
        }
    }

    /// Stub eligibility: archives and search paths are fine, other libraries and frameworks are not.
    #[test]
    fn plan_allows_stub_only_without_sdk_libraries_or_frameworks() {
        let mut plan = LinkPlan::new();
        plan.push(LinkItem::SearchPath(PathBuf::from("/x")));
        assert!(plan_allows_stub(&plan));
        plan.push(LinkItem::Framework("CoreFoundation".into()));
        assert!(!plan_allows_stub(&plan));
        let mut named = LinkPlan::new();
        named.push(LinkItem::named_user("iconv"));
        assert!(!plan_allows_stub(&named));
    }

    /// Builds a minimal 64-bit Mach-O image with an `LC_UUID` and an `LC_CODE_SIGNATURE`.
    fn image(uuid: u8, signature: u8, body: u8) -> Vec<u8> {
        let mut bytes = vec![0u8; 32 + 24 + 16 + 8 + 8];
        bytes[0..4].copy_from_slice(&0xfeed_facf_u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&2u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&40u32.to_le_bytes());
        bytes[32..36].copy_from_slice(&0x1b_u32.to_le_bytes());
        bytes[36..40].copy_from_slice(&24u32.to_le_bytes());
        bytes[40..56].fill(uuid);
        bytes[56..60].copy_from_slice(&0x1d_u32.to_le_bytes());
        bytes[60..64].copy_from_slice(&16u32.to_le_bytes());
        bytes[64..68].copy_from_slice(&80u32.to_le_bytes());
        bytes[68..72].copy_from_slice(&8u32.to_le_bytes());
        bytes[72..80].fill(body);
        bytes[80..88].fill(signature);
        bytes
    }

    /// Verification ignores UUID and signature bytes only.
    #[test]
    fn images_match_ignores_only_uuid_and_signature() {
        assert!(images_match(&image(1, 2, 3), &image(9, 8, 3)).is_ok());
        assert!(images_match(&image(1, 2, 3), &image(1, 2, 4)).is_err());
        assert!(images_match(b"not macho", &image(1, 2, 3)).is_err());
    }

    /// Creates a fresh scratch directory holding a fake SDK whose `libSystem.tbd` is `UMBRELLA`.
    fn scratch_with_fake_sdk(tag: &str) -> (PathBuf, PathBuf) {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let scratch = std::env::temp_dir().join(format!("elephc-stub-test-{tag}-{}-{nanos}", std::process::id()));
        let sdk = scratch.join("fake.sdk");
        std::fs::create_dir_all(sdk.join("usr/lib")).unwrap();
        std::fs::write(sdk.join("usr/lib/libSystem.tbd"), UMBRELLA).unwrap();
        (scratch, sdk)
    }

    /// A group/world-writable cache base is restricted to 0700 before a stub is published, and
    /// again before an already published stub is trusted (the early-return path).
    #[test]
    fn stub_cache_base_is_hardened_before_publishing_and_before_trusting() {
        use std::os::unix::fs::PermissionsExt;
        let (scratch, sdk) = scratch_with_fake_sdk("harden");
        let base = scratch.join("base");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o777)).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let sdk_path = sdk.to_str().unwrap();
        let unused_fallback = scratch.join("fallback");
        let root = stub_root_in(base.clone(), unused_fallback.clone(), sdk_path, "27.2", "27.2").unwrap();
        assert_eq!(mode(&base), 0o700);
        assert!(root.starts_with(base.join("libsystem-stub")));
        assert!(root.join("usr/lib/libSystem.tbd").is_file());
        // The stub now exists: loosening the base again must be undone before it is trusted.
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o777)).unwrap();
        let again = stub_root_in(base.clone(), unused_fallback, sdk_path, "27.2", "27.2").unwrap();
        assert_eq!(again, root);
        assert_eq!(mode(&base), 0o700);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// When neither the requested directory nor the fallback can be used the stub is refused, so
    /// `link_with_stub` takes its `Err` branch and links the real SDK.
    #[test]
    fn unusable_cache_directories_refuse_the_stub() {
        let (scratch, sdk) = scratch_with_fake_sdk("unusable");
        let file = scratch.join("regular-file");
        std::fs::write(&file, b"x").unwrap();
        let result = stub_root_in(file.clone(), file.join("fallback"), sdk.to_str().unwrap(), "27.2", "27.2");
        assert!(result.is_err(), "{result:?}");
        assert!(!scratch.join("libsystem-stub").exists());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// The verification probe is linked in a fresh owner-only directory that is neither beside
    /// the output nor named after the process id, and keeps the output's file name.
    #[test]
    fn verify_probe_uses_a_private_directory_and_keeps_the_output_name() {
        use std::os::unix::fs::PermissionsExt;
        let out = Path::new("/tmp/elephc-verify-output-dir/app");
        let (first_dir, first) = verify_probe_path(out).unwrap();
        let (second_dir, second) = verify_probe_path(out).unwrap();
        assert_eq!(first.file_name(), out.file_name());
        assert_eq!(first.parent(), Some(first_dir.as_path()));
        assert_ne!(first_dir, second_dir, "every probe gets its own directory");
        assert_ne!(first_dir.parent(), out.parent(), "the probe directory is not beside the output");
        assert!(!first_dir.to_string_lossy().ends_with(&std::process::id().to_string()));
        let mode = std::fs::metadata(&first_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert!(!first.exists() && !second.exists());
        let _ = std::fs::remove_dir(&first_dir);
        let _ = std::fs::remove_dir(&second_dir);
    }

    /// With the stub declined the real SDK is linked; a failing stub link falls back to it.
    #[test]
    fn fallback_links_the_real_sdk_and_reports_its_output() {
        use std::os::unix::process::ExitStatusExt;
        let ok = |code: i32| Output { status: std::process::ExitStatus::from_raw(code << 8), stdout: vec![], stderr: b"boom".to_vec() };
        let seen = std::cell::RefCell::new(Vec::new());
        let run = |root: &OsStr, _out: &Path| -> std::io::Result<Output> {
            seen.borrow_mut().push(root.to_string_lossy().into_owned());
            Ok(ok(if root == OsStr::new("/real.sdk") { 0 } else { 1 }))
        };
        let out = Path::new("/tmp/elephc-never-written");
        let declined = link_with_stub(StubMode::Auto, false, "/real.sdk", "27.2", out, &run).unwrap();
        assert!(declined.status.success());
        let forced = link_with_stub(StubMode::Sdk, true, "/real.sdk", "27.2", out, &run).unwrap();
        assert!(forced.status.success());
        assert_eq!(*seen.borrow(), ["/real.sdk", "/real.sdk"]);
        // An SDK without a readable tbd cannot produce a stub: the real SDK is linked.
        let unreadable = link_with_stub(StubMode::Auto, true, "/real.sdk", "27.2", out, &run).unwrap();
        assert!(unreadable.status.success());
        assert_eq!(seen.borrow().last().unwrap(), "/real.sdk");
    }
}
