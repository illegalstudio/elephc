//! Purpose:
//! Compiles and runs the committed PHP 8.3-era `ext/ffi/tests` cases.
//!
//! Called from:
//! - `cargo test` through the codegen integration harness.
//!
//! Key details:
//! - The cases live in the sibling module `ffi_php_src_cases.rs`; each test carries its PHP
//!   source and assertion inline, matching the ordinary Elephc `compile_and_run` fixture
//!   style. No `.phpt` file is committed or parsed.
//! - Every fixture gets an isolated temp directory with the committed text assets under
//!   `tests/codegen/ffi_fixtures/` symlinked beside a `test.php` entry file, so `__DIR__`
//!   resolves as it did under the upstream `ext/ffi/tests` directory.
//! - stdout and stderr share one OS file so diagnostic order is preserved.

use crate::support::*;
use regex::RegexBuilder;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Root of the committed php-src fixture assets (`utils.inc`, preload headers, …).
const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/codegen/ffi_fixtures");

/// Disambiguates temporary directories across parallel tests.
static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

#[path = "ffi_php_src_cases.rs"]
mod cases;

/// Restores the compilation context after one fixture's `--INI--` overrides.
struct IniRestore;

impl Drop for IniRestore {
    /// Clears the thread-local overrides so the next fixture starts from defaults.
    fn drop(&mut self) {
        elephc::codegen::set_ini_overrides(Vec::new());
    }
}

/// Converts a php-src `EXPECTF` section into an anchored regular expression.
fn expectf_to_regex(wanted: &str) -> String {
    let wanted = wanted.replace("\r\n", "\n");
    let mut regex = String::new();
    let mut start_offset = 0;
    let bytes = wanted.as_bytes();
    while start_offset < bytes.len() {
        let start = wanted[start_offset..].find("%r").map(|index| start_offset + index);
        let (start, end) = match start {
            Some(start) => match wanted[start + 2..].find("%r").map(|index| start + 2 + index) {
                Some(end) => (start, end),
                None => (bytes.len(), bytes.len()),
            },
            None => (bytes.len(), bytes.len()),
        };
        regex.push_str(&regex::escape(&wanted[start_offset..start]));
        if end > start {
            regex.push('(');
            regex.push_str(&wanted[start + 2..end]);
            regex.push(')');
        }
        start_offset = end + 2;
    }
    for (token, replacement) in [
        ("%e", regex::escape(std::path::MAIN_SEPARATOR_STR)),
        ("%s", r"[^\r\n]+".to_string()),
        ("%S", r"[^\r\n]*".to_string()),
        ("%a", r".+?".to_string()),
        ("%A", r".*?".to_string()),
        ("%w", r"\s*".to_string()),
        ("%i", r"[+-]?\d+".to_string()),
        ("%d", r"\d+".to_string()),
        ("%x", r"[0-9a-fA-F]+".to_string()),
        ("%f", r"[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[Ee][+-]?\d+)?".to_string()),
        ("%c", ".".to_string()),
        ("%0", r"\x00".to_string()),
    ] {
        regex = regex.replace(&regex::escape(token), &replacement);
    }
    regex
}

/// Symlinks every committed fixture asset beside the generated `test.php` entry file.
fn link_assets(work: &Path) {
    for entry in fs::read_dir(ASSETS).expect("fixture assets") {
        let entry = entry.expect("fixture asset entry");
        link_asset(&entry.path(), &work.join(entry.file_name()));
    }
}

/// Links one asset, materializing directories so fixtures cannot write through a dir symlink.
fn link_asset(source: &Path, target: &Path) {
    if source.is_dir() {
        fs::create_dir(target).expect("fixture directory");
        for entry in fs::read_dir(source).expect("fixture directory") {
            let entry = entry.expect("fixture entry");
            link_asset(&entry.path(), &target.join(entry.file_name()));
        }
    } else {
        std::os::unix::fs::symlink(source, target).expect("asset symlink");
    }
}

/// Compiles one inline fixture in `work` and returns its merged stdout/stderr.
fn compile_and_capture(
    source: &str,
    work: &Path,
    env: &[(&str, &str)],
    php_version: elephc::php_version::PhpVersion,
) -> (bool, String) {
    // The committed corpus is the PHP 8.3-era `ext/ffi` suite. Compile it with the matching
    // profile so behavior added in later profiles (notably the PHP 8.5 static `FFI::new()`
    // deprecation) does not rewrite the corpus' expected output; fixtures that explicitly
    // exercise a newer profile pass their own version.
    let (user_asm, runtime_asm, requirements) =
        compile_source_to_asm_with_defines_repr_and_php_version(
            source,
            work,
            &std::collections::HashSet::new(),
            8_388_608,
            false,
            false,
            Default::default(),
            php_version,
        );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let object = work.join("fixture.o");
    assemble_from_stdin(&user_asm, &object);
    let binary = work.join("test");
    link_binary(
        &object,
        &runtime_obj,
        &binary,
        &requirements,
        &default_link_paths(),
        &[],
    );
    let log_path = work.join("output.log");
    let log = fs::File::create(&log_path).expect("output log");
    let mut command = Command::new(&binary);
    command.current_dir(work);
    for (key, value) in env {
        command.env(key, value);
    }
    let status = command
        .stdout(Stdio::from(log.try_clone().expect("log handle")))
        .stderr(Stdio::from(log))
        .status()
        .expect("run fixture");
    let output = fs::read_to_string(&log_path).unwrap_or_default();
    (status.success(), output.replace("\r\n", "\n").trim().to_string())
}

/// Emulates PHP's preload directives by loading the configured files before user code.
///
/// The PHPT corpus covers `ffi.preload` and `opcache.preload`; a compiled binary has no
/// opcache, so the harness performs the same registrations eagerly. The prefix shares the
/// opening `<?php` line so fixture line numbers stay stable.
fn apply_preload(source: &str, ini: &[(&str, &str)], work: &Path) -> String {
    let mut prefix = String::new();
    for (key, value) in ini {
        let path = value.replace("{PWD}", work.to_str().unwrap_or_default());
        if key.eq_ignore_ascii_case("ffi.preload") {
            let mut paths = Vec::new();
            if let Some(star) = path.find('*') {
                let prefix = &path[..star];
                let suffix = &path[star + 1..];
                if let Ok(entries) = fs::read_dir(work) {
                    for entry in entries.flatten() {
                        let candidate = entry.path();
                        let candidate_text = candidate.to_string_lossy();
                        if candidate_text.starts_with(prefix) && candidate_text.ends_with(suffix) {
                            paths.push(candidate);
                        }
                    }
                }
            } else {
                paths.push(std::path::PathBuf::from(&path));
            }
            paths.sort();
            for path in paths {
                prefix.push_str(&format!("FFI::load({:?});", path.to_string_lossy()));
            }
        } else if key.eq_ignore_ascii_case("opcache.preload") {
            prefix.push_str(&format!("require_once {:?};", path));
        }
    }
    if prefix.is_empty() {
        source.to_string()
    } else {
        source.replacen("<?php", &format!("<?php {prefix}"), 1)
    }
}

/// Runs one inline php-src FFI fixture and returns its merged output.
///
/// `ini` mirrors the fixture's compile-time INI overrides; `env` mirrors its start-up
/// environment. Assets under `tests/codegen/ffi_fixtures/` are available through `__DIR__`.
pub(super) fn run_case(source: &str, ini: &[(&str, &str)], env: &[(&str, &str)]) -> String {
    run_case_with_php_version(
        source,
        ini,
        env,
        elephc::php_version::PhpVersion::Php83,
    )
}

/// Runs one inline php-src FFI fixture under an explicit PHP language profile.
pub(super) fn run_case_with_php_version(
    source: &str,
    ini: &[(&str, &str)],
    env: &[(&str, &str)],
    php_version: elephc::php_version::PhpVersion,
) -> String {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    // O_EXCL + 0700 avoids the predictable-name symlink race on shared hosts.
    let work = loop {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)
            .map(|duration| duration.subsec_nanos())
            .unwrap_or(0);
        let candidate = std::env::temp_dir().join(format!(
            "elephc_phpt_ffi_{}_{:?}_{id}_{nanos}", std::process::id(), std::thread::current().id()
        ));
        match fs::DirBuilder::new().mode(0o700).create(&candidate) {
            Ok(()) => break candidate,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("temp fixture directory: {error}"),
        }
    };
    link_assets(&work);
    let source = apply_preload(source, ini, &work);
    fs::write(work.join("test.php"), &source).expect("fixture source");
    let overrides = ini.iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    elephc::codegen::set_ini_overrides(overrides);
    let _restore = IniRestore;

    let (_success, actual) = compile_and_capture(&source, &work, env, php_version);
    let _ = fs::remove_dir_all(&work);
    actual
}

/// Asserts one php-src `EXPECTF` pattern against a fixture's merged output.
pub(super) fn assert_format(actual: &str, expected: &str) {
    let pattern = format!("^{}$", expectf_to_regex(expected.trim()));
    let regex = RegexBuilder::new(&pattern).dot_matches_new_line(true)
        .build()
        .unwrap_or_else(|error| panic!("invalid EXPECTF regex {pattern}: {error}"));
    assert!(regex.is_match(actual), "--- pattern ---\n{pattern}\n--- expected ---\n{}\n--- actual ---\n{actual}",
        expected.trim());
}
