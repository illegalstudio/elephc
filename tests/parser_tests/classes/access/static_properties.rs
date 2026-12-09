//! Purpose:
//! Integration or regression tests for parser AST coverage of class static properties, including static property access, static property assignment, and static property compound assignment.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP snippets are parsed and assertions inspect AST shape, precedence, or expected parse failures.

use super::*;

/// A run-time class receiver keeps every static-property update form a parse, prefix included
/// (`++$c::$p` used to fail with "Expected ';'"), and the receiver stays a dynamic one.
#[test]
fn test_parse_dynamic_receiver_static_property_updates() {
    for source in [
        "<?php ++$c::$p;", "<?php --$c::$p;", "<?php $c::$p++;", "<?php $c::$p--;",
        "<?php $c::$p = 1;", "<?php $c::$p .= 'x';", "<?php $c::$p ??= 1;",
        "<?php $c::$arr[] = 1;", "<?php $c::$arr['k'] = 1;", "<?php echo ++$c::$p;",
    ] {
        let statements = parse_source(source);
        let rendered = format!("{statements:?}");
        assert!(rendered.contains("Dynamic("), "{source}: {rendered}");
        assert!(!rendered.contains("ReflectionClass"), "{source}: {rendered}");
    }
}

/// Nested postfix results reuse the old-value capture inside their single update statement.
#[test]
fn test_parse_static_nested_postfix_reuses_update_capture() {
    for expression in ["Counter::$items[0][1]++", "Counter::$items[key()][1]--"] {
        let statements = parse_source(&format!("<?php echo {expression};"));
        let StmtKind::Echo(Expr { kind: ExprKind::Assignment { value, prelude, .. }, .. })
            = &statements[0].kind else { panic!("{expression}: expected captured assignment"); };
        let StmtKind::NestedArrayAssign { value: update, .. } = &prelude.last().unwrap().kind
            else { panic!("{expression}: expected one nested update"); };
        let ExprKind::Assignment { prelude: captures, .. } = &update.kind
            else { panic!("{expression}: expected PHP incdec capture"); };
        let StmtKind::Assign { name, .. } = &captures[0].kind else { unreachable!() };
        assert!(matches!(&value.kind, ExprKind::Variable(result) if result == name),
            "{expression}: the postfix result must use the write-context old-value capture");
        assert!(!prelude.iter().any(|stmt| matches!(&stmt.kind,
            StmtKind::Assign { value: Expr { kind: ExprKind::ArrayAccess { .. }, .. }, .. })),
            "{expression}: do not insert a separate plain-read traversal");
    }
}

/// Direct static expression updates capture one read and reuse the PHP incdec local kernel.
#[test]
fn test_parse_static_property_array_incdec_expressions_read_once() {
    for expression in ["++Counter::$items[key()]", "Counter::$items[key()]++",
        "--Counter::$items[key()]", "Counter::$items[key()]--"]
    {
        let statements = parse_source(&format!("<?php echo {expression};"));
        let StmtKind::Echo(Expr { kind: ExprKind::Assignment { prelude, result_target, .. }, .. })
            = &statements[0].kind else { panic!("{expression}: expected captured assignment"); };
        let rendered = format!("{prelude:?}");
        assert_eq!(rendered.matches("ArrayAccess").count(), 1, "{expression}: {rendered}");
        assert_eq!(rendered.matches("FunctionCall").count(), 1, "{expression}: {rendered}");
        assert!(!rendered.contains("BinaryOp"), "{expression}: use PHP incdec, not numeric arithmetic");
        assert!(result_target.is_some(), "{expression}: return a captured value, not another read");
    }
}

/// Discarded prefix updates accept indexed static properties on every scoped receiver.
#[test]
fn test_parse_static_property_array_prefix_updates() {
    for receiver in ["Counter", "self", "parent", "static"] {
        for operator in ["++", "--"] {
            let source = format!("<?php {operator}{receiver}::$items[0];");
            let stmts = parse_source(&source);
            assert_eq!(stmts.len(), 1, "{source}");
            let kind = match &stmts[0].kind {
                StmtKind::Synthetic(statements) => &statements.last().unwrap().kind,
                kind => kind,
            };
            assert!(matches!(kind, StmtKind::StaticPropertyArrayAssign { .. }),
                "{source}: {kind:?}");
            let StmtKind::StaticPropertyArrayAssign { value, .. } = kind else { unreachable!() };
            let ExprKind::Assignment { value, prelude, .. } = &value.kind else {
                panic!("{source}: incdec must not become numeric compound arithmetic");
            };
            assert_eq!(prelude.len(), 1, "{source}: read the element once");
            assert!(matches!(&value.kind, ExprKind::PreIncrement(_) if operator == "++")
                || matches!(&value.kind, ExprKind::PreDecrement(_) if operator == "--"),
                "{source}: share ordinary PHP incdec semantics");
        }
    }
}

/// Parses `Counter::$count` inside an Echo statement and verifies the AST
/// produces a `StaticPropertyAccess` node with `StaticReceiver::Named("Counter")`
/// and property name `"count"`.
#[test]
fn test_parse_static_property_access() {
    let stmts = parse_source("<?php echo Counter::$count;");
    match &stmts[0].kind {
        StmtKind::Echo(expr) => match &expr.kind {
            ExprKind::StaticPropertyAccess { receiver, property } => {
                assert_eq!(receiver, &StaticReceiver::Named("Counter".into()));
                assert_eq!(property, "count");
            }
            _ => panic!("Expected StaticPropertyAccess"),
        },
        _ => panic!("Expected Echo"),
    }
}

/// Parses `self::$count = 2` and verifies the AST produces a
/// `StaticPropertyAssign` node with `StaticReceiver::Self_`, property `"count"`,
/// and an `IntLiteral(2)` value.
#[test]
fn test_parse_static_property_assignment() {
    let stmts = parse_source("<?php self::$count = 2;");
    match &stmts[0].kind {
        StmtKind::StaticPropertyAssign {
            receiver,
            property,
            value,
        } => {
            assert_eq!(receiver, &StaticReceiver::Self_);
            assert_eq!(property, "count");
            assert!(matches!(value.kind, ExprKind::IntLiteral(2)));
        }
        _ => panic!("Expected StaticPropertyAssign"),
    }
}

/// Compound assignment saves the RHS before reading and updating the same static property.
#[test]
fn test_parse_static_property_compound_assignment() {
    let stmts = parse_source("<?php Counter::$count += 2;");
    let StmtKind::Synthetic(steps) = &stmts[0].kind else {
        panic!("Expected RHS-first synthetic compound assignment, got {:?}", stmts[0].kind);
    };
    assert_eq!(steps.len(), 2);
    let StmtKind::Assign { name: rhs_name, value: rhs } = &steps[0].kind else {
        panic!("Expected saved RHS, got {:?}", steps[0].kind);
    };
    assert!(matches!(rhs.kind, ExprKind::IntLiteral(2)));
    match &steps[1].kind {
        StmtKind::StaticPropertyAssign {
            receiver,
            property,
            value,
        } => {
            assert_eq!(receiver, &StaticReceiver::Named("Counter".into()));
            assert_eq!(property, "count");
            match &value.kind {
                ExprKind::BinaryOp { left, op, right } => {
                    assert_eq!(op, &BinOp::Add);
                    assert!(matches!(&right.kind, ExprKind::Variable(name) if name == rhs_name));
                    match &left.kind {
                        ExprKind::StaticPropertyAccess { receiver, property } => {
                            assert_eq!(receiver, &StaticReceiver::Named("Counter".into()));
                            assert_eq!(property, "count");
                        }
                        other => panic!("Expected StaticPropertyAccess lhs, got {:?}", other),
                    }
                }
                other => panic!("Expected BinaryOp value, got {:?}", other),
            }
        }
        other => panic!("Expected StaticPropertyAssign, got {:?}", other),
    }
}

/// An effectful RHS appears only in the first step, never inside the static-property read.
#[test]
fn test_parse_static_property_compound_assignment_saves_effectful_rhs_once() {
    let stmts = parse_source("<?php self::$count += nextValue();");
    let StmtKind::Synthetic(steps) = &stmts[0].kind else {
        panic!("Expected synthetic compound assignment");
    };
    assert_eq!(steps.len(), 2);
    let StmtKind::Assign { name: rhs_name, value: rhs } = &steps[0].kind else {
        panic!("Expected saved RHS call");
    };
    assert!(matches!(rhs.kind, ExprKind::FunctionCall { .. }));
    let StmtKind::StaticPropertyAssign { receiver, property, value } = &steps[1].kind else {
        panic!("Expected static-property update");
    };
    assert_eq!(receiver, &StaticReceiver::Self_);
    assert_eq!(property, "count");
    let ExprKind::BinaryOp { left, op, right } = &value.kind else {
        panic!("Expected compound binary operation");
    };
    assert_eq!(op, &BinOp::Add);
    assert!(matches!(&left.kind, ExprKind::StaticPropertyAccess { receiver: StaticReceiver::Self_, property } if property == "count"));
    assert!(matches!(&right.kind, ExprKind::Variable(name) if name == rhs_name));
}

/// Parses `Counter::$items[] = 2` and verifies the AST produces a
/// `StaticPropertyArrayPush` node with `StaticReceiver::Named("Counter")`,
/// property `"items"`, and an `IntLiteral(2)` value.
#[test]
fn test_parse_static_property_array_push() {
    let stmts = parse_source("<?php Counter::$items[] = 2;");
    match &stmts[0].kind {
        StmtKind::StaticPropertyArrayPush {
            receiver,
            property,
            value,
        } => {
            assert_eq!(receiver, &StaticReceiver::Named("Counter".into()));
            assert_eq!(property, "items");
            assert!(matches!(value.kind, ExprKind::IntLiteral(2)));
        }
        other => panic!("Expected StaticPropertyArrayPush, got {:?}", other),
    }
}

/// Parses `Counter::$items[1] = 3` and verifies the AST produces a
/// `StaticPropertyArrayAssign` node with `StaticReceiver::Named("Counter")`,
/// property `"items"`, index `IntLiteral(1)`, and value `IntLiteral(3)`.
#[test]
fn test_parse_static_property_array_assign() {
    let stmts = parse_source("<?php Counter::$items[1] = 3;");
    match &stmts[0].kind {
        StmtKind::StaticPropertyArrayAssign {
            receiver,
            property,
            index,
            value,
        } => {
            assert_eq!(receiver, &StaticReceiver::Named("Counter".into()));
            assert_eq!(property, "items");
            assert!(matches!(index.kind, ExprKind::IntLiteral(1)));
            assert!(matches!(value.kind, ExprKind::IntLiteral(3)));
        }
        other => panic!("Expected StaticPropertyArrayAssign, got {:?}", other),
    }
}

/// Parses `Counter::$items[1] ??= 3` and verifies the AST produces a
/// `StaticPropertyArrayAssign` node with `StaticReceiver::Named("Counter")`,
/// property `"items"`, index `IntLiteral(1)`, and a `NullCoalesce` value. The
/// `NullCoalesce` node's `default` is `IntLiteral(3)` and its `value` is an
/// `ArrayAccess` with index `IntLiteral(1)` on a `StaticPropertyAccess`, ensuring
/// null-coalescing array-assign compound form parses correctly.
#[test]
fn test_parse_static_property_array_compound_assignment() {
    let stmts = parse_source("<?php Counter::$items[1] ??= 3;");
    match &stmts[0].kind {
        StmtKind::StaticPropertyArrayAssign {
            receiver,
            property,
            index,
            value,
        } => {
            assert_eq!(receiver, &StaticReceiver::Named("Counter".into()));
            assert_eq!(property, "items");
            assert!(matches!(index.kind, ExprKind::IntLiteral(1)));
            match &value.kind {
                ExprKind::NullCoalesce { value, default } => {
                    assert!(matches!(default.kind, ExprKind::IntLiteral(3)));
                    match &value.kind {
                        ExprKind::ArrayAccess { array, index } => {
                            assert!(matches!(index.kind, ExprKind::IntLiteral(1)));
                            assert!(matches!(array.kind, ExprKind::StaticPropertyAccess { .. }));
                        }
                        other => panic!("Expected ArrayAccess lhs, got {:?}", other),
                    }
                }
                other => panic!("Expected NullCoalesce value, got {:?}", other),
            }
        }
        other => panic!("Expected StaticPropertyArrayAssign, got {:?}", other),
    }
}

/// Parses `class Counter { public static int $count = 1; }` and verifies the
/// class declaration's first property has name `"count"`, `Visibility::Public`,
/// `is_static` set to true, a present `type_expr`, and a present `default` value.
#[test]
fn test_parse_static_property_declaration() {
    let stmts = parse_source("<?php class Counter { public static int $count = 1; }");
    match &stmts[0].kind {
        StmtKind::ClassDecl { properties, .. } => {
            assert_eq!(properties.len(), 1);
            assert_eq!(properties[0].name, "count");
            assert_eq!(properties[0].visibility, Visibility::Public);
            assert!(properties[0].is_static);
            assert!(properties[0].type_expr.is_some());
            assert!(properties[0].default.is_some());
        }
        _ => panic!("Expected ClassDecl"),
    }
}
