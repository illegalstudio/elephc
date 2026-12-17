//! Purpose:
//! Integration or regression tests for parser AST coverage of expression operators, including arithmetic precedence, concat operator, and comparison lower than arithmetic.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP snippets are parsed and assertions inspect AST shape, precedence, or expected parse failures.

use super::*;

/// Unary plus binds below exponentiation and above multiplication, including object operands.
///
/// `+x` is built as `x * 1`, which is what php-src compiles it to: `0 + x` loses the sign of a
/// negative zero, and php -n 8.5.10 prints `float(-0)` for `$z = -0.0; var_dump(+$z);`.
#[test]
fn test_unary_plus_precedence() {
    let stmts = parse_source("<?php echo +$n ** 2 * 3;");
    let expected = Stmt::echo(Expr::binop(
        Expr::binop(
            Expr::binop(Expr::var("n"), BinOp::Pow, Expr::int_lit(2)),
            BinOp::Mul,
            Expr::int_lit(1),
        ),
        BinOp::Mul, Expr::int_lit(3),
    ));
    assert_eq!(stmts, vec![expected]);
    assert!(parse_fails("<?php echo +;"));
}

/// Verifies that a literal-led short-circuit expression is accepted as a statement.
#[test]
fn test_literal_led_short_circuit_assignment_statement() {
    let stmts = parse_source("<?php 0 > $value && $value += 0x40;");
    assert!(matches!(
        &stmts[0].kind,
        StmtKind::ExprStmt(Expr {
            kind: ExprKind::BinaryOp { op: BinOp::And, .. },
            ..
        })
    ));
}

/// Verifies that `<?php echo 2 + 3 * 4;` parses as `2 + (3 * 4)` — multiplication has higher
/// precedence than addition, matching PHP's arithmetic precedence.
#[test]
fn test_arithmetic_precedence() {
    let stmts = parse_source("<?php echo 2 + 3 * 4;");
    let expected = Stmt::echo(Expr::binop(
        Expr::int_lit(2),
        BinOp::Add,
        Expr::binop(Expr::int_lit(3), BinOp::Mul, Expr::int_lit(4)),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// `<=>` groups with equality, below ordering: `1 <=> 2 < 3` is `1 <=> (2 < 3)`.
#[test]
fn test_spaceship_groups_with_equality() {
    let stmts = parse_source("<?php echo 1 <=> 2 < 3;");
    let expected = Stmt::echo(Expr::binop(
        Expr::int_lit(1),
        BinOp::Spaceship,
        Expr::binop(Expr::int_lit(2), BinOp::Lt, Expr::int_lit(3)),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies that `<?php echo "a" . "b";` parses as a binary concat operation.
/// The `.` operator concatenates two string literals.
#[test]
fn test_concat_operator() {
    let stmts = parse_source("<?php echo \"a\" . \"b\";");
    let expected = Stmt::echo(Expr::binop(
        Expr::string_lit("a"),
        BinOp::Concat,
        Expr::string_lit("b"),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies that an explicit global namespace prefix is accepted on predefined constants.
#[test]
fn test_fully_qualified_predefined_constant() {
    let stmts = parse_source("<?php echo \\DIRECTORY_SEPARATOR;");
    assert_eq!(stmts, vec![Stmt::echo(Expr::string_lit("/"))]);
}

/// Verifies that `<?php echo 1 + 2 == 3;` parses as `(1 + 2) == 3` — addition has higher
/// precedence than equality, matching PHP's precedence rules.
#[test]
fn test_comparison_lower_than_arithmetic() {
    // 1 + 2 == 3 should parse as (1 + 2) == 3
    let stmts = parse_source("<?php echo 1 + 2 == 3;");
    let expected = Stmt::echo(Expr::binop(
        Expr::binop(Expr::int_lit(1), BinOp::Add, Expr::int_lit(2)),
        BinOp::Eq,
        Expr::int_lit(3),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies that `<>` parses to the same `BinOp::NotEq` node as `!=`, so the alias is
/// indistinguishable from `!=` after parsing.
#[test]
fn test_angle_not_equal_is_alias_of_not_equal() {
    let angle = parse_source("<?php echo 1 <> 2;");
    let bang = parse_source("<?php echo 1 != 2;");
    assert_eq!(angle, bang);
    assert_eq!(
        angle,
        vec![Stmt::echo(Expr::binop(
            Expr::int_lit(1),
            BinOp::NotEq,
            Expr::int_lit(2),
        ))]
    );
}

/// Verifies the Pratt binding power of `<>` matches `!=` exactly: it binds looser than
/// `+` and looser than `<`, and it is left-associative like the other equality operators.
#[test]
fn test_angle_not_equal_binding_power_matches_not_equal() {
    // Arithmetic (bp 29) binds tighter than `<>` (bp 21): 1 + 2 <> 3 is (1 + 2) <> 3.
    let stmts = parse_source("<?php echo 1 + 2 <> 3;");
    assert_eq!(
        stmts,
        vec![Stmt::echo(Expr::binop(
            Expr::binop(Expr::int_lit(1), BinOp::Add, Expr::int_lit(2)),
            BinOp::NotEq,
            Expr::int_lit(3),
        ))]
    );

    // Relational (bp 23) binds tighter than `<>` (bp 21): 1 <> 2 < 3 is 1 <> (2 < 3).
    let stmts = parse_source("<?php echo 1 <> 2 < 3;");
    assert_eq!(
        stmts,
        vec![Stmt::echo(Expr::binop(
            Expr::int_lit(1),
            BinOp::NotEq,
            Expr::binop(Expr::int_lit(2), BinOp::Lt, Expr::int_lit(3)),
        ))]
    );

    // `<>` is left-associative and shares its level with `==`: 1 <> 2 == 3 is (1 <> 2) == 3.
    let stmts = parse_source("<?php echo 1 <> 2 == 3;");
    assert_eq!(
        stmts,
        vec![Stmt::echo(Expr::binop(
            Expr::binop(Expr::int_lit(1), BinOp::NotEq, Expr::int_lit(2)),
            BinOp::Eq,
            Expr::int_lit(3),
        ))]
    );

    // `&&` (bp 13) binds looser than `<>`: 1 <> 2 && 3 is (1 <> 2) && 3.
    let stmts = parse_source("<?php echo 1 <> 2 && 3;");
    assert_eq!(
        stmts,
        vec![Stmt::echo(Expr::binop(
            Expr::binop(Expr::int_lit(1), BinOp::NotEq, Expr::int_lit(2)),
            BinOp::And,
            Expr::int_lit(3),
        ))]
    );
}

/// Verifies that `<?php echo "x" . 1 < 2;` parses as `("x" . 1) < 2` — concatenation has higher
/// precedence than comparison, matching PHP precedence.
#[test]
fn test_concat_higher_than_comparison() {
    // "x" . 1 < 2 should parse as ("x" . 1) < 2 — PHP precedence
    let stmts = parse_source("<?php echo \"x\" . 1 < 2;");
    let expected = Stmt::echo(Expr::binop(
        Expr::binop(Expr::string_lit("x"), BinOp::Concat, Expr::int_lit(1)),
        BinOp::Lt,
        Expr::int_lit(2),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies that `<?php echo 10 % 3 * 2;` parses as `(10 % 3) * 2` — modulo and multiplication
/// have the same precedence and are left-associative.
#[test]
fn test_modulo_same_as_multiply() {
    // 10 % 3 * 2 should parse as (10 % 3) * 2
    let stmts = parse_source("<?php echo 10 % 3 * 2;");
    let expected = Stmt::echo(Expr::binop(
        Expr::binop(Expr::int_lit(10), BinOp::Mod, Expr::int_lit(3)),
        BinOp::Mul,
        Expr::int_lit(2),
    ));
    assert_eq!(stmts, vec![expected]);
}

// --- Control flow ---

/// Verifies that `<?php echo 1 === 1;` parses as a strict equality binary operation.
/// The `===` operator checks type-strict equality in PHP.
#[test]
fn test_strict_equal_parses() {
    let stmts = parse_source("<?php echo 1 === 1;");
    let expected = Stmt::echo(Expr::binop(
        Expr::int_lit(1),
        BinOp::StrictEq,
        Expr::int_lit(1),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies that `<?php echo 1 !== 2;` parses as a strict inequality binary operation.
/// The `!==` operator checks type-strict inequality in PHP.
#[test]
fn test_strict_not_equal_parses() {
    let stmts = parse_source("<?php echo 1 !== 2;");
    let expected = Stmt::echo(Expr::binop(
        Expr::int_lit(1),
        BinOp::StrictNotEq,
        Expr::int_lit(2),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies that `<?php echo 1 + 2 === 3;` parses as `(1 + 2) === 3` — arithmetic has higher
/// precedence than strict equality, consistent with PHP's precedence table.
#[test]
fn test_strict_equal_same_precedence_as_loose() {
    // 1 + 2 === 3 should parse as (1 + 2) === 3
    let stmts = parse_source("<?php echo 1 + 2 === 3;");
    let expected = Stmt::echo(Expr::binop(
        Expr::binop(Expr::int_lit(1), BinOp::Add, Expr::int_lit(2)),
        BinOp::StrictEq,
        Expr::int_lit(3),
    ));
    assert_eq!(stmts, vec![expected]);
}

// --- Include/Require ---

/// Verifies that `<?php echo 2 ** 3;` parses as an exponentiation binary operation.
/// The `**` operator computes the power of left operand raised to the right operand.
#[test]
fn test_pow_operator_parses() {
    let stmts = parse_source("<?php echo 2 ** 3;");
    let expected = Stmt::echo(Expr::binop(Expr::int_lit(2), BinOp::Pow, Expr::int_lit(3)));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies that `<?php echo 2 ** 3 ** 2;` parses as `2 ** (3 ** 2)` — exponentiation is
/// right-associative in PHP, so the rightmost `**` groups first.
#[test]
fn test_pow_right_associative_parse() {
    // 2 ** 3 ** 2 should parse as 2 ** (3 ** 2)
    let stmts = parse_source("<?php echo 2 ** 3 ** 2;");
    let expected = Stmt::echo(Expr::binop(
        Expr::int_lit(2),
        BinOp::Pow,
        Expr::binop(Expr::int_lit(3), BinOp::Pow, Expr::int_lit(2)),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies that `<?php echo 3 * 2 ** 3;` parses as `3 * (2 ** 3)` — exponentiation has
/// higher precedence than multiplication, matching PHP precedence rules.
#[test]
fn test_pow_higher_than_mul_parse() {
    // 3 * 2 ** 3 should parse as 3 * (2 ** 3)
    let stmts = parse_source("<?php echo 3 * 2 ** 3;");
    let expected = Stmt::echo(Expr::binop(
        Expr::int_lit(3),
        BinOp::Mul,
        Expr::binop(Expr::int_lit(2), BinOp::Pow, Expr::int_lit(3)),
    ));
    assert_eq!(stmts, vec![expected]);
}

// --- Type casting ---

/// Verifies that `<?php echo 1 == 1 & 0;` parses as `(1 == 1) & 0` — bitwise AND has lower
/// precedence than loose equality, matching PHP precedence table.
#[test]
fn test_bitwise_and_lower_than_equality() {
    // 1 == 1 & 0 should parse as (1 == 1) & 0 — PHP precedence
    let stmts = parse_source("<?php echo 1 == 1 & 0;");
    let expected = Stmt::echo(Expr::binop(
        Expr::binop(Expr::int_lit(1), BinOp::Eq, Expr::int_lit(1)),
        BinOp::BitAnd,
        Expr::int_lit(0),
    ));
    assert_eq!(stmts, vec![expected]);
}

/// Verifies that `<?php echo 1 << 2 < 10;` parses as `(1 << 2) < 10` — shift operators have
/// higher precedence than comparison, matching PHP precedence.
#[test]
fn test_shift_higher_than_comparison() {
    // 1 << 2 < 10 should parse as (1 << 2) < 10 — PHP precedence
    let stmts = parse_source("<?php echo 1 << 2 < 10;");
    let expected = Stmt::echo(Expr::binop(
        Expr::binop(Expr::int_lit(1), BinOp::ShiftLeft, Expr::int_lit(2)),
        BinOp::Lt,
        Expr::int_lit(10),
    ));
    assert_eq!(stmts, vec![expected]);
}

// --- Unary operators ---

/// Verifies that `<?php echo ++$i;`, `<?php echo $i++;`, `<?php echo --$i;`, and
/// `<?php echo $i--;` parse correctly as pre/post increment/decrement expressions.
/// Tests all four variants to ensure the parser distinguishes prefix vs postfix forms.
#[test]
fn test_increment_decrement_parses() {
    let pre_inc = parse_source("<?php echo ++$i;");
    assert_eq!(echoed_expr(&pre_inc), &ExprKind::PreIncrement("i".into()));
    let post_inc = parse_source("<?php echo $i++;");
    assert_eq!(echoed_expr(&post_inc), &ExprKind::PostIncrement("i".into()));
    let pre_dec = parse_source("<?php echo --$i;");
    assert_eq!(echoed_expr(&pre_dec), &ExprKind::PreDecrement("i".into()));
    let post_dec = parse_source("<?php echo $i--;");
    assert_eq!(echoed_expr(&post_dec), &ExprKind::PostDecrement("i".into()));
}

/// Verifies value-producing prefix increment accepts a property l-value inside a comparison.
#[test]
fn test_prefix_increment_property_expression() {
    let stmts = parse_source("<?php if (++$counter->value === 1) { echo 'ok'; }");
    assert_eq!(stmts.len(), 1);
}

/// Verifies a `$this` property prefix increment remains the right operand of concatenation.
#[test]
fn test_prefix_increment_this_property_after_concat() {
    let stmts = parse_source(
        "<?php $id = '.autowire_inline.'.$this->currentId.'.'.++$this->counter;",
    );
    assert_eq!(stmts.len(), 1);
}

/// Verifies value-producing prefix increment accepts a static-property l-value in a comparison.
#[test]
fn test_prefix_increment_static_property_expression() {
    let stmts = parse_source("<?php if (100 < ++ErrorHandler::$count) { echo 'ok'; }");
    assert_eq!(stmts.len(), 1);
}

/// Verifies the prefix `++`/`--` fast path declines a variable that a place suffix continues.
///
/// `++$o->n` starts with `Token::Variable("o")`. Taking the bare-variable node on that alone
/// consumed the name and left `->n` unparsed, so the increment landed on the OBJECT (issue
/// #682). The four suffix tokens are `->`, `?->`, `::` and `[`; seeing any of them has to send
/// the parse down the l-value desugar, which shows up as an `Assignment` carrying a prelude.
#[test]
fn test_prefix_incdec_declines_a_variable_with_a_place_suffix() {
    for source in ["<?php echo ++$o->n;", "<?php echo ++$a[0];"] {
        let stmts = parse_source(source);
        let parsed = echoed_expr(&stmts);
        assert!(
            matches!(parsed, ExprKind::Assignment { prelude, .. } if !prelude.is_empty()),
            "{source} must desugar the place, got {parsed:?}"
        );
    }

    // `?->` is a place the desugar does not support, so it ends at the fallback error. What
    // matters is that it does not silently become `++$o`.
    assert!(parse_fails("<?php echo ++$o?->n;"), "?-> must not parse as ++$o");

    // `$o::$n` IS a static-property place now: the parser accepts a runtime class receiver
    // and the optimizer folds a literal class string before type checking. The increment has
    // to desugar the place rather than land on `$o`.
    let dynamic_static = parse_source("<?php echo ++$o::$n;");
    let parsed = echoed_expr(&dynamic_static);
    assert!(
        matches!(parsed, ExprKind::Assignment { prelude, .. } if !prelude.is_empty()),
        "$o::$n must desugar the static-property place, got {parsed:?}"
    );

    // The bare variable still takes the dedicated node: the guard narrows the fast path, it
    // does not remove it.
    let bare = parse_source("<?php echo ++$i;");
    assert_eq!(echoed_expr(&bare), &ExprKind::PreIncrement("i".into()));
}

/// Verifies the l-value desugar evaluates a computed index exactly ONCE.
///
/// `$b[ix()]++` reads the element, writes it back, and answers the old value, so a desugar that
/// spelled the index out at each use would call `ix()` three times. The index is stabilized into
/// a prelude temporary first, and every later mention names that temporary.
#[test]
fn test_postfix_incdec_desugar_evaluates_a_computed_index_once() {
    let stmts = parse_source("<?php echo $b[ix()]++;");
    let ExprKind::Assignment { prelude, .. } = echoed_expr(&stmts) else {
        panic!("expected a desugared assignment, got {:?}", echoed_expr(&stmts));
    };

    let rendered = format!("{prelude:?}");
    assert_eq!(
        rendered.matches("FunctionCall").count(),
        1,
        "the index must be evaluated once: {prelude:?}"
    );
    assert!(
        rendered.contains("__elephc_assign_expr"),
        "the index must be stabilized into a temporary: {prelude:?}"
    );
}

/// Computed instance element value updates retain one scoped write and two result captures.
#[test]
fn test_computed_instance_incdec_values_share_scoped_update_kernel() {
    for expression in ["root()->{name()}[key()]++", "++root()->{name()}[key()]",
        "root()->node[0][0]--", "--root()->node[0][0]"] {
        let statements = parse_source(&format!("<?php echo {expression};"));
        let ExprKind::Assignment { prelude, .. } = echoed_expr(&statements) else {
            panic!("{expression}: expected scoped expression");
        };
        assert_eq!(prelude.len(), 1, "{expression}: no separate read traversal");
        let rendered = format!("{prelude:?}");
        assert_eq!(rendered.matches("text: \"root\"").count(), 1, "{expression}: {rendered}");
        assert!(rendered.contains("__elephc_incdec_work_"), "{expression}: {rendered}");
        assert!(!rendered.contains("BinaryOp"), "{expression}: preserve the PHP incdec kernel");
    }
}

/// Verifies the statement-level postfix scan declines when a top-level assignment comes first.
///
/// `$t += $b[0]++;` increments `$b[0]`; it does not increment `$t += $b[0]`. The scan used to
/// claim the whole line, parse that as its target, and reject it with `Invalid assignment
/// target` (issue #682). Declining hands the statement to the assignment parsers, which lower
/// the increment inside the value expression.
#[test]
fn test_statement_postfix_scan_declines_behind_a_top_level_assignment() {
    let stmts = parse_source("<?php $t += $b[0]++;");
    assert!(
        matches!(&stmts[0].kind, StmtKind::Assign { name, .. } if name == "t"),
        "expected a compound assignment to $t, got {:?}",
        stmts[0].kind
    );

    // The same scan still claims the statement when nothing precedes the `++`.
    let plain = parse_source("<?php $b[0]++;");
    assert!(
        matches!(&plain[0].kind, StmtKind::ArrayAssign { array, .. } if array == "b"),
        "expected the element increment to be claimed, got {:?}",
        plain[0].kind
    );
}

/// Verifies a ternary at statement position is not claimed by the postfix scan.
///
/// `$c ? $a[0]++ : $b;` has a top-level `?`, so the `++` sits in a BRANCH. The scan used to
/// claim the statement, truncate it at the `++`, and report `Expected ':' in ternary operator`
/// from the middle of a fragment it had cut itself. Since #827 the whole statement parses as
/// one ternary expression statement.
#[test]
fn test_ternary_statement_with_an_element_increment_is_not_an_increment_statement() {
    let stmts = parse_source("<?php $c ? $a[0]++ : $b;");
    assert!(
        matches!(&stmts[0].kind, StmtKind::ExprStmt(expr) if matches!(expr.kind, ExprKind::Ternary { .. })),
        "expected one ternary expression statement, got {:?}",
        stmts[0].kind
    );
}

/// Verifies variable-led expressions that are not assignments parse as expression statements
/// (#827, #841): a ternary, a `||`/`&&` guard, `instanceof`, and a bare `and`/`or` chain. A
/// missing `=` still reports as one.
#[test]
fn test_variable_led_expression_statements_parse() {
    for source in [
        "<?php $flag ? left() : right();",
        "<?php $ok || throw new RuntimeException('x');",
        "<?php $ok && $v = 5;",
        "<?php $o instanceof Foo;",
        "<?php $ok and go();",
        "<?php $n ?? fallback();",
    ] {
        let stmts = parse_source(source);
        assert!(
            matches!(&stmts[0].kind, StmtKind::ExprStmt(_)),
            "{source}: expected an expression statement, got {:?}",
            stmts[0].kind
        );
    }
    assert!(parse_fails("<?php $x \"hi\";"));
}

/// Verifies that `<?php echo ~$x;` parses as a bitwise NOT unary operation.
/// The `~` operator inverts bits of its operand.
#[test]
fn test_bitwise_not_parses() {
    let stmts = parse_source("<?php echo ~$x;");
    assert_eq!(
        echoed_expr(&stmts),
        &ExprKind::BitNot(Box::new(Expr::var("x")))
    );
}

/// Verifies that unary plus `+$x` parses as `$x * 1`, which is exactly what php compiles it to.
#[test]
fn test_unary_plus_parses_as_multiplication_by_one() {
    let stmts = parse_source("<?php echo +$x;");
    assert_eq!(
        echoed_expr(&stmts),
        &Expr::binop(Expr::var("x"), BinOp::Mul, Expr::int_lit(1)).kind
    );
}

/// Verifies the binding power of unary plus matches unary minus: it binds tighter than `*`,
/// so `+$a * $b` is `($a * 1) * $b`, and `2 - +$a` keeps the subtraction outermost.
#[test]
fn test_unary_plus_binding_power_matches_unary_minus() {
    let stmts = parse_source("<?php echo +$a * $b;");
    assert_eq!(
        echoed_expr(&stmts),
        &Expr::binop(
            Expr::binop(Expr::var("a"), BinOp::Mul, Expr::int_lit(1)),
            BinOp::Mul,
            Expr::var("b"),
        )
        .kind
    );
    let stmts = parse_source("<?php echo 2 - +$a;");
    assert_eq!(
        echoed_expr(&stmts),
        &Expr::binop(
            Expr::int_lit(2),
            BinOp::Sub,
            Expr::binop(Expr::var("a"), BinOp::Mul, Expr::int_lit(1)),
        )
        .kind
    );
}

/// A discarded complement still reaches unary lowering and its runtime TypeError checks.
#[test]
fn test_bitwise_not_expression_statement_parses() {
    let statements = parse_source("<?php ~$x;");
    assert!(matches!(&statements[0].kind, StmtKind::ExprStmt(Expr {
        kind: ExprKind::BitNot(operand), ..
    }) if matches!(&operand.kind, ExprKind::Variable(name) if name == "x")));
    assert!(parse_fails("<?php ~;"));
}

/// Verifies that `<?php echo $arr[0]();` parses as an ExprCall node whose callee is an
/// ArrayAccess. This exercises callable expressions where the callee is a subscript result.
#[test]
fn test_expr_call_parses() {
    // `$arr[0]()` calls the result of an array access — an ExprCall node.
    let stmts = parse_source("<?php echo $arr[0]();");
    match echoed_expr(&stmts) {
        ExprKind::ExprCall { callee, args } => {
            assert!(matches!(callee.kind, ExprKind::ArrayAccess { .. }));
            assert!(args.is_empty());
        }
        other => panic!("expected ExprCall, got {:?}", other),
    }
}

/// Verifies a literal callable array can be invoked without grouping parentheses.
#[test]
fn test_literal_callable_array_expr_call_parses() {
    let stmts = parse_source("<?php echo [$subscriber, 'getSubscribedEvents']();");
    match echoed_expr(&stmts) {
        ExprKind::ExprCall { callee, args } => {
            assert!(matches!(callee.kind, ExprKind::ArrayLiteral(_)));
            assert!(args.is_empty());
        }
        other => panic!("expected ExprCall, got {:?}", other),
    }
}

// --- Null coalescing precedence ---
