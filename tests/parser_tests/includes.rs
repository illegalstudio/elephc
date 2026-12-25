//! Purpose:
//! Integration or regression tests for parser AST coverage of includes, including word logical typed assignment rhs requires parentheses, include parses, and require parses.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP snippets cover successful AST shapes plus malformed syntax that must fail during parsing.

use super::*;

/// Verifies that `<?php int $x = true or false;` fails to parse because the RHS of a
/// typed assignment requires parentheses — the `or` keyword has lower precedence than
/// the `=` sign, which would incorrectly parse as `(int $x = true) or false`.
#[test]
fn test_word_logical_typed_assignment_rhs_requires_parentheses() {
    assert!(parse_fails("<?php int $x = true or false;"));
}

/// Verifies that `<?php include 'file.php';` parses to an `Include` with path StringLiteral
/// "file.php", once=false, required=false.
#[test]
fn test_include_parses() {
    let stmts = parse_source("<?php include 'file.php';");
    assert_eq!(stmts.len(), 1);
    if let StmtKind::Include {
        path,
        once,
        required,
    } = &stmts[0].kind
    {
        assert_path_string_literal(path, "file.php");
        assert!(!once);
        assert!(!required);
    } else {
        panic!("expected Include");
    }
}

/// Verifies that `<?php @include 'file.php';` parses with error suppression applied to the include.
#[test]
fn test_error_suppressed_include_parses() {
    let stmts = parse_source("<?php @include 'file.php';");
    assert_eq!(stmts.len(), 1);
    if let StmtKind::Include {
        path,
        once,
        required,
    } = &stmts[0].kind
    {
        assert_path_string_literal(path, "file.php");
        assert!(!once);
        assert!(!required);
    } else {
        panic!("expected Include");
    }
}

/// Verifies that `<?php require 'file.php';` parses with required=true, once=false.
#[test]
fn test_require_parses() {
    let stmts = parse_source("<?php require 'file.php';");
    if let StmtKind::Include {
        path,
        once,
        required,
    } = &stmts[0].kind
    {
        assert_path_string_literal(path, "file.php");
        assert!(!once);
        assert!(required);
    } else {
        panic!("expected Include (require)");
    }
}

/// Verifies that `<?php include_once 'file.php';` parses with once=true, required=false.
#[test]
fn test_include_once_parses() {
    let stmts = parse_source("<?php include_once 'file.php';");
    if let StmtKind::Include { once, required, .. } = &stmts[0].kind {
        assert!(once);
        assert!(!required);
    } else {
        panic!("expected Include (include_once)");
    }
}

/// Verifies that `<?php require_once 'file.php';` parses with once=true, required=true.
#[test]
fn test_require_once_parses() {
    let stmts = parse_source("<?php require_once 'file.php';");
    if let StmtKind::Include { once, required, .. } = &stmts[0].kind {
        assert!(once);
        assert!(required);
    } else {
        panic!("expected Include (require_once)");
    }
}

/// Verifies that `<?php include('file.php');` (parenthesized path) parses to an `Include`
/// with a string literal path. Parenthesized include paths are valid PHP.
#[test]
fn test_include_with_parens_parses() {
    let stmts = parse_source("<?php include('file.php');");
    if let StmtKind::Include { path, .. } = &stmts[0].kind {
        assert_path_string_literal(path, "file.php");
    } else {
        panic!("expected Include");
    }
}

/// Verifies that `<?php require __DIR__ . '/lib/x.php';` parses with a binary concatenation
/// of `__DIR__` magic constant and a string literal as the include path.
#[test]
fn test_require_with_dunder_dir_concat_parses() {
    let stmts = parse_source("<?php require __DIR__ . '/lib/x.php';");
    if let StmtKind::Include { path, .. } = &stmts[0].kind {
        match &path.kind {
            ExprKind::BinaryOp { left, op: BinOp::Concat, right } => {
                assert_eq!(left.kind, ExprKind::MagicConstant(MagicConstant::Dir));
                assert_eq!(right.kind, ExprKind::StringLiteral("/lib/x.php".to_string()));
            }
            other => panic!("expected BinaryOp(Concat) path, got {:?}", other),
        }
    } else {
        panic!("expected Include");
    }
}

/// Verifies that `<?php require BASE . '/x.php';` parses with a binary concatenation of
/// a constant reference and a string literal as the include path.
#[test]
fn test_require_with_const_ref_parses() {
    let stmts = parse_source("<?php require BASE . '/x.php';");
    if let StmtKind::Include { path, .. } = &stmts[0].kind {
        match &path.kind {
            ExprKind::BinaryOp { left, op: BinOp::Concat, right } => {
                match &left.kind {
                    ExprKind::ConstRef(name) => assert_eq!(name.as_str(), "BASE"),
                    other => panic!("expected ConstRef left, got {:?}", other),
                }
                assert_eq!(right.kind, ExprKind::StringLiteral("/x.php".to_string()));
            }
            other => panic!("expected BinaryOp(Concat) path, got {:?}", other),
        }
    } else {
        panic!("expected Include");
    }
}

// --- Exponentiation ---

/// Asserts that `expr` is the transient `IncludeValue` marker the parser emits for an
/// expression-position include, returning its `(once, required)` flags for the caller to check.
/// The resolver later expands this marker into caller-scope statements.
fn assert_include_value(expr: &ExprKind) -> (bool, bool) {
    match expr {
        ExprKind::IncludeValue { once, required, .. } => (*once, *required),
        other => panic!("Expected IncludeValue, got {:?}", other),
    }
}

/// Verifies that `return require X;` parses to `return <IncludeValue>`, carrying the include's
/// once/required flags for the resolver to expand into the caller's scope.
#[test]
fn test_return_require_parses_as_include_value() {
    let stmts = parse_source("<?php function f() { return require 'helper.php'; }");
    let body = match &stmts[0].kind {
        StmtKind::FunctionDecl { body, .. } => body,
        other => panic!("Expected FunctionDecl, got {:?}", other),
    };
    match &body[0].kind {
        StmtKind::Return(Some(value)) => {
            assert_eq!(assert_include_value(&value.kind), (false, true));
        }
        other => panic!("Expected Return, got {:?}", other),
    }
}

/// Verifies that `$x = require_once X;` assigns the `IncludeValue` marker so the resolver can
/// expand it, and that the once/required flags are carried through.
#[test]
fn test_assign_require_parses_as_include_value() {
    let stmts = parse_source("<?php $x = require_once 'helper.php';");
    match &stmts[0].kind {
        StmtKind::Assign { name, value } => {
            assert_eq!(name, "x");
            assert_eq!(assert_include_value(&value.kind), (true, true));
        }
        other => panic!("Expected Assign, got {:?}", other),
    }
}

/// Recursively searches an expression tree for an `IncludeValue` node, returning its
/// `(once, required)` flags. Used by tests that verify expression-position includes
/// nested inside larger expressions (null-coalesce, ternary, call args, etc.).
fn find_include_value(expr: &Expr) -> Option<(bool, bool)> {
    match &expr.kind {
        ExprKind::IncludeValue { once, required, .. } => Some((*once, *required)),
        ExprKind::Closure { .. } => None,
        ExprKind::NullCoalesce { value, default } => {
            find_include_value(value).or_else(|| find_include_value(default))
        }
        ExprKind::BinaryOp { left, right, .. } => {
            find_include_value(left).or_else(|| find_include_value(right))
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            find_include_value(condition)
                .or_else(|| find_include_value(then_expr))
                .or_else(|| find_include_value(else_expr))
        }
        ExprKind::ShortTernary { value, default } => {
            find_include_value(value).or_else(|| find_include_value(default))
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ArrayLiteral(args)
        | ExprKind::NewObject { args, .. } => args.iter().find_map(find_include_value),
        ExprKind::ExprCall { callee, args } => {
            find_include_value(callee).or_else(|| args.iter().find_map(find_include_value))
        }
        ExprKind::Assignment { target, value, .. } => {
            find_include_value(target).or_else(|| find_include_value(value))
        }
        ExprKind::Reference(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::Clone(inner)
        | ExprKind::ErrorSuppress(inner) => find_include_value(inner),
        _ => None,
    }
}

/// Verifies that `$x ??= require 'file.php';` parses — the Pratt parser must accept
/// `require` as a prefix expression on the RHS of a null-coalescing assignment.
/// The `IncludeValue` ends up as the `default` of the lowered `NullCoalesce` node.
#[test]
fn test_null_coalesce_assign_require_parses_as_include_value() {
    let stmts = parse_source("<?php $x ??= require 'file.php';");
    match &stmts[0].kind {
        StmtKind::Assign { name, value } => {
            assert_eq!(name, "x");
            let (once, required) = find_include_value(value)
                .expect("expected IncludeValue inside ??= RHS");
            assert!(!once);
            assert!(required);
        }
        other => panic!("Expected Assign, got {:?}", other),
    }
}

/// Verifies that `self::$prop ??= require 'file.php';` parses — the exact shape from
/// vendor/symfony/string/AbstractUnicodeString.php that previously failed with
/// "Unexpected token: Require".
#[test]
fn test_static_property_null_coalesce_assign_require_parses() {
    let stmts = parse_source(
        "<?php class C { public static $table = null; } self::$table ??= require __DIR__.'/data.php';",
    );
    // The class declaration is the first statement; the assignment is the second.
    assert!(stmts.len() >= 2, "expected class decl + assignment");
    let assign = &stmts[stmts.len() - 1];
    match &assign.kind {
        StmtKind::StaticPropertyAssign { value, .. } => {
            let (once, required) = find_include_value(value)
                .expect("expected IncludeValue inside static property ??= RHS");
            assert!(!once);
            assert!(required);
        }
        StmtKind::ExprStmt(expr) => {
            let (once, required) = find_include_value(expr)
                .expect("expected IncludeValue inside static property ??= ExprStmt");
            assert!(!once);
            assert!(required);
        }
        other => panic!("Expected StaticPropertyAssign or ExprStmt, got {:?}", other),
    }
}

/// Verifies that `$x = include 'file.php';` parses — plain `include` (not `require`)
/// in expression position on a plain assignment RHS.
#[test]
fn test_assign_include_parses_as_include_value() {
    let stmts = parse_source("<?php $x = include 'file.php';");
    match &stmts[0].kind {
        StmtKind::Assign { name, value } => {
            assert_eq!(name, "x");
            assert_eq!(assert_include_value(&value.kind), (false, false));
        }
        other => panic!("Expected Assign, got {:?}", other),
    }
}

/// Verifies that `f(require 'file.php');` parses — `require` as a function argument.
#[test]
fn test_require_as_function_argument_parses() {
    let stmts = parse_source("<?php f(require 'file.php');");
    match &stmts[0].kind {
        StmtKind::ExprStmt(expr) => {
            let (once, required) = find_include_value(expr)
                .expect("expected IncludeValue in function args");
            assert!(!once);
            assert!(required);
        }
        other => panic!("Expected ExprStmt, got {:?}", other),
    }
}

/// Verifies that `$x ? require 'a.php' : include 'b.php';` parses — `require`/`include`
/// in ternary branches.
#[test]
fn test_require_include_in_ternary_parses() {
    let stmts = parse_source("<?php $x ? require 'a.php' : include 'b.php';");
    match &stmts[0].kind {
        StmtKind::ExprStmt(expr) => {
            let found = find_include_value(expr)
                .expect("expected IncludeValue in ternary");
            // At least one branch must carry an IncludeValue; both do here.
            assert!(found.1 || !found.0); // required=true or once=false — just verify it's there
        }
        other => panic!("Expected ExprStmt, got {:?}", other),
    }
}

/// Verifies that `for ($x ??= require 'f.php'; …)` is still rejected — the for-clause
/// include check must catch `IncludeValue` nested inside a null-coalesce expression,
/// not just at the top level of an `Assign` value.
#[test]
fn test_for_clause_rejects_nested_include_value() {
    assert!(parse_fails("<?php for ($x ??= require 'f.php'; $x; $x) {}"));
}
