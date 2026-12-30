//! Purpose:
//! Injects PHP's `ext/sodium` surface as synthetic AST declarations over the
//! `elephc_sodium` bridge and the managed `libsodium` native package.
//!
//! Called from:
//! - `crate::pipeline::compile()` after include resolution and before name resolution.
//! - The codegen test harness through the same pipeline.
//!
//! Key details:
//! - Injection is pay-for-use: a program that never names a `sodium_*` function, a
//!   `SODIUM_*`/`PASSWORD_ARGON2*` constant or `SodiumException` declares nothing, links
//!   no bridge and requires no native package. `--with-sodium` forces the whole surface for
//!   opaque dynamic use. The core `password_*` bcrypt provider lives in `password_prelude`
//!   and never depends on this module.
//! - Everything here is built with `crate::synthetic_class` nodes and the parser AST;
//!   no PHP source text is parsed at compile time.
//! - The bridge crosses the C boundary as hexadecimal text because Elephc's `char*`
//!   extern ABI truncates embedded NUL bytes.

mod constants;
pub mod detect;
pub mod dsl;
mod mutators;
mod functions;
mod password;
mod spec;
mod validators;

use elephc_chopper::syntax::parser::ast::{CType, Program, Stmt};
use crate::synthetic_class::{class, extern_fn};

pub use detect::program_uses_sodium;

/// Injects the sodium surface when the program references it or `--with-sodium` forces it.
pub fn inject_if_used(
    mut program: Program,
    force: bool,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    if !force && !detect::program_uses_sodium(&program) {
        return program;
    }
    let mut declarations = declarations();
    inventory.record_program("sodium", &declarations);
    declarations.append(&mut program);
    declarations
}

/// Builds every declaration the injected sodium surface contributes.
pub fn declarations() -> Vec<Stmt> {
    let mut program = extern_declarations();
    program.extend(constants::declarations());
    program.push(class("SodiumException").extends("Exception").build());
    program.extend(validators::declarations());
    program.extend(functions::declarations());
    program.extend(functions::framing_helpers());
    program.extend(mutators::declarations());
    program.extend(password::helpers());
    program
}

/// The bridge symbols the prelude calls.
fn extern_declarations() -> Vec<Stmt> {
    vec![
        extern_fn("elephc_sodium_call", "elephc_sodium")
            .param("op", CType::Str)
            .param("a0", CType::Str)
            .param("a1", CType::Str)
            .param("a2", CType::Str)
            .param("a3", CType::Str)
            .param("i0", CType::Int)
            .param("i1", CType::Int)
            .param("i2", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_sodium_pwhash", "elephc_sodium")
            .param("password", CType::Str)
            .param("salt", CType::Str)
            .param("length", CType::Int)
            .param("opslimit", CType::Int)
            .param("memlimit", CType::Int)
            .param("algorithm", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_sodium_pwhash_str_alg", "elephc_sodium")
            .param("password", CType::Str)
            .param("opslimit", CType::Int)
            .param("memlimit", CType::Int)
            .param("algorithm", CType::Int)
            .returns(CType::Str)
            .build(),
    ]
}


