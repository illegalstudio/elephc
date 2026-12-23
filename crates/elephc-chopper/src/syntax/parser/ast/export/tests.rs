//! Purpose:
//! Checks the `assert()` descriptions the parser generates against php-src's own.
//!
//! Called from:
//! - `cargo test -p elephc-chopper`.
//!
//! Key details:
//! - Every expected string is the literal PHP 8.5.10 compiles for `assert(<expression>)`, read
//!   from its opcode dump (`opcache.opt_debug_level=0x10000`), so the table is php-src's output
//!   rather than a transcription of it.

use crate::syntax::parser::ast::{Expr, ExprKind, StmtKind};

/// Parses `assert(<expression>);` inside a function and returns the arguments of the call.
fn assert_call_args(expression: &str) -> Vec<Expr> {
    let source = format!("<?php\nfunction t() {{ assert({expression}); }}\n");
    let tokens = crate::syntax::lexer::tokenize(&source).unwrap_or_else(|error| panic!("{expression}: {}", error.message));
    let program = crate::syntax::parser::parse(&tokens).unwrap_or_else(|error| panic!("{expression}: {}", error.message));
    let body = program
        .iter()
        .find_map(|stmt| match &stmt.kind {
            StmtKind::FunctionDecl { body, .. } => Some(body),
            _ => None,
        })
        .expect("function t");
    match &body[0].kind {
        StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { args, .. }, .. }) => args.clone(),
        other => panic!("expected the assert() call, got {other:?}"),
    }
}

/// Returns the description the parser added to `assert(<expression>)`.
fn description(expression: &str) -> String {
    let args = assert_call_args(expression);
    assert_eq!(args.len(), 2, "assert({expression}) has a generated description");
    match &args[1].kind {
        ExprKind::StringLiteral(message) => message.clone(),
        other => panic!("expected a string description, got {other:?}"),
    }
}

/// `(expression, description)` pairs produced by PHP 8.5.10.
const PHP_DESCRIPTIONS: &[(&str, &str)] = &[
    ("1 + 2 === 4", "assert(1 + 2 === 4)"),
    ("$x", "assert($x)"),
    ("!$x", "assert(!$x)"),
    ("-$x", "assert(-$x)"),
    ("+$x", "assert(+$x)"),
    ("- -$x", "assert(-(-$x))"),
    ("f(1, \"two\", 'thr\\'ee', 4.5, null, true, [1, 2], ['k' => 1])", "assert(f(1, 'two', 'thr\\'ee', 4.5, null, true, [1, 2], ['k' => 1]))"),
    ("$o->p", "assert($o->p)"),
    ("$o?->p", "assert($o?->p)"),
    ("$o->m()", "assert($o->m())"),
    ("$o?->m(1)", "assert($o?->m(1))"),
    ("K::C", "assert(K::C)"),
    ("K::$s", "assert(K::$s)"),
    ("K::sm()", "assert(K::sm())"),
    ("$arr['k'] ?? null", "assert($arr['k'] ?? null)"),
    ("isset($arr['k'])", "assert(isset($arr['k']))"),
    ("isset($a, $b['c'])", "assert(isset($a) && isset($b['c']))"),
    ("empty($o)", "assert(empty($o))"),
    ("$x ? 0 : null", "assert($x ? 0 : null)"),
    ("$x ?: 0", "assert($x ?: 0)"),
    ("($x + 1) * 2 - 2", "assert(($x + 1) * 2 - 2)"),
    ("$x - (1 - 1)", "assert($x - (1 - 1))"),
    ("\"a{$x}b $x c\"", "assert(\"a{$x}b $x c\")"),
    ("\"{$a[0]} and {$s}\"", "assert(\"{$a[0]} and $s\")"),
    ("\"x$s\"", "assert(\"x$s\")"),
    ("\"$s\"", "assert(\"$s\")"),
    ("\"$a[0]\"", "assert(\"{$a[0]}\")"),
    ("\"$o->p\"", "assert(\"{$o->p}\")"),
    ("\"{$o->p}x\"", "assert(\"{$o->p}x\")"),
    ("\"$s[x]\"", "assert(\"{$s['x']}\")"),
    ("\"{$s}abc\"", "assert(\"{$s}abc\")"),
    ("\"${s}\"", "assert(\"$s\")"),
    ("new K instanceof Exception", "assert(new K() instanceof Exception)"),
    ("(int) \"0\"", "assert((int)'0')"),
    ("(string) $x", "assert((string)$x)"),
    ("(bool) $x", "assert((bool)$x)"),
    ("(float) $x", "assert((float)$x)"),
    ("(array) $x", "assert((array)$x)"),
    ("(object) []", "assert((object)[])"),
    ("PHP_INT_MAX < 0", "assert(PHP_INT_MAX < 0)"),
    ("PHP_EOL === \"x\"", "assert(PHP_EOL === 'x')"),
    ("\\PHP_EOL === \"x\"", "assert(\\PHP_EOL === 'x')"),
    ("M_PI === 3", "assert(M_PI === 3)"),
    ("INF > NAN", "assert(INF > NAN)"),
    ("strlen(\"abc\\n\\t\") === 0", "assert(strlen(\"abc\\n\\t\") === 0)"),
    ("\\strlen(\"abc\") === 0", "assert(\\strlen('abc') === 0)"),
    ("match($x) { 0 => false, default => true }", "assert(match ($x) {\n    0 => false,\n    default => true,\n})"),
    ("match($x) { 0, 1 => false, 2 => null }", "assert(match ($x) {\n    0, 1 => false,\n    2 => null,\n})"),
    ("function() use ($x) { return 1; } === null", "assert(function () use($x) {\n    return 1;\n} === null)"),
    ("function($a, &$b, int ...$c) use ($x, &$y): ?int { $z = 1; return $z; } === null", "assert(function ($a, &$b, int ...$c) use($x, &$y): ?int {\n    $z = 1;\n    return $z;\n} === null)"),
    ("static fn(int $y = 5): int => $y + 1", "assert(static fn(int $y = 5): int => $y + 1)"),
    ("fn($y) => $y === null", "assert(fn($y) => $y === null)"),
    ("$x and false", "assert($x && false)"),
    ("$x or true", "assert($x || true)"),
    ("$x xor true", "assert($x xor true)"),
    ("$x <=> 1", "assert($x <=> 1)"),
    ("$x++ && --$x", "assert($x++ && --$x)"),
    ("$x = 0", "assert($x = 0)"),
    ("$x .= \"\"", "assert($x .= '')"),
    ("$x += 1", "assert($x += 1)"),
    ("$x ??= 5", "assert($x ??= 5)"),
    ("0.1 + 1e20 + 1.0 === 0", "assert(0.1 + 1.0E+20 + 1.0 === 0)"),
    ("0x1F === 0b11", "assert(31 === 3)"),
    ("0o17 === 017", "assert(15 === 15)"),
    ("1_000_000 === 1", "assert(1000000 === 1)"),
    ("__LINE__ === 0", "assert(__LINE__ === 0)"),
    ("__FILE__ . __DIR__ . __FUNCTION__ . __CLASS__ . __METHOD__ . __NAMESPACE__", "assert(__FILE__ . __DIR__ . __FUNCTION__ . __CLASS__ . __METHOD__ . __NAMESPACE__)"),
    ("true === FALSE", "assert(true === FALSE)"),
    ("NULL === Null", "assert(NULL === Null)"),
    ("new K() === null", "assert(new K() === null)"),
    ("new K === null", "assert(new K() === null)"),
    ("new $cls(1)", "assert(new $cls(1))"),
    ("print 0", "assert(print 0)"),
    ("-1 === 1", "assert(-1 === 1)"),
    ("1.5e3 === 0 || 0.0 === 1 || 1.0e-10 === 0 || -0.0 === 1 || 100000000000000000000.0 === 0", "assert(1500.0 === 0 || 0.0 === 1 || 1.0E-10 === 0 || -0.0 === 1 || 1.0E+20 === 0)"),
    ("0.30000000000000004 === 0.3", "assert(0.3 === 0.3)"),
    ("1/3 === 0", "assert(1 / 3 === 0)"),
    ("7.0 / 2 === 0", "assert(7.0 / 2 === 0)"),
    ("array(1, 2) === [3]", "assert([1, 2] === [3])"),
    ("[...$a] === []", "assert([...$a] === [])"),
    ("[1 => 'a', 'b'] === []", "assert([1 => 'a', 'b'] === [])"),
    ("['a' => 1, ...$b, 2] === []", "assert(['a' => 1, ...$b, 2] === [])"),
    ("f([1, 'k' => 2, ...$arr])", "assert(f([1, 'k' => 2, ...$arr]))"),
    ("f([1, 2, ...$arr, 'k' => 4])", "assert(f([1, 2, ...$arr, 'k' => 4]))"),
    ("f(['k' => 1, 2, ...$arr, 3])", "assert(f(['k' => 1, 2, ...$arr, 3]))"),
    ("f([&$x, 'k' => 2, ...$arr])", "assert(f([&$x, 'k' => 2, ...$arr]))"),
    ("[&$x, 'k' => &$y] === []", "assert([&$x, 'k' => &$y] === [])"),
    ("is_int(\"1\") and !is_string(1)", "assert(is_int('1') && !is_string(1))"),
    ("~$x === 0", "assert(~$x === 0)"),
    ("$x ** 2 === 0", "assert($x ** 2 === 0)"),
    ("2 ** (3 ** 2) === 0 && (2 ** 3) ** 2 === 0", "assert(2 ** 3 ** 2 === 0 && (2 ** 3) ** 2 === 0)"),
    ("-$x ** 2 === 0", "assert(-$x ** 2 === 0)"),
    ("(-$x) ** 2 === 0", "assert((-$x) ** 2 === 0)"),
    ("!$x instanceof stdClass", "assert(!$x instanceof stdClass)"),
    ("$x . 1 + 2 === 0", "assert($x . 1 + 2 === 0)"),
    ("@$a[9] === 5", "assert(@$a[9] === 5)"),
    ("$x instanceof stdClass", "assert($x instanceof stdClass)"),
    ("clone $x === null", "assert(\\clone($x) === null)"),
    ("clone($x) === null", "assert(\\clone($x) === null)"),
    ("new ArrayObject([1]) === null", "assert(new ArrayObject([1]) === null)"),
    ("strlen(...) === null", "assert(strlen(...) === null)"),
    ("$o->m(...) === null", "assert($o->m(...) === null)"),
    ("K::sm(...) === null", "assert(K::sm(...) === null)"),
    ("\"a'b\\\\c\" === \"\\$\"", "assert('a\\'b\\\\c' === '$')"),
    ("\"\\x00\\e\\v\\f\\r\" === \"\"", "assert(\"\\000\\e\\v\\f\\r\" === '')"),
    ("\"\\u{1F600}\" === \"\"", "assert('😀' === '')"),
    ("'single \\' quote \"dq\" \\n' === \"\"", "assert('single \\' quote \"dq\" \\\\n' === '')"),
    ("$x >> 1 << 2 | 4 & 8 ^ 1 === 0", "assert($x >> 1 << 2 | 4 & 8 ^ 1 === 0)"),
    ("!($x > 1)", "assert(!($x > 1))"),
    ("!empty($a) && count($a) > 5", "assert(!empty($a) && count($a) > 5)"),
    ("($x ?? 1) === 2", "assert(($x ?? 1) === 2)"),
    ("$x === 1 ? false : true", "assert($x === 1 ? false : true)"),
    ("($x === 1 ? false : true) ? false : 0", "assert($x === 1 ? false : true ? false : 0)"),
    ("true && (false || $x === 0)", "assert(true && (false || $x === 0))"),
    ("1 - (2 - 3) === 0 and (1 - 2) - 3 === 0", "assert(1 - (2 - 3) === 0 && 1 - 2 - 3 === 0)"),
    ("\"0\" . \"\"", "assert('0')"),
    ("\"a\" . \"b\" . $x", "assert('ab' . $x)"),
    ("$x . \"a\" . \"b\"", "assert($x . 'a' . 'b')"),
    ("1 . 2", "assert('12')"),
    ("1.5 . \"x\"", "assert('1.5x')"),
    ("\"a\" . 1.0", "assert('a1')"),
    ("$f(1)", "assert($f(1))"),
    ("($f)(1)", "assert($f(1))"),
    ("(fn() => 1)()", "assert((fn() => 1)())"),
    ("(function() { return 1; })()", "assert((function () {\n    return 1;\n})())"),
    ("$a[0][1]", "assert($a[0][1])"),
    ("$a[0]->b", "assert($a[0]->b)"),
    ("$o->$p", "assert($o->$p)"),
    ("$o->{'p q'}", "assert($o->{p q})"),
    ("$o->{$p . 'x'}", "assert($o->{$p . 'x'})"),
    ("K::class", "assert(K::class)"),
    ("static::class", "assert(static::class)"),
    ("self::C", "assert(self::C)"),
    ("$o::class", "assert($o::class)"),
    ("new static", "assert(new static())"),
    ("new self(1)", "assert(new self(1))"),
    ("new parent", "assert(new parent())"),
    ("yield 1", "assert(yield 1)"),
    ("yield", "assert(yield )"),
    ("yield $k => $v", "assert(yield $k => $v)"),
    ("yield from $g", "assert(yield from $g)"),
    ("$x |> strlen(...)", "assert($x |> strlen(...))"),
    ("f(a: 1, b: 2)", "assert(f(a: 1, b: 2))"),
    ("f(...$args)", "assert(f(...$args))"),
    ("f(1, ...$args)", "assert(f(1, ...$args))"),
    ("throw new Exception(\"x\")", "assert(throw new Exception('x'))"),
    ("eval('return 1;')", "assert(eval('return 1;'))"),
    ("$x?->a?->b", "assert($x?->a?->b)"),
    ("$x->a->b()->c", "assert($x->a->b()->c)"),
    ("-PHP_INT_MAX - 1", "assert(-PHP_INT_MAX - 1)"),
    ("PHP_INT_MIN", "assert(PHP_INT_MIN)"),
    ("1e100", "assert(1.0E+100)"),
    ("-1.5", "assert(-1.5)"),
    ("0.00001", "assert(1.0E-5)"),
    ("123456789012345678", "assert(123456789012345678)"),
    ("9223372036854775808", "assert(9.2233720368548E+18)"),
    ("\"\\\\\"", "assert('\\\\')"),
    ("'\\\\'", "assert('\\\\')"),
    ("\"\\$x\"", "assert('$x')"),
    ("\"tab\\there\"", "assert(\"tab\\there\")"),
    ("<<<EOT\nhi $s\nEOT\n", "assert(\"hi $s\")"),
    ("<<<'EOT'\nraw\nEOT\n", "assert('raw')"),
];

/// Verifies every expression of the table prints as php-src prints it.
#[test]
fn descriptions_match_php_src() {
    let mut mismatches = Vec::new();
    for (expression, expected) in PHP_DESCRIPTIONS {
        let Ok(actual) = std::panic::catch_unwind(|| description(expression)) else {
            mismatches.push(format!("{expression}\n  does not parse"));
            continue;
        };
        if actual != *expected {
            mismatches.push(format!("{expression}\n  expected: {expected}\n  actual:   {actual}"));
        }
    }
    assert!(mismatches.is_empty(), "{} mismatches:\n{}", mismatches.len(), mismatches.join("\n"));
}

/// Verifies a `for` condition list prints as it was written, although the parser moves it to
/// the top of the loop body, and that a written `if (!…) break;` stays in the body.
#[test]
fn for_condition_list_prints_as_written() {
    assert_eq!(
        description("(function () { for (; f(1), $j = 2, $i < 2; $i++) { echo 1; } for (;;) { if (!$i) { break; } } })()"),
        "assert((function () {\n    for (; f(1), $j = 2, $i < 2; $i++) {\n        echo 1;\n    }\n    \
         for (;;) {\n        if (!$i) {\n            break;\n        }\n    }\n})())"
    );
}

/// Verifies a named argument gets a named description, as mixing would be an error.
#[test]
fn named_argument_gets_a_named_description() {
    let args = assert_call_args("assertion: $x > 1");
    match &args[1].kind {
        ExprKind::NamedArg { name, value } => {
            assert_eq!(name, "description");
            assert!(matches!(&value.kind, ExprKind::StringLiteral(m) if m == "assert(assertion: $x > 1)"));
        }
        other => panic!("expected a named description, got {other:?}"),
    }
}

/// Verifies a call that already has a description is left alone.
#[test]
fn explicit_description_is_kept() {
    let args = assert_call_args("$x, 'mine'");
    assert_eq!(args.len(), 2);
    assert!(matches!(&args[1].kind, ExprKind::StringLiteral(m) if m == "mine"));
}

/// Verifies a lone spread is php-src's compile error, and a qualified name is an ordinary call.
#[test]
fn spread_is_refused_and_qualified_calls_are_ordinary() {
    let tokens = crate::syntax::lexer::tokenize("<?php assert(...$args);").expect("tokenize");
    let error = crate::syntax::parser::parse(&tokens).expect_err("spread");
    assert_eq!(error.message, "Cannot use positional argument after argument unpacking");

    let tokens = crate::syntax::lexer::tokenize("<?php \\Ns\\assert(false);").expect("tokenize");
    let program = crate::syntax::parser::parse(&tokens).expect("parse");
    let StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { args, .. }, .. }) = &program[0].kind else {
        panic!("expected a call");
    };
    assert_eq!(args.len(), 1);
}

/// Verifies `function assert()` is refused in a namespace too.
#[test]
fn custom_assert_function_is_refused() {
    let tokens = crate::syntax::lexer::tokenize("<?php namespace N; function assert($x) {}").expect("tokenize");
    let error = crate::syntax::parser::parse(&tokens).expect_err("custom assert");
    assert_eq!(
        error.message,
        "Defining a custom assert() function is not allowed, as the function has special semantics"
    );
}

/// Returns the argument counts of the top-level expression-statement calls of `source`, looking
/// inside a braced namespace.
fn call_arg_counts(source: &str) -> Vec<usize> {
    let tokens = crate::syntax::lexer::tokenize(source).expect("tokenize");
    let program = crate::syntax::parser::parse(&tokens).expect("parse");
    program
        .iter()
        .flat_map(|stmt| match &stmt.kind {
            StmtKind::NamespaceBlock { body, .. } => body.clone(),
            _ => vec![stmt.clone()],
        })
        .filter_map(|stmt| match stmt.kind {
            StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { args, .. }, .. }) => Some(args.len()),
            _ => None,
        })
        .collect()
}

/// Verifies `use function` imports decide which unqualified calls are `assert()`, as php-src
/// does: an alias of `assert` gets the description, an alias `assert` of another function does
/// not, and every namespace declaration starts with no imports.
#[test]
fn function_imports_decide_which_calls_are_assert() {
    let counts = call_arg_counts(
        "<?php\nnamespace A;\nuse function strlen as assert;\nassert('abc');\n\
         namespace B;\nassert($x);\nuse function \\assert as check, Other\\assert as other;\ncheck($x);\nother($x);\n",
    );
    assert_eq!(counts, vec![1, 2, 2, 1]);
    let counts = call_arg_counts(
        "<?php\nnamespace A {\nuse function strlen as assert;\nassert('abc');\n}\nnamespace B {\nassert($x);\n}\n",
    );
    assert_eq!(counts, vec![1, 2]);
}

/// Verifies an aliased call gets php-src's `assert(...)` description, whatever its written name.
#[test]
fn aliased_assert_is_described_as_assert() {
    let tokens = crate::syntax::lexer::tokenize("<?php\nuse function assert as check;\ncheck(1 > 2);\n").expect("tokenize");
    let program = crate::syntax::parser::parse(&tokens).expect("parse");
    let StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { args, .. }, .. }) = &program[1].kind else {
        panic!("expected the check() call");
    };
    assert!(matches!(&args[1].kind, ExprKind::StringLiteral(m) if m == "assert(1 > 2)"));
}

/// Verifies an `assert()` in another's argument prints without its own generated description,
/// since php-src compiles the outer call first.
#[test]
fn nested_assert_prints_without_its_description() {
    assert_eq!(description("!assert(true)"), "assert(!assert(true))");
    assert_eq!(description("assert(false, 'inner') && true"), "assert(assert(false, 'inner') && true)");
    let args = assert_call_args("assertion: !assert(assertion: true)");
    assert!(matches!(&args[1].kind, ExprKind::NamedArg { value, .. }
        if matches!(&value.kind, ExprKind::StringLiteral(m) if m == "assert(assertion: !assert(assertion: true))")));
}

/// Verifies a written two-argument call inside an interpolated part keeps both arguments in the
/// description, although the tokens of that part share one span.
#[test]
fn interpolated_call_keeps_its_arguments() {
    assert_eq!(
        description("\"a{$o->label(f(1, 'x'))}b\" === 'z'"),
        "assert(\"a{$o->label(f(1, 'x'))}b\" === 'z')"
    );
}

/// Verifies deeply nested assertions are described in linear time: each level prints its argument
/// once, so 200 levels finish at once and the outer description omits every inner one.
#[test]
fn deeply_nested_asserts_are_described_once() {
    let mut expression = String::from("true");
    for _ in 0..200 {
        expression = format!("assert({expression})");
    }
    let started = std::time::Instant::now();
    assert_eq!(description(&expression), format!("assert({expression})"));
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "took {:?}", started.elapsed());
}
