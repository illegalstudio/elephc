//! Purpose:
//! End-to-end coverage for regular scalar parameters whose check or conversion runs after the
//! whole argument list: they bind the value their argument had when it was evaluated.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` stdout.
//! - Each fixture replaces the argument's variable before the parameter is bound, which used to
//!   free the box the binding reads, and has to leave a clean `--heap-debug` summary.
//! - Values depend on `$argc` and pass through `mixed`, so nothing is bound at compile time.

use super::*;

/// Runs `source` with heap debugging and asserts its stdout and a leak-free exit.
fn assert_output_and_clean_heap(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `mixed` local keeps the value it had when evaluated in positional, named and unpacked calls,
/// and in constructor, method, static, closure, callable and nested calls.
#[test]
fn test_boxed_argument_survives_a_later_write_in_every_call_form() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("ab", $n) : $n; }
function arr(mixed $v): array { return [$v]; }
function reg(string $a, mixed $b) { return "$a|$b"; }
function opt(?string $a, mixed $b) { return "$a|$b"; }
class K {
    public string $r;
    public function __construct(string $a, ?string $b, mixed $c) { $this->r = "$a|$b|$c"; }
    public function m(string $a, mixed $b) { return "$a|$b"; }
    public static function s(?string $a, mixed $b) { return "$a|$b"; }
}
function go(int $n) {
    $x = mk($n); echo reg($x, $x = "new"), " ";
    $x = mk($n); echo opt($x, $x = "new"), " ";
    echo "\n";
    $x = mk($n); echo reg(a: $x, b: $x = "new"), " ";
    $x = mk($n); echo opt($x, b: $x = "new"), "\n";
    $x = mk($n); echo reg($x, ...[$x = "new"]), " ";
    $x = mk($n); echo opt($x, ...arr($x = "new")), " ";
    $x = mk($n); echo reg($x, ...arr($x = "new")), "\n";
    $x = mk($n); $o = new K($x, $x = mk(2), $x = "new"); echo $o->r, " ";
    $x = mk($n); echo $o->m($x, $x = "new"), " ";
    $x = mk($n); echo K::s($x, $x = "new"), "\n";
    $c = function (string $a, mixed $b) { return "$a|$b"; };
    $x = mk($n); echo $c($x, $x = "new"), " ";
    $f = reg(...);
    $x = mk($n); echo $f($x, $x = "new"), " ";
    $x = mk($n); echo reg($x, reg($x, $x = "in")), "\n";
}
go($argc);
$x = mk($argc); echo reg($x, $x = "new"), "\n";
$x = mk($argc); echo opt($x, $x = "new"), "\n";
"#,
        r#"ab|new ab|new 
ab|new ab|new
ab|new ab|new ab|new
ab|abab|new ab|new ab|new
ab|new ab|new ab|ab|in
ab|new
ab|new
"#,
    );
}

/// The same holds for statics, globals, static properties, references, properties and elements.
#[test]
fn test_boxed_argument_survives_a_later_write_to_every_storage() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("ab", $n) : $n; }
function arr(mixed $v): array { return [$v]; }
function reg(string $a, mixed $b) { return "$a|$b "; }
function opt(?string $a, mixed $b) { return "$a|$b "; }
class C { public static mixed $q; public mixed $p; }
function st(int $n) {
    static $x;
    $x = mk($n); echo reg($x, $x = mk(2));
    $x = mk($n); echo opt($x, $x = mk(2));
    $x = mk($n); echo reg(a: $x, b: $x = mk(2));
    $x = mk($n); echo opt(a: $x, b: $x = mk(2));
    $x = mk($n); echo reg($x, ...arr($x = mk(2)));
    $x = mk($n); echo opt($x, ...arr($x = mk(2))), "static\n";
}
function gl(int $n) {
    global $g;
    $g = mk($n); echo reg($g, $g = "new");
    $g = mk($n); echo opt($g, $g = "new");
    $g = mk($n); echo reg(a: $g, b: $g = "new");
    $g = mk($n); echo opt(a: $g, b: $g = "new");
    $g = mk($n); echo reg($g, ...arr($g = "new"));
    $g = mk($n); echo opt($g, ...arr($g = "new")), "global\n";
}
function sp(int $n) {
    C::$q = mk($n); echo reg(C::$q, C::$q = "new");
    C::$q = mk($n); echo opt(C::$q, C::$q = "new");
    C::$q = mk($n); echo reg(a: C::$q, b: C::$q = "new");
    C::$q = mk($n); echo opt(a: C::$q, b: C::$q = "new");
    C::$q = mk($n); echo reg(C::$q, ...arr(C::$q = "new"));
    C::$q = mk($n); echo opt(C::$q, ...arr(C::$q = "new")), "static property\n";
}
function rf(mixed &$r, int $n) {
    $r = mk($n); echo reg($r, $r = "new");
    $r = mk($n); echo opt($r, $r = "new");
    $r = mk($n); echo reg(a: $r, b: $r = "new");
    $r = mk($n); echo opt(a: $r, b: $r = "new");
    $r = mk($n); echo reg($r, ...arr($r = "new"));
    $r = mk($n); echo opt($r, ...arr($r = "new")), "reference\n";
}
function al(int $n) {
    $x = mk($n); $y = &$x;
    echo reg($x, $y = "new");
    $x = mk($n); echo opt($x, $y = "new");
    $x = mk($n); echo reg(a: $x, b: $y = "new"), "alias\n";
}
function pe(int $n) {
    $o = new C();
    $o->p = mk($n); echo reg($o->p, $o->p = "new");
    $o->p = mk($n); echo opt(a: $o->p, b: $o->p = "new");
    $e = [mk($n), 1]; echo reg($e[0], $e[0] = "new");
    $e = [mk($n), 1]; echo opt(a: $e[0], b: $e[0] = "new"), "property, element\n";
}
$g = null;
st($argc); gl($argc); sp($argc); $z = null; rf($z, $argc); al($argc); pe($argc);
"#,
        r#"ab|abab ab|abab ab|abab ab|abab ab|abab ab|abab static
ab|new ab|new ab|new ab|new ab|new ab|new global
ab|new ab|new ab|new ab|new ab|new ab|new static property
ab|new ab|new ab|new ab|new ab|new ab|new reference
ab|new ab|new ab|new alias
ab|new ab|new ab|new ab|new property, element
"#,
    );
}

/// `int`, `float`, `bool`, `?int` and `int|string` parameters bind the value evaluated first too.
#[test]
fn test_numeric_and_union_parameters_read_the_evaluated_value() {
    assert_output_and_clean_heap(
        r#"<?php
function num(int $n): mixed { return $n > 0 ? $n * 1000 : "x"; }
function txt(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function i(int $a, mixed $b) { return json_encode($a) . "|$b "; }
function ni(?int $a, mixed $b) { return json_encode($a) . "|$b "; }
function f(float $a, mixed $b) { return gettype($a) . $a . "|$b "; }
function b(bool $a, mixed $b) { return json_encode($a) . "|$b "; }
function u(int|string $a, mixed $b) { return json_encode($a) . "|$b "; }
function go(int $n) {
    $x = num($n); echo i($x, $x = "new");
    $x = txt($n); echo i($x, $x = "new");
    $x = num($n); echo i(a: $x, b: $x = "new"), "\n";
    $x = num($n); echo ni($x, $x = "new");
    $x = num($n); echo ni(a: $x, b: $x = "new"), "\n";
    $x = num($n); echo f($x, $x = "new");
    $x = txt($n); echo f($x, $x = "new");
    $x = num($n); echo f(a: $x, b: $x = "new"), "\n";
    $x = num($n); echo b($x, $x = "new");
    $x = txt($n); echo b(a: $x, b: $x = "new"), "\n";
    $x = num($n); echo u($x, $x = "new");
    $x = txt($n); echo u(a: $x, b: $x = "new"), "\n";
}
echo ni(num($argc), num($argc)), "\n";
go($argc);
"#,
        r#"1000|1000 
1000|new 12|new 1000|new 
1000|new 1000|new 
double1000|new double12|new double1000|new 
true|new true|new 
1000|new "12"|new 
"#,
    );
}

/// A refused value is still named by its own type, and a refusal or a throwing later argument
/// releases the pinned value.
#[test]
fn test_refusal_or_throw_after_a_later_write_releases_the_argument() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("ab", $n) : $n; }
function box(mixed $v): mixed { return $v; }
function reg(string $a, mixed $b) { return "$a|$b"; }
function opt(?string $a, mixed $b) { return "$a|$b"; }
function boom(mixed &$x) { $x = "new" . mk(2); throw new Exception("boom"); }
function msg(TypeError $e) { return explode(", called", $e->getMessage())[0]; }
function go(int $n) {
    $x = box([mk($n)]); try { echo reg($x, $x = "new"); } catch (TypeError $e) { echo msg($e), " $x\n"; }
    $x = box([mk($n)]); try { echo opt($x, $x = "new"); } catch (TypeError $e) { echo msg($e), "\n"; }
    $x = box([mk($n)]); try { echo reg(a: $x, b: $x = "new"); } catch (TypeError $e) { echo msg($e), " $x\n"; }
    $x = mk($n); try { echo reg($x, boom($x)); } catch (Exception $e) { echo $e->getMessage(), " $x\n"; }
    $x = mk($n); try { echo opt(a: $x, b: boom($x)); } catch (Exception $e) { echo $e->getMessage(), " $x\n"; }
}
go($argc);
"#,
        r#"reg(): Argument #1 ($a) must be of type string, array given new
opt(): Argument #1 ($a) must be of type ?string, array given
reg(): Argument #1 ($a) must be of type string, array given new
boom newabab
boom newabab
"#,
    );
}

/// An earlier parameter's `__toString()` or an omitted `new` default can replace the variable of
/// an argument that is not bound yet.
#[test]
fn test_boxed_argument_survives_user_code_run_while_binding() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("ab", $n) : $n; }
function box(mixed $v): mixed { return $v; }
class W {
    public static mixed $q;
    public function __toString(): string { global $g; $g = mk(3); self::$q = mk(4); return "W"; }
}
class Evil { public function __construct() { global $g; $g = mk(5); W::$q = mk(5); } }
function two(string $a, string $b) { return "$a|$b "; }
function opt(string $a, ?string $b) { return "$a|$b "; }
function def(?string $a, object $o = new Evil()) { return "$a|" . get_class($o) . " "; }
function sdef(string $a, object $o = new Evil()) { return "$a|" . get_class($o) . " "; }
function go(int $n) {
    global $g;
    $w = box(new W());
    $g = mk($n); echo two($w, $g);
    $g = mk($n); echo opt($w, $g);
    $g = mk($n); echo two(b: $g, a: $w);
    $g = mk($n); echo opt(b: $g, a: $w), "\n";
    W::$q = mk($n); echo two($w, W::$q);
    W::$q = mk($n); echo opt($w, W::$q);
    W::$q = mk($n); echo opt(b: W::$q, a: $w), "\n";
    $g = mk($n); echo def($g);
    $g = mk($n); echo sdef($g);
    $g = mk($n); echo def(a: $g);
    W::$q = mk($n); echo def(W::$q);
    W::$q = mk($n); echo sdef(a: W::$q), "\n";
}
$g = null;
go($argc);
"#,
        r#"W|ab W|ab W|ab W|ab 
W|ab W|ab W|ab 
ab|Evil ab|Evil ab|Evil ab|Evil ab|Evil 
"#,
    );
}
