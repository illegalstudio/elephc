//! Purpose:
//! End-to-end tests for the `$syntax_only` and `$callable_name` arguments of `is_callable()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was recorded with PHP 8.5.10.
//! - The heap tests fail when a name, a boxed value or an eval class name is not released.

use crate::support::*;

/// The values of the two table tests: each is checked fully, then with `$syntax_only`.
const PROBES: &str = r#"
function f() {}
class A { public function m() {} private function p() {} public static function s() {} public function __invoke() {} }
class B { public function __call($n, $a) {} }
class C {}
$a = new A;
$n = '';
foreach (['f', '', 'nope', 'A::s', 1, 1.5, null, true, [], [1, 2], ['A', 's'], ['Nope', 'x'], [$a, 'm'], [$a, 'p'], [$a, 'parent::m'], [new B, 'any'], [$a], [$a, 1], ['a', 'b', 'c'], ['x' => $a, 'y' => 'm'], [1 => 'm', 0 => $a], ['', ''], $a, new C] as $v) {
    $r = is_callable($v, false, $n);
    echo $r ? 'T' : 'F', '[', $n, ']';
    $r = is_callable($v, true, $n);
    echo $r ? 'T' : 'F', '[', $n, "]\n";
}
"#;

/// What PHP prints for `PROBES`.
const PROBES_OUTPUT: &str = "T[f]T[f]
F[]T[]
F[nope]T[nope]
T[A::s]T[A::s]
F[1]F[1]
F[1.5]F[1.5]
F[]F[]
F[1]F[1]
F[Array]F[Array]
F[Array]F[Array]
T[A::s]T[A::s]
F[Nope::x]T[Nope::x]
T[A::m]T[A::m]
F[A::p]T[A::p]
F[A::parent::m]T[A::parent::m]
T[B::any]T[B::any]
F[Array]F[Array]
F[Array]F[Array]
F[Array]F[Array]
F[Array]F[Array]
T[A::m]T[A::m]
F[::]T[::]
T[A::__invoke]T[A::__invoke]
F[C::__invoke]F[C::__invoke]
";

/// Verifies the answer and the name of each kind of boxed value, without a heap leak.
#[test]
fn test_is_callable_syntax_only_and_name_of_mixed_values() {
    let out = compile_and_run_with_heap_debug(&format!("<?php{PROBES}"));
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, PROBES_OUTPUT);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `eval()` gives the same answers and releases the cells it reads.
#[test]
fn test_eval_is_callable_syntax_only_and_name_of_mixed_values() {
    let source = PROBES.replace('\\', "\\\\").replace('\'', "\\'");
    let out = compile_and_run_with_heap_debug(&format!("<?php eval($argc > 0 ? '{source}' : '');"));
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, PROBES_OUTPUT);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies values whose type is known at compile time, with a flag known only at run time.
#[test]
fn test_is_callable_arguments_with_static_value_types() {
    let out = compile_and_run(
        r#"<?php
namespace N;
final class Inv { public function __invoke(int $x) { return $x; } }
class A { public function m() {} public static function s() {} }
function g() {}
function iter(iterable $i, bool $so) { $n = ''; $r = \is_callable($i, $so, $n); echo $r ? 'T' : 'F', $n, '|'; }
function declared(callable $c, bool $so) { $n = ''; $r = \is_callable($c, $so, $n); echo $r ? 'T' : 'F', $n, '|'; }
$n = null;
foreach ([0, 1] as $flag) {
    $so = $argc - 1 + $flag > 0;
    echo is_callable('N\g', $so, $n) ? 'T' : 'F', $n, '|';
    echo is_callable('nope', $so, $n) ? 'T' : 'F', $n, '|';
    echo is_callable(12, $so, $n) ? 'T' : 'F', $n, '|';
    echo is_callable([1, 2], $so, $n) ? 'T' : 'F', $n, '|';
    echo is_callable(['N\A', 'zz'], $so, $n) ? 'T' : 'F', $n, '|';
    echo is_callable([new A, 'zz'], $so, $n) ? 'T' : 'F', $n, '|';
    echo is_callable([1 => 'y', 0 => 'x'], $so, $n) ? 'T' : 'F', $n, '|';
    echo is_callable(new Inv, $so, $n) ? 'T' : 'F', $n, '|';
    echo is_callable(new A, $so, $n) ? 'T' : 'F', $n, '|';
    iter([new A, 'm'], $so);
    iter(['a', 'b', 'c'], $so);
    iter(new \ArrayIterator([1]), $so);
    declared('strlen', $so);
    declared([new A, 'm'], $so);
    declared(new Inv, $so);
    echo "\n";
}
"#,
    );
    let common = "TN\\Inv::__invoke|FN\\A::__invoke|TN\\A::m|FArray|FArrayIterator::__invoke|Tstrlen|TN\\A::m|TN\\Inv::__invoke|\n";
    assert_eq!(
        out,
        format!(
            "TN\\g|Fnope|F12|FArray|FN\\A::zz|FN\\A::zz|Fx::y|{common}\
TN\\g|Tnope|F12|FArray|TN\\A::zz|TN\\A::zz|Tx::y|{common}"
        )
    );
}

/// Verifies closures are named after the function they run.
#[test]
fn test_is_callable_names_closures_after_their_function() {
    let out = compile_and_run(
        r#"<?php
class A { public function m() {} public static function s() {} }
class B extends A {}
function f() {}
$n = '';
is_callable(function () {}, false, $n);
echo str_starts_with($n, '{closure:') && str_ends_with($n, ':6}') ? 'closure' : $n, '|';
is_callable(f(...), false, $n); echo $n, '|';
is_callable((new B)->m(...), false, $n); echo $n, '|';
is_callable(A::s(...), false, $n); echo $n, '|';
is_callable(strlen(...), false, $n); echo $n, '|';
is_callable([function () {}, '__invoke'], true, $n); echo $n;
"#,
    );
    assert_eq!(out, "closure|f|A::m|A::s|strlen|Closure::__invoke");
}

/// Verifies the same names in `eval()`, where the declaring class is an eval or compiled one.
#[test]
fn test_eval_is_callable_names_closures_after_their_function() {
    let out = compile_and_run(
        r#"<?php
class Native { public function nm() {} public static function ns() {} }
eval($argc > 0 ? '
class A { public function m() {} public static function s() {} public function __invoke() {} }
class B extends A {}
class D extends Native {}
function f() {}
$n = "";
is_callable(function () {}, false, $n);
echo str_starts_with($n, "{closure:") && str_ends_with($n, ":7}") ? "closure" : $n, "|";
is_callable(f(...), false, $n); echo $n, "|";
is_callable((new B)->m(...), false, $n); echo $n, "|";
is_callable(B::s(...), false, $n); echo $n, "|";
is_callable((new D)->nm(...), false, $n); echo $n, "|";
is_callable(strlen(...), false, $n); echo $n, "|";
is_callable(Closure::fromCallable(new B), false, $n); echo $n, "|";
is_callable([function () {}, "__invoke"], true, $n); echo $n;
' : '');
"#,
    );
    assert_eq!(out, "closure|f|A::m|A::s|Native::nm|strlen|A::__invoke|Closure::__invoke");
}

/// Verifies compiled code names an object whose class was declared by `eval()`.
#[test]
fn test_is_callable_names_an_eval_class_object() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Base { public function m() {} }
function name_of(mixed $v): string { $n = ''; is_callable($v, false, $n); return $n; }
$o = eval($argc > 0 ? 'class Made extends Base { public function __invoke() {} } return new Made;' : '');
echo name_of($o), '|', name_of([$o, 'm']), '|', name_of(new Base);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "Made::__invoke|Made::m|Base::__invoke");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `$callable_name` reaches every kind of variable, the checked value included, and
/// that named arguments may leave `$syntax_only` out.
#[test]
fn test_is_callable_name_is_assigned_to_every_storage() {
    let out = compile_and_run(
        r#"<?php
class A { public function m() {} }
function by_ref(mixed $v, ?string &$out): bool { return is_callable($v, callable_name: $out); }
function remembered($v) { static $last; $previous = $last; is_callable($v, false, $last); return $previous; }
function in_global($v) { global $g; is_callable($v, false, $g); }
$same = 'strlen'; echo is_callable($same, false, $same) ? 'T' : 'F', $same, '|';
$pair = [new A, 'm']; echo is_callable($pair, false, $pair) ? 'T' : 'F', $pair, '|';
$t = 'keep'; echo by_ref('nope', $t) ? 'T' : 'F', $t, '|';
$c = function ($v) use (&$t) { return is_callable($v, true, $t); };
echo $c('hey') ? 'T' : 'F', $t, '|';
remembered('one'); echo remembered('two'), '|';
$g = null; in_global('three'); echo $g, '|';
echo is_callable(callable_name: $q, value: 'trim') ? 'T' : 'F', $q, '|';
echo is_callable(syntax_only: true, value: 'nope') ? 'T' : 'F';
"#,
    );
    assert_eq!(out, "Tstrlen|TA::m|Fnope|They|one|three|Ttrim|T");
}

/// Verifies a name longer than the scratch buffer, a name with a NUL byte and repeated calls.
#[test]
fn test_is_callable_name_sizes_and_repeated_calls() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { public function m() {} }
$long = str_repeat('ab', 50000);
is_callable($long, false, $n); echo strlen($n), ' ', crc32($n) === crc32($long) ? 'same' : 'other', "\n";
is_callable([$long, $long], false, $n); echo strlen($n), ' ', substr($n, 99998, 6), "\n";
is_callable("a\0b", false, $n); echo bin2hex($n), "\n";
for ($i = 0; $i < 200; $i++) {
    is_callable([new A, 'm' . $i], false, $n);
    is_callable($i, false, $n);
    is_callable($i . 'x', true, $n);
    is_callable(function () {}, false, $n);
    is_callable(new A, false, $n);
}
echo $n;
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "100000 same\n200002 ab::ab\n610062\nA::__invoke");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `is_callable` called through a callable takes the value and `$syntax_only`.
#[test]
fn test_is_callable_through_a_callable_takes_two_arguments() {
    let out = compile_and_run(
        r#"<?php
echo count(array_filter(['strlen', 'nope', 'trim'], 'is_callable')), '|';
foreach (array_map('is_callable', ['strlen', 'nope', 3]) as $r) { echo $r ? 'T' : 'F'; }
$fc = is_callable(...);
echo '|', $fc('nope') ? 'T' : 'F', $fc('nope', true) ? 'T' : 'F', $fc(3, true) ? 'T' : 'F';
echo '|', call_user_func('is_callable', 'nope', true) ? 'T' : 'F';
"#,
    );
    assert_eq!(out, "2|TFF|FTF|T");
}
