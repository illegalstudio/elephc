//! Purpose:
//! PHP's `ext/readline` surface in elephc-PHP: the 13 `readline*` functions, built on
//! the `elephc_readline` bridge extern block.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness via `inject_if_used`,
//!   before name resolution.
//! - `crate::autoload::prelude_probe`, through `program_uses_surface`.
//!
//! Key details:
//! - WHY A PRELUDE. Declaring the `extern "elephc_readline"` block is what links
//!   `libelephc_readline.a`, so the line editor is bridge-gated: a program that never
//!   calls a `readline*` function links no terminal code.
//! - BUILT, NOT PARSED. The declarations are `synthetic_class` builders transcribed from
//!   the PHP form in `fragments`. That text stays under `cfg(test)` as the node-by-node
//!   parse-parity oracle; the compiler never tokenizes it.
//! - The editor is the bridge, a reimplementation of what PHP exposes from GNU Readline
//!   (emacs editing, history, completion, the callback interface). It never calls PHP:
//!   the completion function and the line handler are events the prelude runs between
//!   bridge calls, which keeps the bridge free of callbacks into compiled code.
//! - Every exit sequence of a program that links the bridge runs
//!   `elephc_readline_exit_hook`, which gives the terminal back when the program exits
//!   while a line is being edited (`elephc_core::hooks::codegen_block_emit`).
//! - `READLINE_LIB` is predefined in the shared catalog and needs no prelude.

pub mod build;
pub mod detect;
pub mod fragments;

use elephc_chopper::syntax::parser::ast::{Program, Stmt};

/// Builds the readline surface declarations.
pub fn readline_declarations() -> Program {
    build::readline_declarations()
}

/// Parses the PHP form of the prelude; the oracle's reference side.
pub fn parsed_prelude() -> Program {
    let tokens =
        elephc_chopper::syntax::lexer::tokenize(fragments::SRC).expect("readline prelude PHP must tokenize");
    elephc_chopper::syntax::parser::parse_internal(&tokens).expect("readline prelude PHP must parse")
}

/// Whether `program` uses this prelude's surface; the same test `inject_if_used` applies.
///
/// Also run by `crate::autoload::prelude_probe` over the autoload closure, whose files
/// are only loaded after this prelude has been decided.
pub fn program_uses_surface(program: &[Stmt]) -> bool {
    detect::program_uses_readline(program)
}

/// Injects the readline prelude when the program references the `ext/readline`
/// surface, leaving every other program untouched.
///
/// `force` comes from `--with-readline`; otherwise the decision is
/// `detect::program_uses_readline`. The prelude carries only declarations, so
/// prepending it is order-independent: PHP hoists them.
pub fn inject_if_used(
    program: Program,
    force: bool,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        if !force && !program_uses_surface(&program) {
            return program;
        }
        let mut declarations = readline_declarations();
        inventory.record_program("readline", &declarations);
        declarations.extend(program);
        declarations
    })
}




