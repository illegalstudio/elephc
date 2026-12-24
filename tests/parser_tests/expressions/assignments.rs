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

/// Chained property reference assignment: `$a->x = $a->y = &$z;` parses the inner
/// `= &` as a reference assignment expression, not a bitwise AND.
#[test]
fn test_parse_chained_property_reference_assignment() {
    let stmts = parse_source("<?php $this->defaultChunkSize = $this->chunkSize = &$chunkSize;");
    let StmtKind::PropertyAssign { value, .. } = &stmts[0].kind else {
        panic!("expected PropertyAssign, got {:?}", stmts[0].kind);
    };
    // The outer value is the inner assignment expression.
    let ExprKind::Assignment { value: inner_value, .. } = &value.kind else {
        panic!("expected inner Assignment expression, got {:?}", value.kind);
    };
    // The inner assignment's value is a Reference wrapping the source variable.
    assert!(
        matches!(&inner_value.kind, ExprKind::Reference(inner)
            if matches!(&inner.kind, ExprKind::Variable(name) if name == "chunkSize")),
        "expected Reference(Variable(chunkSize)), got {:?}",
        inner_value.kind
    );
}

/// Chained plain-variable reference assignment: `$a = $b = &$c;` parses the inner
/// `= &` as a reference assignment expression.
#[test]
fn test_parse_chained_variable_reference_assignment() {
    let stmts = parse_source("<?php $a = $b = &$c;");
    let StmtKind::Assign { name, value } = &stmts[0].kind else {
        panic!("expected Assign, got {:?}", stmts[0].kind);
    };
    assert_eq!(name, "a");
    let ExprKind::Assignment { value: inner_value, .. } = &value.kind else {
        panic!("expected inner Assignment expression, got {:?}", value.kind);
    };
    assert!(
        matches!(&inner_value.kind, ExprKind::Reference(inner)
            if matches!(&inner.kind, ExprKind::Variable(name) if name == "c")),
        "expected Reference(Variable(c)), got {:?}",
        inner_value.kind
    );
}

/// Array-element reference assignment as the inner expression of a chained assignment.
#[test]
fn test_parse_chained_array_element_reference_assignment() {
    let stmts = parse_source("<?php $x = $arr['k'] = &$v;");
    let StmtKind::Assign { value, .. } = &stmts[0].kind else {
        panic!("expected Assign, got {:?}", stmts[0].kind);
    };
    let ExprKind::Assignment { value: inner_value, .. } = &value.kind else {
        panic!("expected inner Assignment expression, got {:?}", value.kind);
    };
    assert!(
        matches!(&inner_value.kind, ExprKind::Reference(inner)
            if matches!(&inner.kind, ExprKind::Variable(name) if name == "v")),
        "expected Reference(Variable(v)), got {:?}",
        inner_value.kind
    );
}

/// Nested array-element reference assignment desugars into a Synthetic group: one hidden
/// `RefAssign` alias per intermediate dimension, then the leaf rebind through the existing
/// plain-element reference writer (`ArrayAssign` carrying a `Reference` value).
#[test]
fn test_parse_nested_array_element_reference_assignment() {
    let stmts = parse_source("<?php $a['x']['y'] = &$v;");
    let StmtKind::Synthetic(group) = &stmts[0].kind else {
        panic!("expected Synthetic, got {:?}", stmts[0].kind);
    };
    assert_eq!(group.len(), 2, "expected alias bind + leaf rebind");
    let StmtKind::RefAssign { target, source } = &group[0].kind else {
        panic!("expected RefAssign alias bind, got {:?}", group[0].kind);
    };
    assert!(elephc::names::is_generated_local_name(target));
    assert!(
        matches!(&source.kind, ExprKind::ArrayAccess { array, index }
            if matches!(&array.kind, ExprKind::Variable(name) if name == "a")
                && matches!(&index.kind, ExprKind::StringLiteral(key) if key == "x")),
        "expected alias source $a['x'], got {:?}",
        source.kind
    );
    let StmtKind::ArrayAssign { array, index, value } = &group[1].kind else {
        panic!("expected ArrayAssign leaf rebind, got {:?}", group[1].kind);
    };
    assert_eq!(array, target, "leaf write must go through the alias temp");
    assert!(matches!(&index.kind, ExprKind::StringLiteral(key) if key == "y"));
    assert!(
        matches!(&value.kind, ExprKind::Reference(inner)
            if matches!(&inner.kind, ExprKind::Variable(name) if name == "v")),
        "expected Reference($v) leaf value, got {:?}",
        value.kind
    );
}

/// A three-dimension chain walks through two alias temps before the leaf rebind.
#[test]
fn test_parse_deep_nested_array_element_reference_assignment() {
    let stmts = parse_source("<?php $a['x']['y']['z'] = &$v;");
    let StmtKind::Synthetic(group) = &stmts[0].kind else {
        panic!("expected Synthetic, got {:?}", stmts[0].kind);
    };
    assert_eq!(group.len(), 3, "expected two alias binds + leaf rebind");
    let StmtKind::RefAssign { target: first, source: first_source } = &group[0].kind else {
        panic!("expected first RefAssign, got {:?}", group[0].kind);
    };
    assert!(
        matches!(&first_source.kind, ExprKind::ArrayAccess { array, .. }
            if matches!(&array.kind, ExprKind::Variable(name) if name == "a"))
    );
    let StmtKind::RefAssign { target: second, source: second_source } = &group[1].kind else {
        panic!("expected second RefAssign, got {:?}", group[1].kind);
    };
    assert!(
        matches!(&second_source.kind, ExprKind::ArrayAccess { array, index }
            if matches!(&array.kind, ExprKind::Variable(name) if name == first)
                && matches!(&index.kind, ExprKind::StringLiteral(key) if key == "y")),
        "second alias must bind through the first, got {:?}",
        second_source.kind
    );
    let StmtKind::ArrayAssign { array, index, value } = &group[2].kind else {
        panic!("expected ArrayAssign leaf rebind, got {:?}", group[2].kind);
    };
    assert_eq!(array, second);
    assert!(matches!(&index.kind, ExprKind::StringLiteral(key) if key == "z"));
    assert!(matches!(&value.kind, ExprKind::Reference(_)));
}

/// Dynamic concatenated keys (the Symfony VarDumper Caster shape) keep their expressions
/// intact in the desugared group, evaluated left to right ahead of the source.
#[test]
fn test_parse_nested_reference_assignment_with_dynamic_keys() {
    let stmts = parse_source("<?php $a[$prefix.'use']['$'.$k] = &$v;");
    let StmtKind::Synthetic(group) = &stmts[0].kind else {
        panic!("expected Synthetic, got {:?}", stmts[0].kind);
    };
    assert_eq!(group.len(), 2);
    let StmtKind::RefAssign { source, .. } = &group[0].kind else {
        panic!("expected RefAssign alias bind, got {:?}", group[0].kind);
    };
    assert!(
        matches!(&source.kind, ExprKind::ArrayAccess { index, .. }
            if matches!(&index.kind, ExprKind::BinaryOp { op: BinOp::Concat, .. })),
        "outer key must keep its concatenation, got {:?}",
        source.kind
    );
    let StmtKind::ArrayAssign { index, value, .. } = &group[1].kind else {
        panic!("expected ArrayAssign leaf rebind, got {:?}", group[1].kind);
    };
    assert!(
        matches!(&index.kind, ExprKind::BinaryOp { op: BinOp::Concat, .. }),
        "leaf key must keep its concatenation, got {:?}",
        index.kind
    );
    assert!(matches!(&value.kind, ExprKind::Reference(_)));
}

/// `self::$prop = &$this->other` parses to a StaticPropertyAssign whose value is a
/// Reference wrapping a PropertyAccess, not just a bare Variable.
#[test]
fn test_parse_static_property_reference_assignment_from_property_access() {
    let stmts = parse_source("<?php class C { public static mixed $a; public mixed $b; function f() { self::$a = &$this->b; } }");
    let StmtKind::ClassDecl { methods, .. } = &stmts[0].kind else {
        panic!("expected ClassDecl, got {:?}", stmts[0].kind);
    };
    let method = methods.iter().find(|m| m.name == "f").expect("method f not found");
    let StmtKind::StaticPropertyAssign { receiver, property, value } = &method.body[0].kind else {
        panic!("expected StaticPropertyAssign, got {:?}", method.body[0].kind);
    };
    assert!(matches!(receiver, StaticReceiver::Self_));
    assert_eq!(property, "a");
    let ExprKind::Reference(source) = &value.kind else {
        panic!("expected Reference value, got {:?}", value.kind);
    };
    assert!(
        matches!(&source.kind, ExprKind::PropertyAccess { property: p, .. } if p == "b"),
        "expected PropertyAccess source, got {:?}",
        source.kind
    );
}
