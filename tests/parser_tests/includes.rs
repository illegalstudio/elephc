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

/// Verifies that `require` parses as a general binary-expression operand instead of only as a
/// direct assignment or return value.
#[test]
fn test_require_as_binary_operand_parses_as_include_value() {
    let stmts = parse_source("<?php $y = 10 + (require 'five.php');");
    match &stmts[0].kind {
        StmtKind::Assign { name, value } => {
            assert_eq!(name, "y");
            match &value.kind {
                ExprKind::BinaryOp { left, op, right } => {
                    assert_eq!(op, &BinOp::Add);
                    assert_eq!(left.kind, ExprKind::IntLiteral(10));
                    assert_eq!(assert_include_value(&right.kind), (false, true));
                }
                other => panic!("Expected BinaryOp value, got {:?}", other),
            }
        }
        other => panic!("Expected Assign, got {:?}", other),
    }
}

/// `require (expr) . 'x'` takes the whole expression as its operand, as php does: the
/// parenthesised group is the left side of the concatenation, not the include's argument.
#[test]
fn test_require_with_a_parenthesised_prefix_takes_the_whole_expression() {
    for keyword in ["include", "include_once", "require", "require_once"] {
        let stmts = parse_source(&format!("<?php {keyword} ($d ?: 'x') . '/f.php';"));
        assert_eq!(stmts.len(), 1, "{keyword}");
        let StmtKind::Include { path, .. } = &stmts[0].kind else {
            panic!("expected Include for {keyword}");
        };
        assert!(
            matches!(&path.kind, ExprKind::BinaryOp { op: BinOp::Concat, .. }),
            "{keyword}: {:?}",
            path.kind
        );
    }
    // The value form takes the same operand.
    let stmts = parse_source("<?php $r = require ($d) . '/f.php';");
    let StmtKind::Assign { value, .. } = &stmts[0].kind else {
        panic!("expected Assign");
    };
    let ExprKind::IncludeValue { path, .. } = &value.kind else {
        panic!("expected IncludeValue, got {:?}", value.kind);
    };
    assert!(matches!(&path.kind, ExprKind::BinaryOp { op: BinOp::Concat, .. }));
}

/// `include('f.php')` stays a parenthesised operand.
#[test]
fn test_include_with_parentheses_around_the_whole_path_still_parses() {
    let stmts = parse_source("<?php include('file.php'); require_once ('a' . 'b');");
    assert_eq!(stmts.len(), 2);
    let StmtKind::Include { path, .. } = &stmts[0].kind else {
        panic!("expected Include");
    };
    assert_path_string_literal(path, "file.php");
}
