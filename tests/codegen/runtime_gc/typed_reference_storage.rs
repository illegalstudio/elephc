//! Purpose:
//! Verifies that a local shared through a boxed reference never reaches a typed by-reference
//! parameter as a raw word: the program is refused, or it matches PHP without leaking.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Refusals run the real CLI, because the final frame storage is only known during lowering.
//! - Accepted programs assert a clean heap summary; the miscompiled ones leaked a box or crashed.

use crate::support::*;

/// Declarations shared by the refused fixtures.
const CALLEES: &str = r#"<?php
class Counter {
    public $slot;
    public function __construct(int &$a) { $a += 2; }
    public function add(int &$a): void { $a += 2; }
    public static function bump(int &$a): void { $a += 2; }
}
function inc(int &$a): void { $a += 2; }
function half(float &$a): void { $a += 1.5; }
function extend(string &$a): void { $a .= "z"; }
function flip(bool &$a): void { $a = !$a; }
function maybe(?int &$a): void { $a = 5; }
function push(array<int> &$a): void { $a[] = 5; }
function put(array<string, int> &$a): void { $a["q"] = 5; }
function walk(iterable &$a): void { foreach ($a as $v) { echo $v; } }
function &same(int &$a) { return $a; }
function keep(int &$a): callable { return function () use (&$a) { return ++$a; }; }
"#;

/// Asserts that every body is refused, naming the variable and the parameter type.
fn assert_refused(cases: &[(&str, &str)]) {
    for (body, ty) in cases {
        let source = format!("{CALLEES}function go() {{ {body} }}\nvar_dump(go());\n");
        let error = compile_cli_file_with_flags_expect_failure(&source, &[]);
        let expected = format!("$x cannot bind to the `{ty}` by-reference parameter $a");
        assert!(error.contains(&expected), "expected `{expected}` for: {body}\n{error}");
    }
}

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// An `&$x` array element and a typed by-reference argument conflict in either source order.
#[test]
fn test_reference_element_and_typed_reference_argument_are_refused() {
    assert_refused(&[
        ("$x = 0; $a = [&$x]; inc($x); return $x;", "int"),
        ("$x = 0; inc($x); $a = [&$x]; return $x;", "int"),
        ("$x = 0; $a = ['k' => &$x]; inc($x); return $a['k'];", "int"),
        ("$x = 0; $a = []; $a[0] = &$x; inc($x); return $x;", "int"),
        ("$x = 0; inc($x); return [&$x];", "int"),
        ("$x = 0; for ($i = 0; $i < 3; $i++) { inc($x); $a = [&$x]; } return $x;", "int"),
    ]);
}

/// An `iterable` parameter reads a raw container word: a boxed array read as `null` there.
#[test]
fn test_reference_element_and_iterable_reference_argument_are_refused() {
    assert_refused(&[
        ("$x = [1, 2]; $a = [&$x]; walk($x); return $x;", "iterable"),
        ("$x = [1, 2]; walk($x); $a = [&$x]; return $x;", "iterable"),
    ]);
    assert_clean(
        "<?php function walk(iterable &$a): void { foreach ($a as $v) { echo $v; } } function go() { $x = [1, 2]; walk($x); return count($x); } echo go();",
        "122",
    );
}

/// Every parameter type with a raw payload is covered, not only `int`.
#[test]
fn test_reference_element_conflicts_for_every_raw_parameter_type() {
    assert_refused(&[
        ("$x = 1.0; $a = [&$x]; half($x); return $x;", "float"),
        ("$x = 'a'; $a = [&$x]; extend($x); return $x;", "string"),
        ("$x = false; $a = [&$x]; flip($x); return $x;", "bool"),
        ("$x = 0; $a = [&$x]; maybe($x); return $x;", "int|null"),
        ("$x = [1]; $a = [&$x]; push($x); return $x;", "array<int>"),
        ("$x = ['a' => 1]; $a = [&$x]; put($x); return $x;", "array<string, int>"),
    ]);
}

/// Methods, constructors, closures and named arguments share the check of direct calls.
#[test]
fn test_reference_element_conflicts_on_every_compiled_call_surface() {
    assert_refused(&[
        ("$x = 0; $a = [&$x]; $c = new Counter($x); return $x;", "int"),
        ("$n = 0; $c = new Counter($n); $x = 0; $a = [&$x]; $c->add($x); return $x;", "int"),
        ("$n = 0; $x = 0; $a = [&$x]; $c = 'Counter'; $o = new $c($x); return $x;", "int"),
        ("return Late::make(); }\n\
          class Late extends Counter { public static function make() { \
          $x = 0; $a = [&$x]; $o = new static($x); return $x; }", "int"),
        ("$x = 0; $a = [&$x]; Counter::bump($x); return $x;", "int"),
        ("$x = 0; $a = [&$x]; $f = function (int &$a) { $a += 2; }; $f($x); return $x;", "int"),
        ("$x = 0; $a = [&$x]; inc(a: $x); return $x;", "int"),
        ("$x = 0; $a = [&$x]; $f = inc(...); $f($x); return $x;", "int"),
    ]);
}

/// A callee that keeps the reference used to leave a dangling one, and crash when it was used.
#[test]
fn test_reference_element_conflicts_with_an_escaping_typed_reference() {
    assert_refused(&[
        ("$x = 0; $f = keep($x); $a = [&$x]; $f(); return $x;", "int"),
        ("$x = 0; $a = [&$x]; $f = keep($x); $f(); return $x;", "int"),
        ("$x = 0; $a = [&$x]; $r = &same($x); $r = 4; return $x;", "int"),
    ]);
}

/// The slot can be boxed without an array: by a capture, or by a store of another type.
#[test]
fn test_other_boxed_storage_conflicts_with_a_typed_reference_argument() {
    assert_refused(&[
        ("$x = 0; $f = function () use (&$x) { $x++; }; inc($x); $f(); return $x;", "int"),
        ("$x = 0; inc($x); $x++; return $x;", "int"),
        ("for ($i = 0; $i < 3; $i++) { $x = 'a'; extend($x); echo $x; unset($x); }", "string"),
        ("$x = 1.0; half($x); echo $x; $x = null; return $x;", "float"),
    ]);
}

/// A `string` callee gets a converted copy of a boxed local, which is enough if it only reads.
/// Writing, forwarding, capturing or aliasing the parameter keeps the refusal.
#[test]
fn test_read_only_string_reference_parameter_accepts_boxed_storage() {
    assert_clean(
        r#"<?php
function shared(): string { $x = "ab"; $a = [&$x]; $n = size($x); return $n . $a[0]; }
function size(string &$s): int { if ($s === "") { return 0; } echo $s, "|"; return strlen($s); }
function ignore(string &$s, int $n): int { return $n; }
echo shared(), "|";
for ($i = 0; $i < 2; $i++) { $x = "q"; echo ignore($x, $i), $x; unset($x); }
"#,
        "ab|2ab|0q1q",
    );
    for body in [
        "$s = 'n';",
        "$s[0] = 'n';",
        "extend($s);",
        "$r = &$s; $r = 'n';",
        "$f = function () use (&$s) { $s = 'n'; }; $f();",
        "unset($s);",
        "settype($s, 'string');",
        "if (strlen($s) > 1) { echo $s; } else { $s .= 'n'; }",
    ] {
        let source = format!(
            "{CALLEES}function callee(string &$s): void {{ {body} }}\n\
             function go() {{ $x = 'a'; $a = [&$x]; callee($x); return $x; }}\nvar_dump(go());\n"
        );
        let error = compile_cli_file_with_flags_expect_failure(&source, &[]);
        assert!(
            error.contains("$x cannot bind to the `string` by-reference parameter $s"),
            "not refused for: {body}\n{error}"
        );
    }
}

/// The recoveries the diagnostic names compile, print PHP's result and do not leak.
#[test]
fn test_reference_element_conflict_recoveries_match_php() {
    assert_clean(
        r#"<?php
function inc(mixed &$a): void { $a += 2; }
function before(): int { $x = 0; $a = [&$x]; inc($x); return $x + $a[0]; }
function after(): int { $x = 0; inc($x); $a = [&$x]; $a[0]++; return $x; }
echo before(), after();
"#,
        "43",
    );
    assert_clean(
        r#"<?php
function inc(int &$a): void { $a += 2; }
function go(): int { $x = 0; $a = [&$x]; $t = (int) $x; inc($t); $x = $t; return $a[0]; }
echo go();
"#,
        "2",
    );
}

/// The callee reads a copy taken before the call, so the refusal stays when that copy can be
/// stale (other code ran before the read) or already released (a later argument follows it).
#[test]
fn test_read_only_string_reference_parameter_refuses_a_stale_copy() {
    for source in [
        r#"<?php
function show(string &$s, array $a): void { echo $a["missing"]; echo $s; }
$x = "before";
set_error_handler(function (int $l, string $m) use (&$x): bool { $x = "after"; return true; });
show($x, []);
"#,
        r#"<?php
function show(string &$s, Closure $f): void { $f(); echo $s; }
$x = "before";
$f = function () use (&$x): void { $x = "after"; };
show($x, $f);
"#,
        // Rooting the later argument releases the copy before the call.
        r#"<?php
function show(string &$s, int $n): void { echo $s, $n; }
function go(string $p): void { $x = "bef" . $p; $r = [&$x]; show($x, 5); }
go("ore");
"#,
    ] {
        let error = compile_cli_file_with_flags_expect_failure(source, &[]);
        assert!(
            error.contains("$x cannot bind to the `string` by-reference parameter $s"),
            "not refused for: {source}\n{error}"
        );
    }
}

/// A late-bound constructor still takes a local whose storage matches its parameter.
#[test]
fn test_late_bound_constructor_accepts_matching_reference_storage() {
    assert_clean(
        r#"<?php
class Counter {
    public function __construct(int &$a) { $a += 2; }
    public static function make(): int { $x = 0; $o = new static($x); return $x; }
}
class Late extends Counter {}
function named(string $c): int { $x = 1; $o = new $c($x); return $x; }
echo Late::make(), named("Counter");
"#,
        "23",
    );
}

/// Bindings with matching storage still compile: distinct variables, a plain alias, and
/// parameters whose callee takes the boxed cell itself.
#[test]
fn test_compatible_reference_storage_is_not_refused() {
    assert_clean(
        r#"<?php
class Box { public int $n = 1; }
function inc(int &$a): void { $a += 2; }
function push(array &$a): void { $a[] = 5; }
function swap(Box &$b): void { $b = new Box; $b->n = 7; }
function separate(): int { $x = 0; $y = 1; $a = [&$y]; inc($x); return $x + $a[0]; }
function alias(): int { $x = 0; $r = &$x; inc($x); inc($r); return $x; }
function rows(): int { $x = [1]; $a = [&$x]; push($x); return count($a[0]); }
function object(): int { $x = new Box; $a = [&$x]; swap($x); return $a[0]->n; }
function opaque(callable $f): int { $x = 0; $a = [&$x]; $f($x); return $a[0]; }
echo separate(), alias(), rows(), object(), opaque(function (int &$a) { $a += 2; });
"#,
        "34272",
    );
}

/// A by-reference parameter keeps its caller's raw cell when it is forwarded, even in a body
/// whose branches widen the frame slot that holds the cell pointer.
#[test]
fn test_forwarded_typed_reference_parameter_is_not_refused() {
    assert_clean(
        r#"<?php
class Reader {
    public function read(string $name, bool &$directory): string {
        if ($name === "outer") {
            $data = $this->read("inner", $directory);
            if ($data === "q") { $directory = true; }
            return $data . "1";
        }
        $directory = !$directory;
        return "p";
    }
}
function go(): bool { $r = new Reader; $d = false; echo $r->read("outer", $d); return $d; }
var_dump(go());
"#,
        "p1bool(true)\n",
    );
}
