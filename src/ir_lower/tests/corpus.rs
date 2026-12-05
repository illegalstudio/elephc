//! Purpose:
//! Corpus validation tests for AST-to-EIR lowering over real example programs.
//!
//! Called from:
//! - `crate::ir_lower::tests`.
//!
//! Key details:
//! - Exercises the full frontend ordering, including resolver and autoload, on
//!   each `examples/*/main.php` or `main.lfc` fixture before EIR validation.

use std::path::{Path, PathBuf};

/// Uses nextest's remapped checkout when archived tests move between runner layouts.
fn fixture_root() -> PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

/// Lowers the tokenizer example through the shared prelude pipeline for all supported targets.
#[test]
fn lowers_tokenizer_example_on_every_target() {
    let path = fixture_root().join("examples/tokenizer/main.php");
    let source = std::fs::read_to_string(&path).expect("tokenizer example");
    let parent = path.parent().expect("example directory");
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = crate::codegen::platform::Target::parse(target).expect("target");
        let module = super::lower_source_at_for_target(&source, &path, parent, target);
        assert!(module.functions.iter().any(|function| function.name == "token_get_all"),
            "tokenizer prelude on {}", target.as_str());
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .expect("tokenizer target assembly");
        assert!(asm.contains("__rt_tokenizer_error_location"),
            "tokenizer ParseError location on {}", target.as_str());
    }
}

/// Lowers the PCNTL example for each desktop target without requiring cross-target linking.
#[test]
fn lowers_pcntl_example_on_every_desktop_target() {
    let path = fixture_root().join("examples/pcntl/main.php");
    let source = std::fs::read_to_string(&path).expect("PCNTL example");
    let parent = path.parent().expect("example directory");
    for target in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
        let target = crate::codegen::platform::Target::parse(target).expect("target");
        let module = super::lower_source_at_for_target(&source, &path, parent, target);
        assert!(!module.functions.is_empty(), "expected lowered main for {}", target.as_str());
    }
}

/// Checks nonliteral polyfill guards through the corpus pipeline on every supported target.
#[test]
fn lowers_target_guarded_polyfill_on_every_target() {
    let source = r#"<?php
$name = 'pcntl_getcpu';
if (!function_exists($name)) {
    function pcntl_getcpu(): int { return -1; }
}
echo pcntl_getcpu();
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let target = crate::codegen::platform::Target::parse(target).expect("target");
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            target,
        );
        let has_polyfill = module.functions.iter().any(|function| function.name == "pcntl_getcpu");
        assert_eq!(
            has_polyfill,
            target.platform != crate::codegen::platform::Platform::Linux,
            "polyfill availability on {}",
            target.as_str(),
        );
    }
}

/// Checks the first deterministic quarter of the complete example corpus.
#[test]
fn lowers_examples_corpus_part_0() { verify_examples_corpus(0); }

/// Checks the second deterministic quarter of the complete example corpus.
#[test]
fn lowers_examples_corpus_part_1() { verify_examples_corpus(1); }

/// Checks the third deterministic quarter of the complete example corpus.
#[test]
fn lowers_examples_corpus_part_2() { verify_examples_corpus(2); }

/// Checks the fourth deterministic quarter of the complete example corpus.
#[test]
fn lowers_examples_corpus_part_3() { verify_examples_corpus(3); }

/// Verifies one disjoint part of the example corpus without changing its fixture coverage.
///
/// The `strict-php` example is lowered with strict-PHP mode enabled, matching
/// its documented `elephc build --strict-php` invocation: it deliberately declares a
/// user function named after an extension builtin, which only PHP-compatible
/// (strict) resolution accepts.
fn verify_examples_corpus(part: usize) {
    let root = fixture_root();
    let mut fixtures = example_main_files(&root);
    fixtures.sort();
    assert!(!fixtures.is_empty(), "expected example PHP fixtures");

    for (index, fixture) in fixtures.into_iter().enumerate() {
        if index % 4 != part { continue; }
        eprintln!("lowering example {}", fixture.display());
        let strict = fixture
            .parent()
            .and_then(|dir| dir.file_name())
            .is_some_and(|name| name == "strict-php");
        // RAII guard: if lowering a strict fixture panics, the guard still
        // restores the state during unwinding, so no later fixture can
        // accidentally run with strict mode inherited.
        let _guard = strict.then(crate::strict_php::scoped_enable);
        let module = super::lower_file(&fixture);
        assert!(
            !module.functions.is_empty(),
            "expected at least main function for {}",
            fixture.display()
        );
    }
}

/// Returns all example `main.php` and `main.lfc` fixtures in deterministic order, excluding
/// examples that require a feature prelude or optional-driver build profile.
///
/// The corpus lowers each fixture in plain (CLI) mode, which does not inject the
/// feature preludes and optional PDO driver surfaces that the pipeline adds during a
/// real compile. Those profiles have dedicated tests, so their examples are skipped
/// rather than treated as failures in default-profile lowering.
fn example_main_files(root: &Path) -> Vec<PathBuf> {
    let examples = root.join("examples");
    std::fs::read_dir(&examples)
        .expect("examples directory should exist")
        .filter_map(|entry| {
            let directory = entry.expect("example entry").path();
            ["main.php", "main.lfc"]
                .into_iter()
                .map(|name| directory.join(name))
                .find(|path| path.exists())
        })
        .filter(|path| !example_requires_non_default_profile(path))
        .collect()
}

/// Returns true when an example needs a feature prelude or optional PDO driver profile.
fn example_requires_non_default_profile(main_php: &Path) -> bool {
    const NON_DEFAULT_PROFILE_EXAMPLES: &[&str] = &[
        "pdo-cubrid",
        "pdo-dblib",
        "pdo-firebird",
        "pdo-ibm",
        "pdo-informix",
        "pdo-oci",
        "pdo-odbc",
        "pdo-sqlsrv",
        "web-session",
        "web-session-trans-sid",
        // Partial function application and Io\Poll are PHP 8.6 syntax; the dedicated
        // codegen fixtures compile these examples with --php-version=8.6.
        "partial-application",
        "io-poll",
        "pack-unpack",
        "uri-builder",
        "stream-errors",
        "web-session-upload",
        // The edge example uses the --web server builtins; tests/web cover its
        // real compilation profile.
        "web-edge",
        // The application contract is injected only by --web-lifecycle=application;
        // web_application_example_reuses_its_counter covers its real compilation profile.
        "web-application",
        // OPcache introspection functions are provided by the pay-for-use OPcache
        // prelude, which the plain CLI-mode corpus lowering does not inject. The
        // opcache_* integration suites compile both examples' surfaces for real.
        "opcache_get_configuration",
        "opcache-runtime-cache",
        // FFI needs the auto-detected FFI prelude and its bridge, which the plain
        // corpus lowering does not inject; the FFI codegen suites cover it.
        "ffi-callbacks",
        // Hosted PHP extension functions are declared by the extension prelude
        // from the project's built extensions, which corpus lowering does not
        // resolve.
        "extension",
        // ext/filter is a synthetic prelude the CLI injects on use; the filter
        // codegen and PHPT suites compile it directly.
        "filter",
        // ZipArchive and the OpenSSL TLS session example are injected preludes that
        // also need the PHP 8.6 profile; tests/codegen/zip.rs and openssl_php86.rs
        // compile their real profiles.
        "zip-archive",
        "tls-session-resume",
        "tls-psk",
        // The 8.6 tour uses Time\Duration and RetryPolicy declarations supplied by
        // the 8.6 profile/preludes; its dedicated codegen fixtures cover it.
        "php-8.6",
    ];
    main_php
        .parent()
        .and_then(|dir| dir.file_name())
        .and_then(|name| name.to_str())
        .is_some_and(|name| NON_DEFAULT_PROFILE_EXAMPLES.contains(&name))
}
