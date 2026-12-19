//! Purpose:
//! Checks that installing the compiled `error_log` destination releases the runtime copy an
//! earlier `ini_set('error_log', ...)` made, so a `--web` request start does not leak it.
//!
//! Called from:
//! - `cargo test` through `crate::ir_lower::tests`.
//!
//! Key details:
//! - The program prologue and every `--web` request prologue share
//!   `emit_display_errors_configuration`, so the generated `main` exercises the same code.

/// Generates the user assembly for `source` on `target`.
fn asm_for(source: &str, target: &str) -> String {
    let module = super::lower_source_at_for_target(
        source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    crate::codegen::generate_user_asm_from_ir(&module, false, false)
        .unwrap_or_else(|error| panic!("{target}: {error:?}"))
}

/// The configuration calls `__rt_error_log_release` (which frees an owned copy) before it
/// installs the compiled `error_log` length, on every target.
#[test]
fn compiled_error_log_install_releases_the_runtime_copy_first() {
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let asm = asm_for("<?php\necho 1;\n", target);
        let release = asm.find("__rt_error_log_release").unwrap_or_else(|| panic!("{target}: no release call"));
        let install = asm.find("_rt_error_log_len").unwrap_or_else(|| panic!("{target}: no install"));
        assert!(release < install, "{target}: the copy is released before the compiled value is installed");
    }
}
