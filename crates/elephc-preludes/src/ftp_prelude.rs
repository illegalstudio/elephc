//! Purpose:
//! PHP's `ext/ftp` surface in elephc-PHP: the `FTP\Connection` class and the 36 `ftp_*`
//! functions, built on the `elephc_ftp` bridge extern block.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness via `inject_if_used`,
//!   before name resolution.
//! - `crate::autoload::prelude_probe`, through `program_uses_surface`.
//!
//! Key details:
//! - WHY A PRELUDE AND NOT A NATIVE CLASS. Declaring the `extern "elephc_ftp"` block is
//!   what links `libelephc_ftp.a`, so the surface is bridge-gated: a program that never
//!   touches ftp declares no class and links no network client.
//! - BUILT, NOT PARSED. The declarations are `synthetic_class` builders transcribed from
//!   the PHP form in `fragments`. That text stays under `cfg(test)` as the node-by-node
//!   parse-parity oracle; the compiler never tokenizes it.
//! - The protocol engine is the bridge, a port of php-src's `ftp.c`. The prelude is the
//!   port of `php_ftp.c`: argument checks, warnings, and every read or write of a PHP
//!   stream, which the bridge never touches.
//! - `FTP\Connection` carries a class contract in the shared catalog so `instanceof`,
//!   reflection, casts and `var_dump` agree with PHP. It is an object on every PHP
//!   profile; the resource PHP 8.0 returned is not modelled.
//! - The `FTP_*` constants are predefined in the shared catalog and need no prelude.

pub mod build;
pub mod detect;
pub mod fragments;

use elephc_chopper::syntax::parser::ast::{Program, Stmt};

/// Builds the ftp surface declarations.
pub fn ftp_declarations() -> Program {
    build::ftp_declarations()
}




/// Hides implementation names whenever the compiler injected the FTP prelude.
pub fn hides_function(
    classes: &std::collections::HashMap<String, elephc_core::class_schema::ClassInfo>,
    name: &str,
) -> bool {
    classes.get("FTP\\Connection").is_some_and(|class| class.is_internal)
        && is_private_function(name)
}

/// Identifies the internal PHP helpers and C ABI names reserved by the FTP prelude.
pub use elephc_core::class_schema::{ftp_is_connection_factory as is_connection_factory, ftp_is_session_class as is_session_class, ftp_owns_private_members as owns_private_members};

pub fn is_private_function(name: &str) -> bool {
    use std::{collections::HashSet, sync::OnceLock};
    use elephc_chopper::syntax::parser::ast::StmtKind;

    static PRIVATE_NAMES: OnceLock<HashSet<String>> = OnceLock::new();
    let name = elephc_chopper::syntax::names::php_symbol_key(name.trim_start_matches('\\'));
    if !name.starts_with("__elephc_ftp_") && !name.starts_with("elephc_ftp_") {
        return false;
    }
    PRIVATE_NAMES
        .get_or_init(|| {
            ftp_declarations()
                .into_iter()
                .filter_map(|stmt| match stmt.kind {
                    StmtKind::FunctionDecl { name, .. } if name.starts_with("__elephc_ftp_") => {
                        Some(name)
                    }
                    StmtKind::ExternFunctionDecl { name, .. } if name.starts_with("elephc_ftp_") => {
                        Some(name)
                    }
                    _ => None,
                })
                .collect()
        })
        .contains(&name)
}

/// Identifies the free functions of the compiler-injected FTP prelude.
///
/// The caller must also establish that the declaration came from internal source.
pub fn is_prelude_function(name: &str) -> bool {
    name.starts_with("ftp_") || name.starts_with("__elephc_ftp_")
}

/// Parses the PHP form of the prelude; the oracle's reference side.
pub fn parsed_prelude() -> Program {
    let tokens = elephc_chopper::syntax::lexer::tokenize(fragments::SRC).expect("ftp prelude PHP must tokenize");
    elephc_chopper::syntax::parser::parse_internal(&tokens).expect("ftp prelude PHP must parse")
}

/// Whether `program` uses this prelude's surface; the same test `inject_if_used` applies.
///
/// Also run by `crate::autoload::prelude_probe` over the autoload closure, whose files
/// are only loaded after this prelude has been decided.
pub fn program_uses_surface(program: &[Stmt]) -> bool {
    detect::program_uses_ftp(program)
}

/// Injects the ftp prelude when the program references the `ext/ftp` surface, leaving
/// every other program untouched.
///
/// `force` comes from `--with-ftp`; otherwise the decision is
/// `detect::program_uses_ftp`. The prelude carries only declarations, so prepending it
/// is order-independent: PHP hoists them.
pub fn inject_if_used(
    program: Program,
    force: bool,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        if !force && !program_uses_surface(&program) {
            return program;
        }
        let mut declarations = ftp_declarations();
        inventory.record_program("ftp", &declarations);
        declarations.extend(program);
        declarations
    })
}




