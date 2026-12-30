//! Purpose:
//! Guards the published crate's file set: every file the compiler's non-test code reads at
//! compile time (`include_str!`, `include_bytes!`, `include!`, `#[path]`) must be one the
//! package carries, as declared by `include` in the root Cargo.toml.
//!
//! Called from:
//! - `cargo test --test integration package_contents_tests::`.
//!
//! Key details:
//! - A file under another workspace crate can never be packaged with the compiler (Cargo
//!   skips nested packages), so embedding one breaks only the crates.io build, long after
//!   the change merged. Files both sides need live under `shared/`.
//! - Test code may read anything: files under a `tests` directory, `tests.rs` / `*_test.rs` /
//!   `*_tests.rs` files, and everything after a file's first `#[cfg(test)]` are skipped.

use std::path::{Component, Path, PathBuf};

/// The root package directory.
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The `include` patterns of the root package, without their leading `/`.
fn package_patterns() -> Vec<String> {
    let manifest: toml::Table = std::fs::read_to_string(root().join("Cargo.toml"))
        .expect("read Cargo.toml")
        .parse()
        .expect("parse Cargo.toml");
    manifest["package"]["include"]
        .as_array()
        .expect("the root package declares `include`")
        .iter()
        .map(|pattern| pattern.as_str().expect("string pattern").trim_start_matches('/').to_string())
        .collect()
}

/// Whether the package path `path` matches one of `patterns` (`dir/**` or an exact file).
fn packaged(path: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|pattern| match pattern.strip_suffix("/**") {
        Some(dir) => path.starts_with(&format!("{dir}/")),
        None => path == pattern,
    })
}

/// Lexically normalizes `path`, resolving `..` without touching the filesystem.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Whether `relative` (a path under `src/`) is a test-only file.
fn is_test_file(relative: &Path) -> bool {
    let name = relative.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    relative.components().any(|component| {
        let name = component.as_os_str().to_string_lossy();
        name == "tests" || name.ends_with("_oracle_tests")
    })
        || name == "tests.rs"
        || name.ends_with("_test.rs")
        || name.ends_with("_tests.rs")
}

/// The string literal arguments of every compile-time file read on `line`, with whether the
/// path is relative to the package root (`CARGO_MANIFEST_DIR`) instead of the file's directory.
fn file_reads(line: &str) -> Vec<(String, bool)> {
    let mut reads = Vec::new();
    for marker in ["include_str!(", "include_bytes!(", "include!("] {
        let mut rest = line;
        while let Some(at) = rest.find(marker) {
            let after = &rest[at + marker.len()..];
            rest = after;
            let argument = after.trim_start();
            let manifest_relative = argument.starts_with("concat!(env!(\"CARGO_MANIFEST_DIR\")");
            // Files generated into OUT_DIR (or under another variable) are built, not packaged.
            if argument.starts_with("concat!(") && !manifest_relative {
                continue;
            }
            if let Some(literal) = first_literal(after, manifest_relative) {
                reads.push((literal, manifest_relative));
            }
        }
    }
    if let Some(after) = line.trim_start().strip_prefix("#[path = ") {
        if let Some(literal) = first_literal(after, false) {
            reads.push((literal, false));
        }
    }
    reads
}

/// The first string literal in `text`, or the second when the first is `CARGO_MANIFEST_DIR`.
fn first_literal(text: &str, skip_env_name: bool) -> Option<String> {
    let mut literals = text.split('"').skip(1).step_by(2);
    if skip_env_name {
        literals.next();
    }
    let literal = literals.next()?;
    (!literal.is_empty() && !literal.contains('{')).then(|| literal.to_string())
}

/// Every non-test compile-time file read under `src/` resolves to a packaged file.
#[test]
fn compile_time_reads_stay_inside_the_published_crate() {
    let patterns = package_patterns();
    let mut stack = vec![root().join("src")];
    let mut outside = Vec::new();
    let mut checked = 0;
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read src directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let relative = path.strip_prefix(root()).expect("under the root").to_path_buf();
            if is_test_file(&relative) {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("read source");
            for (number, line) in source.lines().enumerate() {
                if line.trim_start().starts_with("#[cfg(test)]") {
                    break;
                }
                if line.trim_start().starts_with("//") {
                    continue;
                }
                for (literal, manifest_relative) in file_reads(line) {
                    let base = if manifest_relative { PathBuf::new() } else { relative.parent().expect("parent").to_path_buf() };
                    let target = normalize(&base.join(literal.trim_start_matches('/')));
                    let target = target.to_string_lossy().replace('\\', "/");
                    checked += 1;
                    if !packaged(&target, &patterns) {
                        outside.push(format!("{}:{}: {target}", relative.display(), number + 1));
                    }
                }
            }
        }
    }
    assert!(checked > 0, "no compile-time file read found: the scan is broken");
    assert!(
        outside.is_empty(),
        "these compile-time reads are not in the published crate (move the file under shared/ \
         and add it to `include` in Cargo.toml):\n{}",
        outside.join("\n")
    );
}

/// The scan recognizes each form of compile-time read and resolves it the way rustc does.
#[test]
fn compile_time_reads_are_recognized() {
    assert_eq!(file_reads(r#"const A: &str = include_str!("../shared/tz/version.data");"#), vec![("../shared/tz/version.data".to_string(), false)]);
    assert_eq!(file_reads(r#"#[path = "../../shared/zend/value_layout.rs"]"#), vec![("../../shared/zend/value_layout.rs".to_string(), false)]);
    assert_eq!(
        file_reads(r#"include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/logo.png"))"#),
        vec![("/assets/logo.png".to_string(), true)]
    );
    assert!(file_reads(r#"include!(concat!(env!("OUT_DIR"), "/generated.rs"))"#).is_empty());
    let patterns = vec!["src/**".to_string(), "shared/tz/version.data".to_string()];
    assert!(packaged("src/a/b.rs", &patterns));
    assert!(packaged("shared/tz/version.data", &patterns));
    assert!(!packaged("shared/tz/location.data", &patterns));
    assert!(!packaged("crates/elephc-tz/data/version.data", &patterns));
}
