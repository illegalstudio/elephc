//! Purpose:
//! Injects PHP's `ext/ffi` surface (`FFI`, `FFI\CData`, `FFI\CType`, and the two exception
//! classes) as AST declarations over the `elephc_ffi` bridge.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness before name resolution.
//!
//! Key details:
//! - The surface is built as AST, never parsed from PHP text in production. The PHP form in
//!   `fragments` exists only under `cfg(test)` as the transcription source and parse oracle.
//! - The bridge is linked by declaring `extern "elephc_ffi"` functions, so FFI-free programs
//!   never carry the parser, libffi, or the runtime.
//! - The generated classes route all C parsing, layout, allocation, field access, and dynamic
//!   calls through the bridge; only PHP-visible object behavior lives in the prelude.

use elephc_chopper::syntax::parser::ast::Program;

pub mod build;
pub mod detect;
pub mod fragments;

/// Injects the FFI prelude when referenced or explicitly forced (`--with-ffi`).
pub fn inject_if_used(
    program: Program,
    force: bool,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        if !force && !detect::program_uses_ffi(&program) {
            return program;
        }
        let mut declarations = build::ffi_declarations();
        promote_cdata_debug_span(&mut declarations);
        bake_api_enabled(&mut declarations, api_enabled());
        inventory.record_program("ffi", &declarations);
        declarations.extend(program);
        declarations
    })
}

/// Decides whether the generated `FFI` surface may run, mirroring php-src's `ffi.enable`.
///
/// php-src defaults the directive to `preload`: CLI code is always allowed, while a
/// non-CLI SAPI only allows preloaded scripts (which a compiled binary never is). An
/// explicit `--ini ffi.enable=...` override wins, as `-d` does for the extension.
pub fn api_enabled() -> bool {
    let web = elephc_core::compile_context::compile_is_web_sapi();
    match elephc_core::ini_overrides::ini_overrides()
        .into_iter()
        .rev()
        .find(|(key, _)| key.eq_ignore_ascii_case("ffi.enable"))
    {
        Some((_, value)) => parse_ffi_enable(&value, web),
        None => !web,
    }
}

/// Parses one `ffi.enable` value with php-src's tri-state semantics.
///
/// `preload` follows the SAPI rule, `true`/`yes`/`on` and any nonzero `atoi` result enable
/// the API, and everything else disables it. The comparison is ASCII-case-insensitive,
/// matching `zend_ini_parse_bool`.
pub fn parse_ffi_enable(value: &str, web: bool) -> bool {
    let value = value.trim();
    if value.eq_ignore_ascii_case("preload") {
        return !web;
    }
    if value.eq_ignore_ascii_case("true")
        || value.eq_ignore_ascii_case("yes")
        || value.eq_ignore_ascii_case("on")
    {
        return true;
    }
    // `zend_ini_parse_bool` falls back to C `atoi`: optional sign, then the leading
    // decimal digits, and zero when no digit is present.
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        index += 1;
    }
    let start = index;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if start == index {
        return false;
    }
    let magnitude = value[start..index].parse::<u128>().unwrap_or(u128::MAX);
    magnitude != 0
}

/// Bakes the compile-time `ffi.enable` verdict into the generated `FFI::$__elephc_enabled`
/// property so every guarded API entry point throws php-src's exact exception.
pub fn bake_api_enabled(program: &mut [elephc_chopper::syntax::parser::ast::Stmt], enabled: bool) {
    use elephc_chopper::syntax::parser::ast::{ClassProperty, Stmt, StmtKind};

    /// Replaces the generated default on the restriction latch when this is the FFI class.
    fn patch(declaration: &mut Stmt, enabled: bool) -> bool {
        let StmtKind::ClassDecl { name, properties, .. } = &mut declaration.kind else {
            return false;
        };
        if !name.eq_ignore_ascii_case("FFI") {
            return false;
        }
        patch_property(properties, enabled);
        true
    }

    /// Rewrites `FFI::$__elephc_enabled` to the compile-time verdict.
    fn patch_property(properties: &mut [ClassProperty], enabled: bool) {
        for property in properties {
            if property.name == "__elephc_enabled" {
                property.default = Some(crate::synthetic_class::e_bool(enabled));
            }
        }
    }

    for statement in program.iter_mut() {
        if patch(statement, enabled) {
            continue;
        }
        let StmtKind::NamespaceBlock { name: Some(name), body } = &mut statement.kind else {
            continue;
        };
        if !name.as_canonical().eq_ignore_ascii_case("FFI") {
            continue;
        }
        for declaration in body.iter_mut() {
            patch(declaration, enabled);
        }
    }
}

/// Marks the generated `FFI\CData` class as PHP-source-shaped so the runtime `var_dump`
/// walker installs its dynamic `__debugInfo()` entry. Compiler-internal classes deliberately
/// use only the foldable projection path; FFI's fields and union members are computed at
/// runtime, so this one class must use the dynamic path.
fn promote_cdata_debug_span(program: &mut [elephc_chopper::syntax::parser::ast::Stmt]) {
    use elephc_chopper::syntax::parser::ast::StmtKind;
    for stmt in program.iter_mut() {
        let StmtKind::NamespaceBlock { name: Some(name), body } = &mut stmt.kind else { continue };
        if !name.as_canonical().eq_ignore_ascii_case("FFI") {
            continue;
        }
        for declaration in body.iter_mut() {
            if matches!(&declaration.kind, StmtKind::ClassDecl { name, .. } if name.eq_ignore_ascii_case("CData")) {
                declaration.span = elephc_chopper::syntax::span::Span::new(1, 1);
            }
        }
    }
}

/// Parses the PHP form of the prelude exactly as the compiler would at injection time;
/// the oracle's reference side.
pub fn parsed_prelude() -> Program {
    let tokens = elephc_chopper::syntax::lexer::tokenize(fragments::SRC).expect("FFI prelude PHP must tokenize");
    elephc_chopper::syntax::parser::parse_internal(&tokens).expect("FFI prelude PHP must parse")
}


