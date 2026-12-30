#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]
//! Purpose:
//! Pins the `Error` a method call raises when it breaks PHP visibility, so catch pruning keeps
//! the handler that receives it.
//!
//! Called from:
//! - The optimizer DCE unit tests.
//!
//! Key details:
//! - Runs the metadata-aware optimizer the compiler uses: only that path knows the receiver's
//!   exact class and summarizes the method body, which alone cannot throw here.

use elephc_chopper::syntax::parser::ast::*;
use elephc_chopper::syntax::span::Span;
use crate::optimize::*;

/// Optimizes `body` after a class with one method of each visibility, two methods that call
/// them from an allowed scope, and returns the program after catch pruning.
fn optimize_after_classes(body: &str) -> Program {
    let source = format!(r#"<?php
class Box {{
    private function hidden(): string {{ return "hidden"; }}
    protected function guarded(): string {{ return "guarded"; }}
    public function open(): string {{ return "open"; }}
    public function viaSelf(): string {{
        try {{ return (new Box())->hidden(); }} catch (Error $error) {{ return "caught"; }}
    }}
}}
class Child extends Box {{
    public function viaChild(): string {{
        try {{ return (new Box())->guarded(); }} catch (Error $error) {{ return "caught"; }}
    }}
}}
{body}
"#);
    let tokens = elephc_chopper::syntax::lexer::tokenize(&source).unwrap();
    let program = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
    let checked = crate::types::check(&program).unwrap();
    let optimizer = PostTypecheckOptimizer::new_with_type_metadata(
        &program, &checked.functions, &checked.classes, &checked.interfaces,
        &checked.scalar_guard_arg_sites,
    );
    optimizer.eliminate_dead_code(
        program, checked.local_binding_decision_spans(), checked.branch_boxed_store_sites.clone(),
        checked.nullable_property_read_sites.clone(),
    )
}

/// Reports whether `stmts` still hold a `try` with a `catch (Error ...)` clause.
fn has_error_catch(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|stmt| matches!(&stmt.kind,
        StmtKind::Try { catches, .. } if catches.iter().any(|catch|
            catch.exception_types.iter().any(|name| name == "Error"))))
}

/// Returns the optimized body of `class::method`.
fn method_body<'a>(program: &'a [Stmt], class: &str, method: &str) -> &'a [Stmt] {
    program
        .iter()
        .find_map(|stmt| match &stmt.kind {
            StmtKind::ClassDecl { name, methods, .. } if name == class => methods
                .iter()
                .find(|candidate| candidate.name == method)
                .map(|found| &found.body[..]),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{class}::{method} is declared"))
}

/// A private or protected instance method called on a `new` receiver from the global scope
/// throws `Error`, through `->` and `?->` alike, so its handler stays.
#[test]
fn test_inaccessible_instance_method_keeps_its_error_catch() {
    for call in ["(new Box())->hidden()", "(new Box())?->hidden()", "(new Box())->guarded()"] {
        let body = format!("try {{ echo {call}; }} catch (Error $error) {{ echo 'caught'; }}");
        assert!(has_error_catch(&optimize_after_classes(&body)), "{call} must keep its Error catch");
    }
}

/// A call PHP allows raises nothing, so a handler that only the method body could reach still
/// goes: a public method from anywhere, a private one from its class, a protected one from a
/// subclass.
#[test]
fn test_allowed_calls_still_drop_an_unreachable_catch() {
    let program = optimize_after_classes(
        "try { echo (new Box())->open(); } catch (Error $error) { echo 'caught'; }",
    );
    assert!(!has_error_catch(&program));
    assert!(!has_error_catch(method_body(&program, "Box", "viaSelf")));
    assert!(!has_error_catch(method_body(&program, "Child", "viaChild")));
}
