//! Purpose:
//! The mysqli standard-library surface (MySQL / MariaDB), implemented in
//! elephc-PHP as a second front-end over the existing `elephc_pdo` bridge.
//! Declares `mysqli`, `mysqli_stmt`, `mysqli_result`, `mysqli_sql_exception`,
//! the `MYSQLI_*` constants, and the `mysqli_*` procedural aliases — never the
//! PDO classes: a mysqli-only program must not see `PDO` / `PDOStatement` or
//! throw `PDOException`.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness via
//!   `inject_if_used`, after the PDO prelude injection and before name
//!   resolution.
//!
//! Key details:
//! - The surface is BUILT as AST (`build::mysqli_declarations`), not parsed:
//!   the PHP fragments (`constants`, `exception`, `connection`, `result`,
//!   `statement`, `procedural`, assembled per version by `fragments`) are
//!   `cfg(test)` and serve only as the node-by-node parse-parity oracle the
//!   build is checked against, so the compiler never tokenizes PHP on its own
//!   behalf for a mysqli compile.
//! - The prelude is injected only when the program references a mysqli symbol
//!   (see `detect`) or `--with-mysqli` forces it; injection also prepends the
//!   shared `extern "elephc_pdo"` block via
//!   `pdo_prelude::inject_bridge_externs`, which is idempotent so a program
//!   using both PDO and mysqli declares the externs exactly once.
//! - Declaring the shared externs is what makes the checker record the
//!   `elephc_pdo` staticlib, so mysqli programs link the bridge with no new
//!   `BRIDGES` entry.
//! - `extension_loaded('mysqli')` reporting is surface-based: the pipeline
//!   records the "mysqli" surface when this prelude is injected (the shared
//!   archive alone identifies no extension). `mysqlnd` is never reported.

use elephc_chopper::syntax::parser::ast::{Program, Stmt};
use elephc_core::php_version::PhpVersion;

pub mod build;
mod connection;
mod constants;
pub mod detect;
mod driver;
mod exception;
pub mod fragments;
mod procedural;
mod result;
mod statement;

/// Returns whether the program references the mysqli surface. Exposed so the
/// pipeline (and the test harnesses) can record the "mysqli" PHP surface for
/// `extension_loaded()` reporting using the same detection that decides
/// prelude injection.
///
/// Runs under `elephc_chopper::syntax::compiler_stack::with_compiler_stack` (issue #1149): the scan walks the whole
/// program, so an embedder calling it without the CLI driver's wrapper gets the same stack budget.
pub fn program_uses_mysqli(program: &[Stmt]) -> bool {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        program_uses_mysqli_on_compiler_stack(program)
    })
}

/// The body of [`program_uses_mysqli`], run on the stack `with_compiler_stack` sized.
fn program_uses_mysqli_on_compiler_stack(program: &[Stmt]) -> bool {
    detect::program_uses_mysqli(program)
}

/// Prepends the mysqli prelude (and, idempotently, the shared `elephc_pdo`
/// extern block) to `program` when it references the mysqli surface, so the
/// classes and externs compile through the normal pipeline only for
/// mysqli-using programs. The prelude carries only declarations, which are
/// hoisted, so prepending does not change top-level execution order.
///
/// `force` (set by `--with-mysqli`) bypasses the usage scan so the mysqli
/// surface is always injected and the bridge always linked. The PDO classes are
/// never injected by this path.
///
/// Injection records every prelude declaration in `inventory` under the
/// `"mysqli"` group, so `--with-mysqli` can root the whole surface through
/// reachability (`forced_groups`) exactly like `--with-pdo` — without it, a
/// program with no static mysqli reference would have the forced surface
/// dead-code-eliminated out of the binary.
///
/// Runs under `elephc_chopper::syntax::compiler_stack::with_compiler_stack` (issue #1149): its usage scan walks the
/// whole program, so an embedder calling it without the CLI driver's wrapper gets the same stack
/// budget.
pub fn inject_if_used(
    program: Program,
    force: bool,
    php_version: PhpVersion,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        inject_if_used_on_compiler_stack(program, force, php_version, inventory)
    })
}

/// The body of [`inject_if_used`], run on the stack `with_compiler_stack` sized.
fn inject_if_used_on_compiler_stack(
    program: Program,
    force: bool,
    php_version: PhpVersion,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    if !force && !detect::program_uses_mysqli(&program) {
        return program;
    }
    // BUILT, not parsed. `build::mysqli_declarations` produces the same AST the PHP
    // fragments parse to — `built_declarations_match_the_php_for_every_version`
    // compares them node by node for every profile — so the tokenizer and parser
    // no longer run over the embedded source on a mysqli compile. Every compile
    // gets a fresh program because later passes mutate the injected AST.
    let mut combined = build::mysqli_declarations(php_version);
    inventory.record_program("mysqli", &combined);
    combined.extend(program);
    // Shared with the PDO prelude; idempotent, so whichever surface injects
    // second finds the block already declared and leaves it alone.
    crate::pdo_prelude::inject_bridge_externs(combined)
}

/// Returns the complete assembled mysqli prelude PHP for one version, for the
/// transcription driver (`synthetic_class::transcribe::tests`) and the oracle.
pub fn assembled_source_for_version(php_version: PhpVersion) -> String {
    fragments::source_for_version(php_version)
}

/// Parses the assembled mysqli prelude PHP for one version exactly as the
/// compiler used to at injection time; the oracle's reference side.
pub fn parsed_prelude_for_version(php_version: PhpVersion) -> Program {
    let source = fragments::source_for_version(php_version);
    let tokens = elephc_chopper::syntax::lexer::tokenize(&source)
        .unwrap_or_else(|e| panic!("PHP {php_version} mysqli prelude must tokenize: {e:?}"));
    elephc_chopper::syntax::parser::parse_internal(&tokens)
        .unwrap_or_else(|e| panic!("PHP {php_version} mysqli prelude must parse: {e:?}"))
}

#[cfg(test)]
mod oracle_tests {
    //! Purpose:
    //! The parse-parity oracle for the built mysqli surface: for every PHP
    //! version, `build::mysqli_declarations` must equal the parse of the PHP the
    //! same version used to ship, declaration by declaration.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Spans are stripped because a built node has none and a parsed one does;
    //!   everything else — order, types, nesting, name qualification — must match.
    //! - `ELEPHC_MYSQLI_ORACLE_DUMP=<dir>` writes both renderings of a diverging
    //!   declaration out to be diffed, since one enormous line is undiffable.

    use super::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;

    /// THE ORACLE FOR THE TRANSCRIPTION: the built AST must equal the parse of
    /// the PHP the same profile ships, for every profile. The three hand-written
    /// version conditionals (`$reportMode` default, `fetch_column`,
    /// `execute_query`) are exactly what a transcription cannot check by itself,
    /// and a conditional in the wrong branch still compiles — this names the
    /// declaration that diverged instead.
    #[test]
    fn built_declarations_match_the_php_for_every_version() {
        for version in PhpVersion::ALL {
            let parsed = parsed_prelude_for_version(version);
            let built = build::mysqli_declarations(version);
            assert_eq!(
                built.len(),
                parsed.len(),
                "PHP {version}: declaration COUNT differs — built {} vs parsed {}",
                built.len(),
                parsed.len()
            );
            for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
                let decl = declaration_label(parsed_stmt);
                let left = strip_spans(&format!("{built_stmt:?}"));
                let right = strip_spans(&format!("{parsed_stmt:?}"));
                if left != right {
                    if let Ok(dir) = std::env::var("ELEPHC_MYSQLI_ORACLE_DUMP") {
                        let spelling = version.spelling().replace('.', "_");
                        std::fs::write(
                            format!("{dir}/built_{spelling}_{decl}.txt"),
                            left.replace("}, ", "},\n"),
                        )
                        .expect("dump built");
                        std::fs::write(
                            format!("{dir}/parsed_{spelling}_{decl}.txt"),
                            right.replace("}, ", "},\n"),
                        )
                        .expect("dump parsed");
                    }
                    let at = left
                        .chars()
                        .zip(right.chars())
                        .position(|(a, b)| a != b)
                        .unwrap_or_else(|| left.chars().count().min(right.chars().count()));
                    let built_excerpt: String = left.chars().skip(at).take(300).collect();
                    let parsed_excerpt: String = right.chars().skip(at).take(300).collect();
                    panic!("PHP {version}: built `{decl}` differs from its PHP at character {at}\nBuilt: {built_excerpt}\nParsed: {parsed_excerpt}");
                }
            }
        }
    }

    /// The built program must carry the internal source mode the parsed one got
    /// from `parse_internal`, or name resolution would treat the prelude's
    /// `__elephc_*` calls as user code.
    #[test]
    fn built_declarations_are_stamped_internal() {
        for stmt in build::mysqli_declarations(PhpVersion::default()) {
            assert_eq!(
                stmt.source_mode,
                crate::source::SourceMode::Internal,
                "{} must be built under the internal source mode",
                declaration_label(&stmt)
            );
        }
    }

    /// Names a top-level declaration for assertion messages and dump files.
    fn declaration_label(stmt: &Stmt) -> String {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. }
            | StmtKind::ClassDecl { name, .. }
            | StmtKind::ExternFunctionDecl { name, .. }
            | StmtKind::ConstDecl { name, .. } => name.clone(),
            other => format!("{other:?}").chars().take(40).collect(),
        }
    }

    /// Removes span payloads so a built node and a parsed node compare on
    /// structure alone.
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
        crate::synthetic_class::oracle::assignment_names(&cleaned)
    }
}


