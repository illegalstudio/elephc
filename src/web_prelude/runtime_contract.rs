//! Purpose:
//! Declares the runtime contract of `--web` programs: the interfaces of `Elephc\Worker` and
//! `Elephc\Snapshot`, and the classes of `Elephc\Web` that implement them over the server's
//! background workers and shared snapshots.
//!
//! Called from:
//! - `crate::pipeline::compile()`, once autoloaded files are part of the program.
//!
//! Key details:
//! - Injected only when a file of the program names the contract, so other servers neither
//!   declare it nor link its symbols.
//! - The declarations are built as AST; no PHP text is parsed outside tests. The PHP form in
//!   `tests/fixtures/web-runtime-contract/` is only the reference of the parity test.
//! - `contract` has no native call, so another runtime can implement the same interfaces.
//!   Native calls live in `adapter`.
//! - Runs after name resolution: the declarations are resolved on their way in.

mod adapter;
mod contract;

use std::collections::HashSet;

use crate::names::php_symbol_key;
use crate::parser::ast::{Program, Stmt, StmtKind};
use crate::synthetic_class::{internal_declarations, with_synthetic_spans};

/// The inventory group the injected declarations are recorded under.
const INVENTORY_GROUP: &str = "web-runtime-contract";

/// Namespaces and classes whose use requires the declarations, as normalized symbol keys.
const NAMESPACES: [&str; 2] = ["elephc\\worker\\", "elephc\\snapshot\\"];
const CLASSES: [&str; 4] = [
    "elephc\\web\\backgroundworker",
    "elephc\\web\\backgroundworkercontext",
    "elephc\\web\\snapshotstore",
    "elephc\\web\\snapshotnotfoundexception",
];

/// Prepends the contract to a resolved `--web` program that names it.
pub fn inject_if_used(
    program: Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Result<Program, crate::errors::CompileError> {
    crate::compiler_stack::with_compiler_stack(|| {
        if !is_used(&program) {
            return Ok(program);
        }
        let mut declared = HashSet::new();
        collect_interfaces(&program, &mut declared);
        let mut combined = crate::name_resolver::resolve(declarations())?;
        // An application may ship its own copy of the portable interfaces to run elsewhere.
        combined.retain(|stmt| match &stmt.kind {
            StmtKind::InterfaceDecl { name, .. } => !declared.contains(&php_symbol_key(name)),
            _ => true,
        });
        inventory.record_program(INVENTORY_GROUP, &combined);
        combined.extend(program);
        Ok(combined)
    })
}

/// Collects the interfaces a resolved program declares, as normalized symbol keys.
fn collect_interfaces(body: &[Stmt], declared: &mut HashSet<String>) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::InterfaceDecl { name, .. } => {
                declared.insert(php_symbol_key(name));
            }
            StmtKind::NamespaceBlock { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::Synthetic(body) => collect_interfaces(body, declared),
            _ => {}
        }
    }
}

/// Returns whether a resolved program names a class or interface of the contract.
fn is_used(program: &Program) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.classes.iter().chain(&usage.literals).any(|name| {
        CLASSES.contains(&name.as_str())
            || NAMESPACES.iter().any(|namespace| name.starts_with(namespace))
    })
}

/// Builds the contract, its implementation and the server symbols they need.
///
/// The nodes carry synthetic spans: the checker takes a line of 0 for its own built-ins, and
/// would give the `array` parameters of these methods the storage of one call site.
pub(crate) fn declarations() -> Program {
    internal_declarations(|| {
        with_synthetic_spans(|| {
            let mut program = contract::namespaces();
            program.push(adapter::namespace());
            program.extend(adapter::functions());
            program.extend(adapter::externs());
            program
        })
    })
}

/// Returns the PHP reference of the declarations as one source.
#[cfg(test)]
pub(crate) fn reference_source() -> String {
    let adapter = include_str!("../../tests/fixtures/web-runtime-contract/adapter.php");
    let contract = include_str!("../../tests/fixtures/web-runtime-contract/contract.php");
    format!("{contract}\n{}", adapter.replacen("<?php", "", 1))
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Demand gating of the runtime contract, and parity of its AST with the PHP reference.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Fixtures are name-resolved first, as in the pipeline.

    use super::*;

    /// Lists every declaration with its namespace, without source positions.
    fn outline(program: Program) -> Vec<String> {
        /// Renders one statement of `namespace`, leaving out its spans.
        fn render(namespace: &str, stmt: &Stmt) -> String {
            let text = format!("{stmt:?}");
            let mut parts = text.split("Span {");
            let mut out = format!("{namespace}: {}", parts.next().unwrap_or_default());
            for part in parts {
                out.push_str(part.split_once('}').map_or("", |(_, rest)| rest));
            }
            out
        }
        let mut out = Vec::new();
        for stmt in &program {
            match &stmt.kind {
                StmtKind::NamespaceBlock { name, body } => {
                    let name = name.as_ref().map_or("", |name| name.as_str());
                    out.extend(body.iter().map(|stmt| render(name, stmt)));
                }
                StmtKind::ExternFunctionDecl { .. } => {}
                _ => out.push(render("", stmt)),
            }
        }
        out
    }

    /// The built declarations are the parse of the PHP reference, node for node.
    #[test]
    fn built_declarations_match_the_php_reference() {
        let tokens = crate::lexer::tokenize(&reference_source()).expect("reference tokenizes");
        let parsed = crate::parser::parse_internal(&tokens).expect("reference parses");
        let (built, parsed) = (outline(declarations()), outline(parsed));
        assert_eq!(built.len(), 12);
        assert_eq!(built.len(), parsed.len());
        for (built, parsed) in built.iter().zip(&parsed) {
            assert_eq!(built, parsed);
        }
    }

    /// Returns whether a resolved fixture receives the contract.
    fn injects(source: &str) -> bool {
        let program = crate::parser::parse_test_source(source).expect("fixture parses");
        let program = crate::name_resolver::resolve(program).expect("fixture resolves");
        let before = program.len();
        inject_if_used(program, &mut Default::default()).expect("contract resolves").len() > before
    }

    /// Every way to name the contract injects it, imported, aliased or in a type hint.
    #[test]
    fn naming_the_contract_injects_it() {
        for source in [
            "<?php namespace App; use Elephc\\Worker\\WorkerInterface; abstract class A implements WorkerInterface {}",
            "<?php namespace App; use Elephc\\Web\\SnapshotStore as Store; echo count((new Store())->get('x'));",
            "<?php use Elephc\\Snapshot\\SnapshotReaderInterface; function f(SnapshotReaderInterface $r): void {}",
            "<?php \\elephc\\web\\BACKGROUNDWORKER::register('x', $w);",
        ] {
            assert!(injects(source), "{source}");
        }
    }

    /// The application lifecycle's classes and unrelated workers do not pull it in.
    #[test]
    fn other_programs_stay_untouched() {
        for source in [
            "<?php echo 'ok';",
            "<?php namespace App; class Worker {} new Worker();",
            "<?php Elephc\\Web\\Worker::register($application);",
        ] {
            assert!(!injects(source), "{source}");
        }
    }
}
