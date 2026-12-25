//! Purpose:
//! Pins `get_browser()` outside `--emit phpext`: a PHP extension export that reaches it is
//! rejected at compile time, even when the `browscap` directive is set.
//!
//! Called from:
//! - The `phpext_tests` integration test binary; no PHP development SDK is needed.
//!
//! Key details:
//! - A PHP extension never calls `elephc_init()`, and its request template drops zero-filled
//!   state, so it has no audited place to load the table: the export audit refuses the builtin
//!   before SDK discovery, in every terminal mode.

use super::*;

/// An export calling `get_browser()` fails with the audit diagnostic, not a missing SDK.
#[test]
fn phpext_validation_rejects_get_browser() {
    let project = Project::new();
    let source = project.0.join("browser.php");
    fs::write(&source, "<?php #[Export] function php_browser(string $agent): string { $found = get_browser($agent, true); return $found === false ? 'false' : $found['browser']; }").unwrap();
    for mode in [Some("--check"), Some("--emit-ir"), None] {
        let mut command = Command::new(compiler_binary());
        command.arg("build");
        command.args(["--emit", "phpext", "--ini", "browscap=browscap.ini"]);
        if let Some(mode) = mode { command.arg(mode); }
        let output = command.arg(&source)
            .env("ELEPHC_PHPEXT_PHP_CONFIG", project.0.join("missing-sdk")).output().unwrap();
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{mode:?} accepted get_browser in a PHP extension");
        assert!(diagnostic.contains("reaches builtin 'get_browser'"), "{mode:?}: {diagnostic}");
        assert!(diagnostic.contains("no audited request-local PHP extension lifecycle"), "{mode:?}: {diagnostic}");
        assert!(!diagnostic.contains("query php-config"), "{mode:?}: {diagnostic}");
    }
}
