//! Purpose:
//! End-to-end tests for what the CLI does with the Composer AUTOLOAD CLOSURE of a program: the
//! file each diagnostic names, and the standard-library preludes a class file reached only
//! through autoload needs.
//!
//! Called from:
//! - `cargo test --test integration autoload_diagnostics_tests::` through Rust's test harness.
//!
//! Key details:
//! - Autoloaded class files are loaded after name resolution, long after the entry file was
//!   lexed and scanned. Two things used to miss them:
//!   - every checker diagnostic in such a file printed `error[line:col]`, naming no file, so on a
//!     large vendor tree the error could not be located;
//!   - the PDO/curl/... preludes were decided on the entry file alone, so a class file typed
//!     against `PDO` failed with `Unknown type: PDO` unless `--with-pdo` forced it.
//! - Tests invoke the elephc CLI (CARGO_BIN_EXE_elephc) with `--check` as a subprocess in an
//!   isolated temp dir, so nothing is assembled or linked.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

/// Writes `files` into a fresh canonicalized temp dir and returns it.
fn project(prefix: &str, files: &[(&str, &str)]) -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "{}_{}_{:?}_{}",
        prefix,
        std::process::id(),
        std::thread::current().id(),
        id
    ));
    fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    for (path, content) in files {
        let full = dir.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
    }
    dir
}

/// Resolves the elephc CLI binary path (cargo env var, fallback next to the test binary).
fn elephc_bin() -> String {
    std::env::var("CARGO_BIN_EXE_elephc").unwrap_or_else(|_| {
        let mut path = std::env::current_exe().expect("failed to resolve current test binary");
        path.pop();
        if path.ends_with("deps") {
            path.pop();
        }
        path.join("elephc").to_string_lossy().into_owned()
    })
}

/// Runs `elephc build --check` on `<dir>/main.php`.
fn check(dir: &Path) -> Output {
    Command::new(elephc_bin()).arg("build")
        .env("XDG_CACHE_HOME", dir.join("cache-root"))
        .env("ELEPHC_RUNTIME_CACHE_DIR", crate::shared_runtime_cache_dir())
        .current_dir(dir)
        .arg("--check")
        .arg(dir.join("main.php"))
        .output()
        .expect("failed to spawn elephc")
}

const COMPOSER: &str = r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#;

/// Autoload registration warnings are emitted before include resolution and still name the entry.
#[test]
fn early_autoload_warning_names_the_entry_file() {
    let dir = project(
        "elephc_early_autoload_warning",
        &[("main.php", "<?php\n$base = __DIR__;\nspl_autoload_register(function ($name) use ($base) {});\necho 'ok';\n")],
    );
    let output = check(&dir);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let expected = format!(
        "warning[{}:3:1]: spl_autoload_register: closure rejected", dir.join("main.php").display(),
    );
    fs::remove_dir_all(&dir).unwrap();
    assert!(output.status.success(), "autoload warning must remain non-fatal:\n{stderr}");
    assert!(stderr.contains(&expected),
        "early warning should name the entry file ({expected}), got:\n{stderr}");
}

/// A checker error inside an autoloaded class file names that file, not just a line.
#[test]
fn checker_error_in_an_autoloaded_file_names_the_file() {
    let dir = project(
        "elephc_autoload_diag_path",
        &[
            ("composer.json", COMPOSER),
            (
                "src/Broken.php",
                "<?php\nnamespace App;\nclass Broken {\n    public function run(): int { return new Missing(); }\n}\n",
            ),
            ("main.php", "<?php\n$b = new App\\Broken();\necho $b->run();\n"),
        ],
    );
    let output = check(&dir);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "expected a checker error, got success");
    let expected = format!("error[{}:4:", dir.join("src/Broken.php").display());
    assert!(
        stderr.contains(&expected),
        "diagnostic should name the autoloaded file ({expected}), got:\n{stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A checker error in the entry file names the entry file too.
#[test]
fn checker_error_in_the_entry_file_names_the_file() {
    let dir = project(
        "elephc_entry_diag_path",
        &[("main.php", "<?php\n$x = 1;\necho new Missing();\n")],
    );
    let output = check(&dir);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "expected a checker error, got success");
    let expected = format!("{}:3:", dir.join("main.php").display());
    assert!(
        stderr.contains(&expected),
        "diagnostic should name the entry file ({expected}), got:\n{stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// An include-resolution error in the entry file names the entry file as well: the path is
/// registered before the resolver runs, so `require 'missing.php'` reports
/// `error[<dir>/main.php:2:1]` instead of the file-less `error[2:1]`.
#[test]
fn missing_require_in_the_entry_file_names_the_file() {
    let dir = project(
        "elephc_entry_missing_require",
        &[("main.php", "<?php\nrequire 'missing.php';\necho 'x';\n")],
    );
    let output = check(&dir);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "expected an include error, got success");
    let expected = format!("error[{}:2:1]", dir.join("main.php").display());
    assert!(
        stderr.contains(&expected),
        "include error should name the entry file ({expected}), got:\n{stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A class file reached only through autoload that types against `PDO` and `CurlHandle` gets
/// the PDO and curl preludes, without `--with-pdo` / `--with-curl`.
#[test]
fn autoloaded_class_typed_against_pdo_and_curl_gets_their_preludes() {
    let dir = project(
        "elephc_autoload_prelude",
        &[
            ("composer.json", COMPOSER),
            (
                "src/Store.php",
                "<?php\nnamespace App;\nuse PDO;\nclass Store {\n    public ?PDO $pdo = null;\n    public ?\\CurlHandle $curl = null;\n    public function connected(): bool { return $this->pdo !== null || $this->curl !== null; }\n}\n",
            ),
            (
                "main.php",
                "<?php\n$s = new App\\Store();\necho $s->connected() ? \"yes\" : \"no\";\n",
            ),
        ],
    );
    let output = check(&dir);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "an autoloaded PDO/curl user should check without --with-*, got:\n{stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Two autoloaded class files whose retyping assignments sit at the same line and column are
/// told apart: each file has its own source identity, so the per-position binding decisions no
/// longer collide ("Cannot re-bind $x here", issue #778) and both methods run.
#[test]
fn autoloaded_files_with_retypes_at_the_same_position_compile() {
    let class = |name: &str, first: &str, second: &str| {
        format!(
            "<?php\nnamespace App;\nclass {name} {{\n    public function f() {{ $x = {first}; echo $x; $x = \"{second}\"; echo $x, \"\\n\"; }}\n}}\n"
        )
    };
    let a = class("A", "0", "s");
    let b = class("B", "1", "t");
    let dir = project(
        "elephc_autoload_same_position",
        &[
            ("composer.json", COMPOSER),
            ("src/A.php", &a),
            ("src/B.php", &b),
            ("main.php", "<?php\n(new App\\A())->f();\n(new App\\B())->f();\n"),
        ],
    );
    let output = check(&dir);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "same-position retypes in two autoloaded files should check, got:\n{stderr}"
    );
    assert!(!stderr.contains("Cannot re-bind"), "unexpected re-bind error:\n{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

/// Builds `<dir>/main.php` to a native binary and runs it, returning the process output.
fn build_and_run(dir: &Path) -> Output {
    let build = Command::new(elephc_bin()).arg("build")
        .env("XDG_CACHE_HOME", dir.join("cache-root"))
        .env("ELEPHC_RUNTIME_CACHE_DIR", crate::shared_runtime_cache_dir())
        .current_dir(dir)
        .arg(dir.join("main.php"))
        .arg("--output")
        .arg(dir.join("main.bin"))
        .output()
        .expect("failed to spawn elephc");
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    Command::new(dir.join("main.bin"))
        .output()
        .expect("failed to run compiled binary")
}

/// Composer autoload for a vendor package providing classes in the `Dom\` namespace — the
/// namespace where elephc ships the builtin `Dom\XMLDocument`.
const DOM_STUB_COMPOSER: &str = r#"{"name":"acme/dom-stubs","autoload":{"psr-4":{"Dom\\\\":"src/"}}}"#;

/// A user PSR-4 package providing `Dom\HTMLElement` — a class in a namespace where elephc has
/// the builtin `Dom\XMLDocument` — compiles and runs. The builtin-namespace gate must not
/// shadow unknown siblings: only names that ARE builtin resolve to the builtin.
#[test]
fn psr4_fallthrough_provides_class_in_partially_builtin_namespace() {
    let dir = project(
        "elephc_psr4_dom_fallthrough",
        &[
            ("composer.json", r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#),
            ("vendor/acme/dom-stubs/composer.json", DOM_STUB_COMPOSER),
            (
                "vendor/acme/dom-stubs/src/HTMLElement.php",
                "<?php\nnamespace Dom;\nclass HTMLElement {\n    public function tagName(): string { return 'div'; }\n}\n",
            ),
            (
                "main.php",
                "<?php\nfunction describe(\\Dom\\HTMLElement $el): string {\n    return $el->tagName();\n}\necho describe(new \\Dom\\HTMLElement()), \"\\n\";\n",
            ),
        ],
    );
    let output = build_and_run(&dir);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "run failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(stdout, "div\n", "unexpected stdout");
    let _ = fs::remove_dir_all(&dir);
}

/// PHP class names are case-insensitive: a reference spelled `Dom\HTMlElement` (the typo
/// spelling flow-php/flow uses in DOMElementAttributesCount.php) must resolve to the user
/// PSR-4 class declared as `Dom\HTMLElement`. Before the fallthrough fix this failed with
/// `Unknown type: Dom\HTMlElement` because the PSR-4 index lookup was case-sensitive.
#[test]
fn psr4_fallthrough_resolves_case_variant_class_reference() {
    let dir = project(
        "elephc_psr4_dom_case_variant",
        &[
            ("composer.json", r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#),
            ("vendor/acme/dom-stubs/composer.json", DOM_STUB_COMPOSER),
            (
                "vendor/acme/dom-stubs/src/HTMLElement.php",
                "<?php\nnamespace Dom;\nclass HTMLElement {\n    public function tagName(): string { return 'div'; }\n}\n",
            ),
            (
                "main.php",
                "<?php\nfunction describe(\\Dom\\HTMlElement $el): string {\n    return $el->tagName();\n}\necho describe(new \\Dom\\HTMlElement()), \"\\n\";\n",
            ),
        ],
    );
    let output = build_and_run(&dir);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "run failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(stdout, "div\n", "unexpected stdout");
    let _ = fs::remove_dir_all(&dir);
}

/// The fallthrough is purely additive: a name that IS builtin must keep resolving to the
/// builtin, never to a user PSR-4 package that tries to provide the same name.
#[test]
fn builtin_class_not_shadowed_by_user_psr4_package() {
    let dir = project(
        "elephc_psr4_builtin_not_shadowed",
        &[
            ("composer.json", r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#),
            (
                "vendor/acme/dom-stubs/composer.json",
                r#"{"name":"acme/dom-stubs","autoload":{"psr-4":{"":"src/"}}}"#,
            ),
            (
                "vendor/acme/dom-stubs/src/Exception.php",
                "<?php\nclass Exception {\n    public function marker(): string { return 'user-stub'; }\n}\n",
            ),
            (
                "main.php",
                "<?php\n$e = new \\Exception('test');\necho get_class($e), \"\\n\";\necho $e->getMessage(), \"\\n\";\n",
            ),
        ],
    );
    let output = build_and_run(&dir);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "run failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        stdout, "Exception\ntest\n",
        "the builtin Exception must win over a user PSR-4 stub; got: {stdout}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Case-insensitive class resolution is not Dom-specific: a case-variant reference to a
/// user PSR-4 class in an ordinary (non-builtin) namespace must also resolve.
#[test]
fn psr4_case_variant_works_for_non_builtin_namespace() {
    let dir = project(
        "elephc_psr4_case_variant_general",
        &[
            ("composer.json", COMPOSER),
            (
                "src/Greeter.php",
                "<?php\nnamespace App;\nclass Greeter {\n    public function greet(): string { return 'hello'; }\n}\n",
            ),
            (
                "main.php",
                "<?php\n$g = new \\app\\greeter();\necho $g->greet(), \"\\n\";\n",
            ),
        ],
    );
    let output = build_and_run(&dir);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "run failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(stdout, "hello\n", "unexpected stdout");
    let _ = fs::remove_dir_all(&dir);
}
