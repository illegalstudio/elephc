#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]
//! Oracle tests for the extracted `elephc_resolver::assertions` module: they run in
//! the root crate so the root-installed hooks are available.

mod assertions_tests {
use elephc_chopper::syntax::parser::ast::{Expr, ExprKind, Program, Stmt, StmtKind};
use elephc_core::magic_constants::walker::walk_program;
use elephc_resolver::assertions::AssertionGuard;

#[cfg(test)]
    mod inner {
    use super::*;
    use elephc_chopper::syntax::parser::ast::{Stmt, StmtKind};

    /// Parses `source`, resolves its names and applies the pass with `zend.assertions` at
    /// `startup`.
    fn rewrite(source: &str, compiled_out: bool) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("tokens");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("program");
        crate::prelude_hooks::install_prelude_hooks();
        let program = crate::name_resolver::resolve(program).expect("resolved names");
        walk_program(program, &mut AssertionGuard { compiled_out })
    }

    /// Returns the expression of the `index`-th expression statement, looking inside a
    /// braced namespace.
    fn statement_expr(program: &[Stmt], index: usize) -> &Expr {
        let statements: Vec<&Stmt> = program
            .iter()
            .flat_map(|stmt| match &stmt.kind {
                StmtKind::NamespaceBlock { body, .. } => body.iter().collect::<Vec<_>>(),
                _ => vec![stmt],
            })
            .filter(|stmt| matches!(stmt.kind, StmtKind::ExprStmt(_)))
            .collect();
        match &statements[index].kind {
            StmtKind::ExprStmt(expr) => expr,
            _ => unreachable!(),
        }
    }

    /// A direct call, qualified or not, gets the run-time guard around the original call.
    #[test]
    fn direct_calls_are_guarded() {
        let program = rewrite("<?php\nassert($a);\n\\assert($b, 'm');\n", false);
        for index in 0..2 {
            let ExprKind::Ternary { condition, then_expr, else_expr } = &statement_expr(&program, index).kind else {
                panic!("statement {index} is not guarded");
            };
            assert!(matches!(&condition.kind, ExprKind::FunctionCall { name, args }
                if name.as_str() == "__elephc_assertions_enabled" && args.is_empty()));
            assert!(matches!(&then_expr.kind, ExprKind::FunctionCall { args, .. } if args.len() == 2));
            assert!(matches!(else_expr.kind, ExprKind::BoolLiteral(true)));
        }
    }

    /// `zend.assertions=-1` leaves `true` in place of the call and its arguments.
    #[test]
    fn negative_startup_compiles_calls_away() {
        let program = rewrite("<?php\nassert(f());\n", true);
        assert!(matches!(statement_expr(&program, 0).kind, ExprKind::BoolLiteral(true)));
    }

    /// An unqualified call in a namespace is php's `assert`; an explicitly qualified one is not.
    #[test]
    fn namespaced_calls_follow_php() {
        let program = rewrite("<?php\nnamespace App {\nassert($a);\nOther\\assert($b);\n}\n", false);
        assert!(matches!(statement_expr(&program, 0).kind, ExprKind::Ternary { .. }));
        assert!(matches!(statement_expr(&program, 1).kind, ExprKind::FunctionCall { .. }));
    }
}
}
