//! Purpose:
//! Injects PHP's `ext/gmp` surface — the final `GMP` class, its PHP 8.5 coercion and
//! operator rules, and the 51 procedural wrappers — as synthetic AST declarations over
//! the `elephc_gmp` bridge externs.
//!
//! Called from:
//! - `crate::pipeline::compile()` after the core/core-class preludes and before name
//!   resolution.
//! - Codegen fixtures and the PHPT corpus through the same pipeline.
//!
//! Key details:
//! - Injection is pay-for-use: a program that never names a GMP function or class does
//!   not declare `GMP`, does not link `elephc_gmp`, and does not require the managed
//!   `gmp` package. `--with-gmp` forces the whole surface for opaque dynamic use.
//! - Everything here is built with `crate::synthetic_class` nodes and the parser AST;
//!   no PHP source text is parsed at compile time.

pub mod class;
pub mod detect;
pub mod dsl;
pub mod functions;
pub mod validators;

pub use detect::program_uses_gmp;

use elephc_chopper::syntax::parser::ast::{CType, Program, Stmt};
use crate::synthetic_class::{e_int, e_str, extern_fn, s_const};

/// Injects the GMP surface when the program references it or `force` is set.
///
/// Callers set `force` for `--with-gmp` and for an autoload-probe hit. A program
/// that never names the surface does not declare `GMP` and does not link the bridge.
pub fn inject_if_used(
    mut program: Program,
    force: bool,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    if !force && !detect::program_uses_gmp(&program) {
        return program;
    }
    let mut declarations = declarations();
    inventory.record_program("gmp", &declarations);
    declarations.append(&mut program);
    declarations
}

/// Builds every declaration the injected GMP surface contributes.
pub fn declarations() -> Vec<Stmt> {
    let mut program = extern_declarations();
    program.extend(constant_declarations());
    program.push(class::gmp_class());
    program.extend(validators::declarations());
    program.extend(functions::declarations());
    program
}

/// The fifteen raw bridge entry points.
pub fn extern_declarations() -> Vec<Stmt> {
    vec![
        extern_fn("elephc_gmp_binary", "elephc_gmp")
            .param("op", CType::Int)
            .param("left", CType::Str)
            .param("right", CType::Str)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_unary", "elephc_gmp")
            .param("op", CType::Int)
            .param("value", CType::Str)
            .param("argument", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_ternary", "elephc_gmp")
            .param("op", CType::Int)
            .param("first", CType::Str)
            .param("second", CType::Str)
            .param("third", CType::Str)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_bit", "elephc_gmp")
            .param("value", CType::Str)
            .param("index", CType::Int)
            // C `bool` is ABI-UB for values other than 0/1; the bridge takes a C int.
            .param("set", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_parse", "elephc_gmp")
            .param("value", CType::Str)
            .param("base", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_strval", "elephc_gmp")
            .param("value", CType::Str)
            .param("base", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_intval", "elephc_gmp")
            .param("value", CType::Str)
            .returns(CType::Int)
            .build(),
        extern_fn("elephc_gmp_double", "elephc_gmp")
            .param("value", CType::Str)
            .returns(CType::Float)
            .build(),
        extern_fn("elephc_gmp_fits_slong", "elephc_gmp")
            .param("value", CType::Str)
            .returns(CType::Int)
            .build(),
        extern_fn("elephc_gmp_import", "elephc_gmp")
            .param("hex", CType::Str)
            .param("word_size", CType::Int)
            .param("order", CType::Int)
            .param("endian", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_export", "elephc_gmp")
            .param("value", CType::Str)
            .param("word_size", CType::Int)
            .param("order", CType::Int)
            .param("endian", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_random_seed", "elephc_gmp")
            .param("seed", CType::Str)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_random_bits", "elephc_gmp")
            .param("bits", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_random_range", "elephc_gmp")
            .param("minimum", CType::Str)
            .param("maximum", CType::Str)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_gmp_version", "elephc_gmp")
            .returns(CType::Str)
            .build(),
    ]
}

/// PHP-visible GMP constants, including the pinned library version.
fn constant_declarations() -> Vec<Stmt> {
    vec![
        s_const("GMP_ROUND_ZERO", e_int(0)),
        s_const("GMP_ROUND_PLUSINF", e_int(1)),
        s_const("GMP_ROUND_MINUSINF", e_int(2)),
        s_const("GMP_MSW_FIRST", e_int(1)),
        s_const("GMP_LSW_FIRST", e_int(2)),
        s_const("GMP_LITTLE_ENDIAN", e_int(4)),
        s_const("GMP_BIG_ENDIAN", e_int(8)),
        s_const("GMP_NATIVE_ENDIAN", e_int(16)),
        s_const("GMP_VERSION", e_str(elephc_builtin_contract::GMP_VERSION)),
    ]
}


