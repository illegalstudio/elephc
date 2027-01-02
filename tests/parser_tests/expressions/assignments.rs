//! Purpose:
//! Integration or regression tests for parser AST coverage of assignment expressions, including compound assignment missing ops parse, array compound assignment, and effectful array compound assignment uses synthetic temporary.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP snippets are parsed and assertions inspect AST shape, precedence, or expected parse failures.

use super::*;

/// Quoted property append names retain their complete spelling, including namespace colons.
#[test]
fn test_parse_quoted_property_append_names() {
    let statements = parse_source("<?php $xml->{'p:q'}[] = 'second';");
    assert!(matches!(&statements[0].kind, StmtKind::PropertyArrayPush { property, .. } if property == "p:q"));
    let statements = parse_source("<?php echo ($xml->{'p:q'}[] = 'second');");
    assert!(matches!(&statements[0].kind, StmtKind::Echo(_)));
}

/// A property suffix extends the increment target and lowers the known fresh-null Error.
#[test]
fn test_append_followup_prefix_property_target() {
    let statements = parse_source("<?php ++$items[]->x;");
    assert!(matches!(&statements[0].kind, StmtKind::ExprStmt(Expr { kind: ExprKind::Throw(_), .. })));
}

/// Empty dimensions remain write-only targets until the assignment or update is known.
#[test]
fn test_append_review_write_contexts_parse() {
    for source in [
        "<?php echo ($items[] = 2);",
        "<?php echo ($items[] += 2);",
        "<?php $items[]['k'] = 'x';",
        "<?php $items[][] = 1;",
        "<?php $items[]++;",
        "<?php $items[]['k'] .= 'x';",
        "<?php $box->items[] += 2;",
        "<?php Box::$items[] += 2;",
        "<?php ++$items[];",
        "<?php echo ++$items[]['k'];",
        "<?php ++$box->items[];",
        "<?php ++Box::$items[];",
        "<?php $items[0][] += 5;",
        "<?php $items[0][]['k'] = 'v';",
        "<?php $items[]->x = 1;",
        "<?php $items[]->x++;",
        "<?php ++$items[]->x->y;",
        "<?php $items[]->{name()}->y = rhs();",
    ] {
        assert_eq!(parse_source(source).len(), 1, "{source}");
    }
}

/// The parser records an arrow's append receiver even though its write is in a prelude.
#[test]
fn test_append_review_arrow_captures_receiver() {
    let statements = parse_source("<?php $append = fn() => ($items[] += 2);");
    let StmtKind::Assign { value, .. } = &statements[0].kind else { panic!("expected assignment") };
    let ExprKind::Closure { captures, .. } = &value.kind else { panic!("expected arrow") };
    assert_eq!(captures, &vec!["items".to_string()]);
}

/// Static object writes capture even replayable RHS reads after computed dimensions.
#[test]
fn test_parse_static_receiver_third_review_replayable_rhs_capture() {
    for receiver in ["Holder", "self", "parent", "static"] {
        for tail in ["->v", "->$name", "->items[0]", "->items[pickKey()]",
            "->items[0]->v", "->items[pickKey()]->v", "->child->items[pickKey()]->v",
            "[0]->v", "[pickKey()]->$name"] {
            let source = format!("<?php {receiver}::$object{tail} = $box->value;");
            let statements = parse_source(&source);
            let StmtKind::ExprStmt(expression) = &statements[0].kind else { panic!("{source}"); };
            let ExprKind::Assignment { value, result_target, prelude, .. } = &expression.kind
                else { panic!("{source}"); };
            let StmtKind::Assign { name, value: captured } = &prelude.last()
                .expect("capture the RHS once").kind else { panic!("{source}: {prelude:?}"); };
            assert!(matches!(&captured.kind, ExprKind::PropertyAccess { property, .. }
                if property == "value"), "{source}: {prelude:?}");
            assert!(matches!(&value.kind, ExprKind::Variable(variable) if variable == name));
            assert_eq!(result_target.as_deref(), Some(value.as_ref()));
            if tail.contains("pickKey") {
                assert!(matches!(&prelude[0].kind, StmtKind::Assign { value, .. }
                    if matches!(&value.kind, ExprKind::FunctionCall { name, .. } if name == "pickKey")),
                    "{source}: dimensions must precede the RHS");
            }
        }
    }
}

/// Runtime-name statements use the captured expression plan rather than replaying their RHS.
#[test]
fn test_parse_static_receiver_followup_dynamic_capture() {
    for source in ["<?php $object->$name = (print 'rhs');", "<?php $object->$name ??= value();"] {
        let statements = parse_source(source);
        let StmtKind::ExprStmt(expression) = &statements[0].kind else { panic!("{source}"); };
        let ExprKind::Assignment { result_target, prelude, conditional_value_temp, .. } = &expression.kind
            else { panic!("{source}"); };
        assert!(result_target.is_some(), "{source}: preserve the expression result plan");
        if source.contains("??=") {
            assert!(conditional_value_temp.is_some(), "{source}: lazy RHS");
        } else {
            assert!(prelude.iter().any(|statement|
                matches!(statement.kind, StmtKind::Assign { .. })), "{source}: capture effectful RHS once");
        }
    }
}

/// Appends settle their RHS before traversing a static receiver, including nested buckets.
#[test]
fn test_parse_static_receiver_review_append_preludes() {
    for receiver in ["Holder", "self", "parent", "static"] {
        for tail in ["->items[0][]", "->child->items[]"] {
            let source = format!("<?php {receiver}::$object{tail} = replace();");
            let statements = parse_source(&source);
            let StmtKind::Synthetic(body) = &statements[0].kind else { panic!("{source}"); };
            assert!(matches!(&body[0].kind, StmtKind::Assign { value, .. }
                if matches!(&value.kind, ExprKind::FunctionCall { name, .. } if name == "replace")),
                "{source}: the RHS must precede receiver traversal: {body:?}");
        }
    }
}

/// A computed runtime-name append captures only the name before settling the RHS.
#[test]
fn test_parse_static_receiver_dynamic_append_prelude_order() {
    let source = "<?php Holder::$object->{name()}[0][] = replace();";
    let statements = parse_source(source);
    let StmtKind::Synthetic(body) = &statements[0].kind else { panic!("{source}"); };
    assert!(matches!(&body[0].kind, StmtKind::Assign { value, .. }
        if matches!(&value.kind, ExprKind::FunctionCall { name, .. } if name == "name")),
        "{source}: the computed name must precede the RHS: {body:?}");
    assert!(matches!(&body[1].kind, StmtKind::Assign { value, .. }
        if matches!(&value.kind, ExprKind::FunctionCall { name, .. } if name == "replace")),
        "{source}: the RHS must precede receiver traversal: {body:?}");
    assert!(matches!(&body[2].kind, StmtKind::Assign { value, .. }
        if matches!(&value.kind, ExprKind::ArrayAccess { .. })),
        "{source}: the receiver traversal must follow the RHS: {body:?}");
}

/// Named and lexical static properties remain receivers after a following object postfix.
#[test]
fn test_parse_static_property_object_receiver_assignments() {
    for receiver in ["Holder", "self", "parent", "static"] {
        for tail in ["->v = 9;", "->v += 2;", "->method();"] {
            let source = format!("<?php {receiver}::$object{tail}");
            assert_eq!(parse_source(&source).len(), 1, "source: {source}");
        }
        let source = format!("<?php echo {receiver}::$object->v;");
        assert_eq!(parse_source(&source).len(), 1, "source: {source}");
    }
}

/// Static object indexed writes retain the instance-property target in expression lowering.
#[test]
fn test_parse_static_property_object_receiver_indexed_writes() {
    for receiver in ["Holder", "self", "parent", "static"] {
        for tail in ["->items[0] = 9;", "->items[1] += 3;"] {
            let source = format!("<?php {receiver}::$object{tail}");
            let statements = parse_source(&source);
            let StmtKind::ExprStmt(expression) = &statements[0].kind else { panic!("{source}") };
            let ExprKind::Assignment { target, .. } = &expression.kind else { panic!("{source}") };
            assert!(matches!(&target.kind, ExprKind::ArrayAccess { array, .. }
                if matches!(&array.kind, ExprKind::PropertyAccess { property, .. }
                    if property == "items")), "{source}: {:?}", statements[0]);
        }
    }
}

/// Scoped prefix updates use the expression path that shares one property receiver.
#[test]
fn test_parse_static_property_object_receiver_prefix_statements() {
    for receiver in ["Holder", "self", "parent", "static"] {
        for operator in ["++", "--"] {
            for tail in ["->v", "->child->v"] {
                let source = format!("<?php {operator}{receiver}::$object{tail};");
                let statements = parse_source(&source);
                let StmtKind::ExprStmt(expression) = &statements[0].kind else { panic!("{source}"); };
                let ExprKind::Assignment { target, value, prelude, .. } = &expression.kind
                    else { panic!("{source}"); };
                assert!(matches!(&target.kind, ExprKind::PropertyAccess { property, .. }
                    if property == "v"), "{source}: {:?}", statements[0]);
                let ExprKind::Variable(result) = &value.kind else { panic!("{source}"); };
                assert!(prelude.iter().any(|stmt| matches!(&stmt.kind,
                    StmtKind::Assign { name, value: Expr { kind: ExprKind::BinaryOp { left, .. }, .. } }
                        if name == result && left.as_ref() == target.as_ref())), "{source}");
            }
        }
    }
}

/// Verifies that compound assignment operators `**=`, `&=`, `|=`, `^=`, `<<=`, `>>=`
/// parse correctly as `Assign` nodes where the value is a `BinaryOp` on the variable.
/// Each case checks the operator, lhs variable, and rhs integer literal match the expected AST shape.
#[test]
fn test_compound_assignment_missing_ops_parse() {
    let cases = [
        ("<?php $x **= 3;", BinOp::Pow),
        ("<?php $x &= 3;", BinOp::BitAnd),
        ("<?php $x |= 3;", BinOp::BitOr),
        ("<?php $x ^= 3;", BinOp::BitXor),
        ("<?php $x <<= 3;", BinOp::ShiftLeft),
        ("<?php $x >>= 3;", BinOp::ShiftRight),
    ];

    for (src, expected_op) in cases {
        let stmts = parse_source(src);
        match &stmts[0].kind {
            StmtKind::Assign { name, value } => {
                assert_eq!(name, "x");
                match &value.kind {
                    ExprKind::BinaryOp { left, op, right } => {
                        assert_eq!(left.kind, ExprKind::Variable("x".into()));
                        assert_eq!(op, &expected_op);
                        assert_eq!(right.kind, ExprKind::IntLiteral(3));
                    }
                    other => panic!("expected BinaryOp, got {:?}", other),
                }
            }
            other => panic!("expected Assign, got {:?}", other),
        }
    }
}

/// Verifies that direct reference assignment parses as a `RefAssign` statement.
#[test]
fn test_parse_reference_assignment() {
    let stmts = parse_source("<?php $b =& $a;");
    match &stmts[0].kind {
        StmtKind::RefAssign { target, source } => {
            assert_eq!(target, "b");
            assert!(matches!(&source.kind, ExprKind::Variable(name) if name == "a"));
        }
        other => panic!("expected RefAssign, got {:?}", other),
    }
}

/// Static properties remain legal alias sources.
#[test]
fn test_parse_property_reference_assignment_sources() {
    let statements = parse_source("<?php $alias =& Holder::$items;");
    let StmtKind::RefAssign { source, .. } = &statements[0].kind else {
        panic!("expected RefAssign for static property source")
    };
    assert!(matches!(source.kind, ExprKind::StaticPropertyAccess { .. }));
}

/// Verifies that `<?php $items[0] += 3;` parses to an `ArrayAssign` (not a generic `Assign`).
/// Compound assignment on an array element must produce the correct AST shape.
#[test]
fn test_parse_array_compound_assignment() {
    let stmts = parse_source("<?php $items[0] += 3;");
    match &stmts[0].kind {
        StmtKind::ArrayAssign {
            array,
            index,
            value,
        } => {
            assert_eq!(array, "items");
            assert!(matches!(index.kind, ExprKind::IntLiteral(0)));
            match &value.kind {
                ExprKind::BinaryOp { left, op, right } => {
                    assert_eq!(op, &BinOp::Add);
                    assert!(matches!(right.kind, ExprKind::IntLiteral(3)));
                    match &left.kind {
                        ExprKind::ArrayAccess { array, index } => {
                            assert!(matches!(array.kind, ExprKind::Variable(ref name) if name == "items"));
                            assert!(matches!(index.kind, ExprKind::IntLiteral(0)));
                        }
                        other => panic!("Expected ArrayAccess lhs, got {:?}", other),
                    }
                }
                other => panic!("Expected BinaryOp value, got {:?}", other),
            }
        }
        other => panic!("Expected ArrayAssign, got {:?}", other),
    }
}

/// Array-element post-increment reads once and applies PHP incdec, not numeric addition.
#[test]
fn test_parse_array_element_post_increment_assignment() {
    let stmts = parse_source("<?php $items[0]++;");
    match &stmts[0].kind {
        StmtKind::ArrayAssign {
            array,
            index,
            value,
        } => {
            assert_eq!(array, "items");
            assert!(matches!(index.kind, ExprKind::IntLiteral(0)));
            match &value.kind {
                ExprKind::Assignment { target, value, prelude, .. } => {
                    let ExprKind::PreIncrement(old_name) = &value.kind else {
                        panic!("Expected PHP pre-increment, got {:?}", value.kind);
                    };
                    assert!(matches!(&target.kind, ExprKind::Variable(name) if name != old_name));
                    assert_eq!(prelude.len(), 1);
                    let StmtKind::Assign { name, value } = &prelude[0].kind else {
                        panic!("Expected captured array element, got {:?}", prelude[0].kind);
                    };
                    assert_eq!(name, old_name);
                    match &value.kind {
                        ExprKind::ArrayAccess { array, index } => {
                            assert!(matches!(array.kind, ExprKind::Variable(ref name) if name == "items"));
                            assert!(matches!(index.kind, ExprKind::IntLiteral(0)));
                        }
                        other => panic!("Expected ArrayAccess lhs, got {:?}", other),
                    }
                }
                other => panic!("Expected captured incdec value, got {:?}", other),
            }
        }
        other => panic!("Expected ArrayAssign, got {:?}", other),
    }
}

/// Verifies that `<?php $items[idx()] += 3;` lowers to a `Synthetic` stmt containing
/// a temporary assignment for `idx()` and a subsequent `ArrayAssign`.
/// This protects against registering the call effect directly on the ArrayAssign.
#[test]
fn test_parse_effectful_array_compound_assignment_uses_synthetic_temporary() {
    let stmts = parse_source("<?php $items[idx()] += 3;");
    match &stmts[0].kind {
        StmtKind::Synthetic(stmts) => {
            assert_eq!(stmts.len(), 2);
            assert!(matches!(stmts[0].kind, StmtKind::Assign { .. }));
            assert!(matches!(stmts[1].kind, StmtKind::ArrayAssign { .. }));
        }
        other => panic!("Expected Synthetic lowering, got {:?}", other),
    }
}

/// Verifies that `<?php $data["a"][0]["b"] = "changed";` parses to a `NestedArrayAssign`
/// with the right-most key "b" as the index and the remainder as a nested `ArrayAccess` chain.
#[test]
fn test_parse_nested_array_assignment_target() {
    let stmts = parse_source("<?php $data[\"a\"][0][\"b\"] = \"changed\";");
    match &stmts[0].kind {
        StmtKind::NestedArrayAssign { target, value } => {
            assert!(matches!(value.kind, ExprKind::StringLiteral(ref text) if text == "changed"));
            match &target.kind {
                ExprKind::ArrayAccess { array, index } => {
                    assert!(matches!(index.kind, ExprKind::StringLiteral(ref key) if key == "b"));
                    assert!(matches!(array.kind, ExprKind::ArrayAccess { .. }));
                }
                other => panic!("Expected nested ArrayAccess target, got {:?}", other),
            }
        }
        other => panic!("Expected NestedArrayAssign, got {:?}", other),
    }
}

/// Verifies that nested append (`$items[0][] = 2`) lowers to a synthetic
/// read/append/write-back sequence instead of overwriting `$items[0]` directly.
#[test]
fn test_parse_nested_array_append_lowers_to_temp_push_writeback() {
    let stmts = parse_source("<?php $items[0][] = 2;");
    match &stmts[0].kind {
        StmtKind::Synthetic(stmts) => {
            assert_eq!(stmts.len(), 3);
            let temp = match &stmts[0].kind {
                StmtKind::Assign { name, value } => {
                    match &value.kind {
                        ExprKind::ArrayAccess { array, index } => {
                            assert!(matches!(array.kind, ExprKind::Variable(ref name) if name == "items"));
                            assert!(matches!(index.kind, ExprKind::IntLiteral(0)));
                        }
                        other => panic!("Expected temp read from ArrayAccess, got {:?}", other),
                    }
                    name.clone()
                }
                other => panic!("Expected temp Assign, got {:?}", other),
            };
            match &stmts[1].kind {
                StmtKind::ArrayPush { array, value } => {
                    assert_eq!(array, &temp);
                    assert!(matches!(value.kind, ExprKind::IntLiteral(2)));
                }
                other => panic!("Expected temp ArrayPush, got {:?}", other),
            }
            match &stmts[2].kind {
                StmtKind::ArrayAssign {
                    array,
                    index,
                    value,
                } => {
                    assert_eq!(array, "items");
                    assert!(matches!(index.kind, ExprKind::IntLiteral(0)));
                    assert!(matches!(value.kind, ExprKind::Variable(ref name) if name == &temp));
                }
                other => panic!("Expected write-back ArrayAssign, got {:?}", other),
            }
        }
        other => panic!("Expected Synthetic lowering, got {:?}", other),
    }
}

/// Verifies that `<?php ?int $value = null;` parses to a `TypedAssign` with a nullable `?int`
/// type expression and a null initializer.
#[test]
fn test_parse_nullable_typed_assign() {
    let stmts = parse_source("<?php ?int $value = null;");
    match &stmts[0].kind {
        StmtKind::TypedAssign {
            type_expr,
            name,
            value,
        } => {
            assert_eq!(name, "value");
            assert_eq!(type_expr, &TypeExpr::Nullable(Box::new(TypeExpr::Int)));
            assert_eq!(value.kind, ExprKind::Null);
        }
        other => panic!("Expected typed assign, got {:?}", other),
    }
}

/// Verifies that `<?php int|string $value = 1;` parses to a `TypedAssign` with a union type
/// expression `int|string` and an integer initializer.
#[test]
fn test_parse_union_typed_assign() {
    let stmts = parse_source("<?php int|string $value = 1;");
    match &stmts[0].kind {
        StmtKind::TypedAssign {
            type_expr,
            name,
            value,
        } => {
            assert_eq!(name, "value");
            assert_eq!(type_expr, &TypeExpr::Union(vec![TypeExpr::Int, TypeExpr::Str]));
            assert_eq!(value.kind, ExprKind::IntLiteral(1));
        }
        other => panic!("Expected typed assign, got {:?}", other),
    }
}

/// Verifies that an assignment used as the right operand of a comparison binds tighter
/// than the comparison, so `false !== $pos = strrpos($s, "/")` parses as
/// `false !== ($pos = strrpos($s, "/"))` rather than as an assignment to the comparison.
#[test]
fn test_assignment_as_right_operand_of_comparison() {
    let stmts = parse_source("<?php if (false !== $pos = strrpos($s, \"/\")) { echo $pos; }");
    let condition = match &stmts[0].kind {
        StmtKind::If { condition, .. } => condition,
        other => panic!("expected If, got {:?}", other),
    };
    match &condition.kind {
        ExprKind::BinaryOp { left, op, right } => {
            assert_eq!(op, &BinOp::StrictNotEq);
            assert_eq!(left.kind, ExprKind::BoolLiteral(false));
            assert!(
                matches!(&right.kind, ExprKind::Assignment { .. }),
                "expected the comparison's right operand to be an assignment, got {:?}",
                right.kind
            );
        }
        other => panic!("expected BinaryOp, got {:?}", other),
    }
}

/// Verifies that an assignment as the right operand of an arithmetic operator binds tighter
/// than that operator, so `$x = 1 + $y = 2;` parses as `$x = 1 + ($y = 2)`.
#[test]
fn test_assignment_as_right_operand_of_arithmetic() {
    let stmts = parse_source("<?php $x = 1 + $y = 2;");
    match &stmts[0].kind {
        StmtKind::Assign { name, value } => {
            assert_eq!(name, "x");
            match &value.kind {
                ExprKind::BinaryOp { left, op, right } => {
                    assert_eq!(op, &BinOp::Add);
                    assert_eq!(left.kind, ExprKind::IntLiteral(1));
                    assert!(
                        matches!(&right.kind, ExprKind::Assignment { .. }),
                        "expected an assignment on the right of `+`, got {:?}",
                        right.kind
                    );
                }
                other => panic!("expected BinaryOp, got {:?}", other),
            }
        }
        other => panic!("expected Assign, got {:?}", other),
    }
}

/// Verifies that a non-variable left-hand side is still rejected, so relaxing precedence
/// for assignment does not admit assignments to arbitrary expressions.
#[test]
fn test_assignment_to_non_variable_still_rejected() {
    assert!(parse_fails("<?php $x = (1 + 2) = 3;"));
    assert!(parse_fails("<?php $x = foo() = 3;"));
}

/// A reference append statement desugars to a null push, a key capture, and an element
/// reference bind (`ArrayAssign` with a `Reference` value) inside a synthetic group.
#[test]
fn test_parse_reference_append_statement_shape() {
    let statements = parse_source("<?php $array[] = &$value;");
    let StmtKind::Synthetic(body) = &statements[0].kind else {
        panic!("expected Synthetic, got {:?}", statements[0].kind)
    };
    assert_eq!(body.len(), 3, "{body:?}");
    assert!(matches!(&body[0].kind, StmtKind::ArrayPush { array, value }
        if array == "array" && matches!(value.kind, ExprKind::Null)));
    assert!(matches!(&body[1].kind, StmtKind::Assign { value, .. }
        if matches!(&value.kind, ExprKind::FunctionCall { name, .. } if name.as_str() == "intval")));
    let StmtKind::ArrayAssign { array, value, .. } = &body[2].kind else {
        panic!("expected ArrayAssign, got {:?}", body[2].kind)
    };
    assert_eq!(array, "array");
    assert!(matches!(&value.kind, ExprKind::Reference(inner)
        if matches!(&inner.kind, ExprKind::Variable(name) if name == "value")), "{value:?}");
}

/// A reference append in expression position keeps its result temp and carries the same
/// desugar in its prelude, so `($a[] = &$b)` still evaluates to the referenced value.
#[test]
fn test_parse_reference_append_expression_prelude() {
    let statements = parse_source("<?php $x = ($a[] = &$b);");
    let StmtKind::Assign { name, value } = &statements[0].kind else {
        panic!("expected Assign, got {:?}", statements[0].kind)
    };
    assert_eq!(name, "x");
    let ExprKind::Assignment { target, value: assigned, prelude, .. } = &value.kind else {
        panic!("expected Assignment expr, got {:?}", value.kind)
    };
    assert!(matches!(&target.kind, ExprKind::Variable(_)));
    assert!(matches!(&assigned.kind, ExprKind::Variable(_)));
    assert!(prelude.iter().any(|stmt| matches!(&stmt.kind, StmtKind::ArrayPush { .. })));
    assert!(prelude.iter().any(|stmt| matches!(&stmt.kind, StmtKind::ArrayAssign { value, .. }
        if matches!(&value.kind, ExprKind::Reference(_)))));
    // The expression result reads the source local after the bind.
    let StmtKind::Assign { value: result_read, .. } = &prelude.last().unwrap().kind else {
        panic!("expected result read, got {:?}", prelude.last().unwrap().kind)
    };
    assert!(matches!(&result_read.kind, ExprKind::Variable(name) if name == "b"));
}

/// A reference append with further dimensions aliases each intermediate element through a
/// generated local before binding the leaf. The nested form parses through the expression path,
/// so the desugar lives in the assignment's prelude.
#[test]
fn test_parse_reference_append_nested_dimensions() {
    let statements = parse_source("<?php $e[][0] = &$f;");
    let StmtKind::ExprStmt(expression) = &statements[0].kind else {
        panic!("expected ExprStmt, got {:?}", statements[0].kind)
    };
    let ExprKind::Assignment { prelude, .. } = &expression.kind else {
        panic!("expected Assignment expr, got {:?}", expression.kind)
    };
    assert!(matches!(&prelude[0].kind, StmtKind::ArrayPush { .. }));
    // Key capture, then one alias per intermediate dimension, then the leaf reference bind.
    assert!(prelude.iter().any(|stmt| matches!(&stmt.kind, StmtKind::RefAssign { source, .. }
        if matches!(&source.kind, ExprKind::ArrayAccess { .. }))));
    let StmtKind::ArrayAssign { value, .. } = &prelude.iter().find(|stmt|
        matches!(&stmt.kind, StmtKind::ArrayAssign { .. })).unwrap().kind else {
        panic!("expected ArrayAssign in {prelude:?}")
    };
    assert!(matches!(&value.kind, ExprKind::Reference(inner)
        if matches!(&inner.kind, ExprKind::Variable(name) if name == "f")));
}

/// A property or static-property append base is aliased into a local first, so the element
/// writer always rebinds plain local storage.
#[test]
fn test_parse_reference_append_property_and_static_bases() {
    let statements = parse_source("<?php $box->items[] = &$value;");
    let StmtKind::Synthetic(body) = &statements[0].kind else {
        panic!("expected Synthetic, got {:?}", statements[0].kind)
    };
    assert!(matches!(&body[0].kind, StmtKind::RefAssign { source, .. }
        if matches!(&source.kind, ExprKind::PropertyAccess { property, .. } if property == "items")));
    assert!(body.iter().any(|stmt| matches!(&stmt.kind, StmtKind::ArrayPush { .. })));

    let statements = parse_source("<?php Box::$items[] = &$value;");
    let StmtKind::Synthetic(body) = &statements[0].kind else {
        panic!("expected Synthetic, got {:?}", statements[0].kind)
    };
    assert!(matches!(&body[0].kind, StmtKind::RefAssign { source, .. }
        if matches!(&source.kind, ExprKind::StaticPropertyAccess { property, .. } if property == "items")));
}

/// Reference appends bind like a right-associative assignment: `$x = $a[] = &$b;` chains, and
/// the `&` source extends over higher-precedence operators (so `&$b . $c` is rejected as a
/// non-lvalue source), while a compound operator never takes a reference.
#[test]
fn test_parse_reference_append_precedence_and_rejections() {
    // Right-associative chain: parses.
    assert_eq!(parse_source("<?php $x = $a[] = &$b;").len(), 1);
    // The source is the whole following expression, so a concatenation is not an lvalue.
    assert!(parse_fails("<?php $a[] = &$b . $c;"));
    // Compound assignment never accepts a reference marker.
    assert!(parse_fails("<?php $a[] += &$b;"));
    assert!(parse_fails("<?php $a[] ??= &$b;"));
    // Non-lvalue reference sources are rejected in both statement and expression position.
    assert!(parse_fails("<?php $a[] = &1;"));
    assert!(parse_fails("<?php $x = ($a[] = &(1 + 2));"));
    // An append target that is not an aliasable base keeps a clear diagnostic.
    assert!(parse_fails("<?php $a = [[1]]; $a[0][0][] = &$v;"));
}
