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
//!   while a line is being edited (`crate::codegen::block_emit`).
//! - `READLINE_LIB` is predefined in the shared catalog and needs no prelude.

mod build;
mod detect;
#[cfg(test)]
mod fragments;

use crate::parser::ast::{Program, Stmt, StmtKind};

/// Builds the readline surface declarations.
pub(crate) fn readline_declarations() -> Program {
    build::readline_declarations()
}

/// Parses the PHP form of the prelude; the oracle's reference side.
#[cfg(test)]
pub(crate) fn parsed_prelude() -> Program {
    let tokens =
        crate::lexer::tokenize(fragments::SRC).expect("readline prelude PHP must tokenize");
    crate::parser::parse_internal(&tokens).expect("readline prelude PHP must parse")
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
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        if !force && !program_uses_surface(&program) {
            return program;
        }
        let mut declarations = readline_declarations();
        inventory.record_program("readline", &declarations);
        declarations.extend(program);
        declarations
    })
}

/// Injects the WASM-only `readline` stub when the program references the surface.
///
/// `wasm32-wasi` has no native code, so the extern-bridge prelude above can never link
/// there. The WASM backend instead serves `readline()` itself (`RuntimeFnId::Readline`,
/// lowered to the module-internal `__rt_readline` helper: a WASI `fd_read` on stdin, with
/// EOF answering `false`). This stub only gives the checker a signature to resolve
/// `readline(...)` calls against — EIR lowering intercepts calls to the name and emits
/// the runtime call directly, so the stub body never executes. A program that declares
/// its own `readline` is left untouched.
pub fn inject_wasm_stub_if_used(
    program: Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        if !detect::program_uses_readline(&program) {
            return program;
        }
        let user_declares = program.iter().any(|stmt| {
            matches!(&stmt.kind, StmtKind::FunctionDecl { name, .. } if name.eq_ignore_ascii_case("readline"))
        });
        if user_declares {
            return program;
        }
        let tokens = crate::lexer::tokenize(
            "<?php function readline(?string $prompt = null): string|false { return false; }",
        )
        .expect("wasm readline stub must tokenize");
        let stub =
            crate::parser::parse_internal(&tokens).expect("wasm readline stub must parse");
        inventory.record_program("readline", &stub);
        let mut out = Vec::with_capacity(program.len() + 1);
        out.extend(stub);
        out.extend(program);
        out
    })
}

#[cfg(test)]
mod oracle_tests {
    //! Purpose:
    //! Parse-parity oracle for the built readline surface: `build::readline_declarations`
    //! must equal the parse of the PHP form, declaration by declaration.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Spans are stripped because a built node has none and a parsed one does;
    //!   everything else (order, types, nesting, name qualification) must match.
    //! - Every diverging declaration is reported, and `ELEPHC_READLINE_ORACLE_DUMP=<dir>`
    //!   writes both renderings of each.

    use super::*;
    use crate::parser::ast::StmtKind;

    /// The built declarations are the parse of the PHP form, node for node.
    #[test]
    fn built_declarations_match_the_php() {
        let parsed = parsed_prelude();
        let built = build::readline_declarations();
        assert_eq!(
            built.len(),
            parsed.len(),
            "declaration count differs: built {} vs parsed {}",
            built.len(),
            parsed.len()
        );
        let mut differing = Vec::new();
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            let decl = declaration_label(parsed_stmt);
            let left = strip_spans(&format!("{built_stmt:?}"));
            let right = strip_spans(&format!("{parsed_stmt:?}"));
            if left == right {
                continue;
            }
            if let Ok(dir) = std::env::var("ELEPHC_READLINE_ORACLE_DUMP") {
                std::fs::write(format!("{dir}/built_{decl}.txt"), left.replace("}, ", "},\n"))
                    .expect("dump built");
                std::fs::write(format!("{dir}/parsed_{decl}.txt"), right.replace("}, ", "},\n"))
                    .expect("dump parsed");
            }
            differing.push(decl);
        }
        assert!(
            differing.is_empty(),
            "built declarations differ from their PHP form: {differing:?}"
        );
    }

    /// Names one declaration for the oracle's failure message.
    fn declaration_label(stmt: &Stmt) -> String {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. } | StmtKind::ExternFunctionDecl { name, .. } => {
                name.clone()
            }
            _ => "other".to_string(),
        }
    }

    /// Removes span payloads so a synthetic node and a parsed node compare on structure.
    fn strip_spans(rendered: &str) -> String {
        let mut cleaned = String::with_capacity(rendered.len());
        let mut rest = rendered;
        while let Some(at) = rest.find("Span {") {
            cleaned.push_str(&rest[..at]);
            cleaned.push_str("Span");
            let after = &rest[at..];
            let close = after.find('}').map(|end| end + 1).unwrap_or(after.len());
            rest = &after[close..];
        }
        cleaned.push_str(rest);
        cleaned
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Structural checks for the readline prelude declarations.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The public function set is compared with the shared builtin catalog, so a
    //!   contract without a prelude function (or the reverse) fails here.
    //! - The extern block is compared with the bridge's exported symbols by name.

    use super::*;
    use crate::parser::ast::StmtKind;
    use elephc_builtin_contract::{contracts, PhpModule};

    /// The prelude declares exactly the catalogued `readline*` functions, and every
    /// other function is an `__elephc_readline_*` helper.
    #[test]
    fn declares_exactly_the_catalogued_functions() {
        let mut public: Vec<String> = readline_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name),
                _ => None,
            })
            .filter(|name| !name.starts_with("__elephc_readline_"))
            .collect();
        public.sort_unstable();
        let mut catalogued: Vec<String> = contracts()
            .iter()
            .filter(|contract| contract.module == PhpModule::Readline && !contract.internal)
            .map(|contract| contract.name.to_string())
            .collect();
        catalogued.sort_unstable();
        assert_eq!(public.len(), 13);
        assert_eq!(public, catalogued);
    }

    /// The bridge externs match its exports, all from the `elephc_readline` library.
    #[test]
    fn extern_block_matches_the_bridge_exports() {
        let mut declared: Vec<String> = readline_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::ExternFunctionDecl { name, library, .. } => {
                    assert_eq!(library.as_deref(), Some("elephc_readline"), "{name}");
                    Some(name)
                }
                _ => None,
            })
            .collect();
        declared.sort_unstable();
        let abi = include_str!("../crates/elephc-readline/src/abi.rs");
        let mut exported: Vec<String> = abi
            .lines()
            .filter_map(|line| {
                let rest = line
                    .strip_prefix("pub unsafe extern \"C\" fn ")
                    .or_else(|| line.strip_prefix("pub extern \"C\" fn "))?;
                Some(rest.split('(').next().unwrap_or(rest).to_string())
            })
            .collect();
        exported.sort_unstable();
        assert!(exported.len() >= 29, "unexpected export count {}", exported.len());
        assert_eq!(declared, exported);
    }

    /// `--with-readline` force-injects the surface for opaque dynamic eval source, and a
    /// program without the surface is left alone otherwise.
    #[test]
    fn injection_follows_use_or_force() {
        let mut inventory = crate::optimize::reachability::PreludeInventory::new();
        let untouched = inject_if_used(Vec::new(), false, &mut inventory);
        assert!(untouched.is_empty());
        let forced = inject_if_used(Vec::new(), true, &mut inventory);
        assert!(forced.iter().any(|stmt| {
            matches!(&stmt.kind, StmtKind::FunctionDecl { name, .. } if name == "readline")
        }));
    }
}
