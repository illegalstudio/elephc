//! Purpose:
//! Integration or regression tests for diagnostic coverage of misc, including bitwise compound assignment requires ints, duplicate use alias is rejected, and has line number.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Invalid PHP snippets are checked through shared diagnostic helpers for messages, spans, and recovery behavior.

use super::*;

/// Tests that `&=` compound assignment rejects an array left-hand operand.
#[test]
fn test_error_bitwise_compound_assignment_requires_ints() {
    expect_error(
        "<?php $x = []; $x &= 1;",
        "Bitwise operators require integer or string operands",
    );
}

/// Tests that `declare()` with no directive is rejected with a clear diagnostic.
#[test]
fn test_error_declare_requires_directive_name() {
    expect_error(
        "<?php declare();",
        "Expected a directive name in 'declare(...)'",
    );
}

/// Tests that declare values cannot be variables because PHP requires literals.
#[test]
fn test_error_declare_value_must_be_literal() {
    expect_error(
        "<?php declare(ticks=$ticks);",
        "declare(ticks) value must be a literal",
    );
}

/// Tests that a compound expression is not accepted as a declare literal.
#[test]
fn test_error_declare_rejects_literal_expression() {
    expect_error(
        "<?php declare(ticks=1 + 0);",
        "declare(ticks) value must be a literal",
    );
}

/// Tests that callable expressions are rejected instead of being parsed and silently discarded.
#[test]
fn test_error_declare_rejects_call_value() {
    expect_error(
        "<?php declare(ticks=side_effect());",
        "declare(ticks) value must be a literal",
    );
}

/// Tests that strict_types accepts only the integer literals zero and one.
#[test]
fn test_error_declare_strict_types_requires_zero_or_one() {
    expect_error(
        "<?php declare(strict_types=2);",
        "strict_types declaration must have 0 or 1 as its value",
    );
}

/// Tests that strict_types must precede every executable or declaration statement.
#[test]
fn test_error_declare_strict_types_must_be_first() {
    expect_error(
        "<?php echo 1; declare(strict_types=1);",
        "strict_types declaration must be the very first statement in the script",
    );
}

/// Tests that a doc comment before `declare(strict_types=1)` is not a statement: php accepts
/// `<?php /** License */ declare(strict_types=1);`, which is how `league/uri` opens every file,
/// while a doc comment followed by a real statement still keeps the directive from being first.
#[test]
fn test_declare_strict_types_may_follow_a_doc_comment() {
    assert!(
        check_source("<?php\n/**\n * License\n */\n\ndeclare(strict_types=1);\n\necho 1;").is_ok(),
        "a doc comment before strict_types must be accepted",
    );
    expect_error(
        "<?php /** doc */ echo 1; declare(strict_types=1);",
        "strict_types declaration must be the very first statement in the script",
    );
}

/// Tests that strict_types cannot control a braced body.
#[test]
fn test_error_declare_strict_types_rejects_block_mode() {
    expect_error(
        "<?php declare(strict_types=1) { echo 1; }",
        "strict_types declaration must not use block mode",
    );
}

/// Tests that alternative declare syntax requires its `enddeclare` terminator.
#[test]
fn test_error_declare_alternative_syntax_requires_enddeclare() {
    expect_error(
        "<?php declare(ticks=1): echo 1;",
        "Expected 'enddeclare' after declare block",
    );
}

/// Tests that direct reference assignment rejects a non-variable source.
#[test]
fn test_error_reference_assignment_requires_variable_source() {
    expect_error(
        "<?php $a = 1; $b =& 1;",
        "Reference assignment source must be a variable",
    );
}

/// Tests that a reference assignment rejects a computed (non-lvalue) source such as
/// `$a + 1`, which is neither a variable, an array/property element, nor a call.
#[test]
fn test_error_reference_assignment_rejects_computed_source() {
    expect_error(
        "<?php $a = 1; $b =& $a + 1;",
        "Reference assignment source must be a variable",
    );
}

/// Tests that an array element bound by reference to a static property is refused by name: a local
/// alias borrows the static's storage, but an element would have to own a share of it (bead
/// elephc-a03.1). A declared property may hold it (`$this->cache = &self::$htmlCache;`).
#[test]
fn test_error_element_reference_to_static_property_is_refused() {
    expect_error(
        "<?php class C { private static array $s = []; public array $c = []; public function __construct() { $this->c['k'] = &self::$s; } } new C();",
        "bound by reference to a static property is not supported",
    );
}

/// Tests that two `use` statements with the same alias name produce a
/// "Duplicate import alias" error.
#[test]
fn test_error_duplicate_use_alias_is_rejected() {
    expect_error(
        "<?php namespace App; use Lib\\One as Tool; use Lib\\Two as Tool; echo 1;",
        "Duplicate import alias: Tool",
    );
}

/// Verifies that lexer errors report the correct line number in the span.
/// The input has two newlines before the unterminated string, so the error
/// should be on line 3.
#[test]
fn test_error_has_line_number() {
    let result = tokenize("<?php\n\n\"unterminated");
    let err = result.unwrap_err();
    assert_eq!(err.span.line, 3, "Error should be on line 3");
}

/// Verifies that lexer errors carry a column number greater than zero.
#[test]
fn test_error_has_column() {
    let result = tokenize("<?php `");
    let err = result.unwrap_err();
    assert!(err.span.col > 0, "Error should have a column number");
}

/// Tests that `gettype()` with no arguments produces the expected arity error.
#[test]
fn test_error_gettype_wrong_args() {
    expect_error("<?php gettype();", "gettype() takes exactly 1 argument");
}

/// Tests that `empty()` with no arguments produces the expected arity error.
#[test]
fn test_error_empty_wrong_args() {
    expect_error("<?php empty();", "empty() takes exactly 1 argument");
}

/// Tests that `unset()` with no arguments produces the expected arity error.
#[test]
fn test_error_unset_wrong_args() {
    expect_error("<?php unset();", "unset() takes at least 1 argument");
}

/// Tests that `settype()` with only one argument produces the expected arity error.
#[test]
fn test_error_settype_wrong_args() {
    expect_error("<?php settype(42);", "settype() takes exactly 2 arguments");
}

/// Tests that `&` with an array operand rejects it as neither integer nor string.
#[test]
fn test_error_bitwise_and_array() {
    expect_error(
        r#"<?php echo [] & 1;"#,
        "Bitwise operators require integer or string operands",
    );
}

/// Tests that unary `~` on an array rejects it with the
/// "Bitwise NOT requires integer operand" error (`~` on a string flips its bytes).
#[test]
fn test_error_bitwise_not_array() {
    expect_error(
        r#"<?php echo ~[1];"#,
        "Bitwise NOT requires integer operand",
    );
}

/// Tests that unary `~` on a string is accepted and flips its bytes, as PHP does.
#[test]
fn test_error_bitwise_not_string() {
    expect_php_accepts(
        r#"<?php echo ~"hello";"#,
        "Bitwise NOT requires integer operand",
    );
}

/// Tests that the spaceship operator `<=>` MIXING a string and a number is still rejected.
///
/// Two *runtime* strings used to be refused here as well, which made `"a" <=> "b"` compile
/// only when the optimizer could fold it — issue #507, now lifted for `<`, `<=`, `>`, `>=`
/// and `<=>` alike, so the folded and unfolded forms finally agree. A string against a
/// NUMBER is a different conversion (PHP casts the number to a string when the string is
/// non-numeric) and stays unsupported, so the diagnostic names both accepted shapes.
#[test]
fn test_error_spaceship_mixing_string_and_number() {
    expect_php_accepts(
        r#"<?php $x = "a"; $y = 1; echo $x <=> $y;"#,
        "Spaceship operator requires numeric or string operands",
    );
}

/// Tests that using `$this` inside a `static` method produces the expected
/// "Cannot use $this inside a static method" error.
#[test]
fn test_error_static_this() {
    expect_error(
        "<?php class Demo { public static function bad() { return $this; } } Demo::bad();",
        "Cannot use $this inside a static method",
    );
}

/// Tests that a child class method that changes the parameter count when
/// overriding a parent method produces the expected error.
#[test]
fn test_error_override_cannot_change_parameter_count() {
    expect_error(
        "<?php class Base { public function ping($x) { return $x; } } class Child extends Base { public function ping() { return 1; } }",
        "Cannot change parameter count when overriding method: Child::ping",
    );
}

/// Tests that a hex literal with no digits after `0x` produces the expected
/// "Expected hex digits after '0x'" error.
#[test]
fn test_error_hex_no_digits() {
    expect_error("<?php echo 0x;", "Expected hex digits after '0x'");
}

// --- Mixed return type errors ---

// Note: mixed return types are now widened (Str > Float > Int) instead of
// producing an error. The test_return_type_mixed_branches codegen test
// covers the widening behavior.

// --- Math trig/log error tests ---

/// Tests that `is_null()` with no arguments produces the expected arity error.
#[test]
fn test_error_is_null_wrong_args() {
    expect_error("<?php is_null();", "is_null() takes exactly 1 argument");
}

/// Tests that reassigning a nullable typed local variable (`?int`) with a
/// string produces a "cannot reassign $value" error.
#[test]
fn test_error_nullable_typed_local_rejects_invalid_reassignment() {
    expect_error(
        "<?php ?int $value = null; $value = \"x\";",
        "cannot reassign $value",
    );
}

/// `require` with a variable path is resolved at run time, as in php (a failed include is a run-time
/// warning), so the include resolver accepts it.
#[test]
fn test_include_path_with_variable_is_deferred_to_runtime() {
    resolver_ok("<?php $path = 'x'; require $path;");
}

/// `require` with a function-call path is resolved at run time, as in php (a failed include is a
/// run-time warning), so the include resolver accepts it.
#[test]
fn test_include_path_with_function_call_is_deferred_to_runtime() {
    resolver_ok("<?php require getenv('PATH');");
}

// --- Static closures ---


/// Complete declare bodies do not make an intervening ordinary statement a legal prefix.
#[test]
fn test_error_declare_strict_types_rejects_intervening_statements() {
    for source in [
        "<?php declare(ticks=1) echo 0; echo 2; declare(strict_types=1);",
        "<?php declare(ticks=1); ; declare(strict_types=1);",
        "<?php declare(ticks=1); function before() {} declare(strict_types=1);",
    ] { expect_error(source, "strict_types declaration must be the very first statement"); }
}

/// Strict directives nested in an earlier declare body are not top-level directives.
#[test]
fn test_error_declare_strict_types_rejects_nested_directives() {
    for source in [
        "<?php declare(ticks=1) declare(strict_types=1);",
        "<?php declare(ticks=1) { declare(strict_types=1); }",
        "<?php declare(ticks=1): declare(strict_types=1); enddeclare;",
        "<?php declare(ticks=1) if (true) { declare(strict_types=1); }",
    ] { expect_error(source, "strict_types declaration must be the very first statement"); }
}

/// Recovered declaration errors must not leak a placement allowance into nested statements.
#[test]
fn test_error_declare_strict_types_after_prefix_rejects_block_mode() {
    expect_error("<?php declare(ticks=1) echo 0; declare(strict_types=1) { echo 1; }",
        "strict_types declaration must not use block mode");
}


/// Supporting prior declare blocks must not admit declarations in PHP's bare statement form.
#[test]
fn test_error_declare_single_statement_rejects_declarations() {
    for body in ["function before() {}", "class Before {}", "enum E { case A; }",
        "trait T {}", "interface I {}", "const A = 1, B = 2;", "use Before;",
        "namespace N;"] {
        expect_error(&format!("<?php declare(ticks=1) {body}"),
            "A declaration cannot be the single-statement body of declare");
    }
}
