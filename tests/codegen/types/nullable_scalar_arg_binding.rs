//! Purpose:
//! End-to-end coverage for binding a runtime-typed (`mixed` or merged-union) argument to a
//! declared nullable scalar or scalar-union parameter (`?string`, `?int`, `int|float`, ...).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` 8.5 stdout; `__FILE__` is replaced so the "called in"
//!   path is stable, and deprecations go through an error handler printing their line.
//! - Values are routed through a `mixed` helper so the checker cannot decide the binding.

use super::*;

/// A `mixed` or merged-union argument bound to `?string` (and `string|int|null`) converts as PHP
/// binds it: a `Stringable` object through `__toString()`, a number or bool to its string, `null`
/// kept; a plain object or array throws the `TypeError` naming `?string`.
#[test]
fn test_mixed_args_bind_to_nullable_string_like_php() {
    let out = compile_and_run(
        r#"<?php
class Name { function __toString(): string { return "name"; } }
class Plain {}
function box(mixed $v): mixed { return $v; }
function show(TypeError $e): void { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
function g(?string $s) { var_dump($s); }
function u(string|int|null $s) { var_dump($s); }
$name = box(new Name());
g($name); u($name);
g(box(2)); g(box(2.0)); g(box(1.5)); g(box(true)); g(box(false)); g(box(null)); g(box("x"));
g(s: $name);
try { g(box(new Plain())); } catch (TypeError $e) { show($e); }
try { g(box([1])); } catch (TypeError $e) { show($e); }
$merged = $argc > 9 ? 1 : new Name();
g($merged);
$merged = $argc > 9 ? 1 : new Plain();
try { g($merged); } catch (TypeError $e) { show($e); }
"#,
    );
    assert_eq!(
        out,
        "string(4) \"name\"\nstring(4) \"name\"\nstring(1) \"2\"\nstring(1) \"2\"\nstring(3) \"1.5\"\nstring(1) \"1\"\nstring(0) \"\"\nNULL\nstring(1) \"x\"\nstring(4) \"name\"\ng(): Argument #1 ($s) must be of type ?string, Plain given, called in F on line 12\ng(): Argument #1 ($s) must be of type ?string, array given, called in F on line 13\nstring(4) \"name\"\ng(): Argument #1 ($s) must be of type ?string, Plain given, called in F on line 17\n"
    );
}

/// `?int`, `?float` and `?bool` convert a runtime-typed argument with PHP's numeric-string,
/// precision-deprecation (reported at the parameter's line) and range rules, and keep `null`.
#[test]
fn test_mixed_args_bind_to_nullable_int_float_bool_like_php() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $msg, string $file, int $line): bool { echo "[$line] $msg\n"; return true; });
function box(mixed $v): mixed { return $v; }
function show(TypeError $e): void { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
function gi(?int $v) { var_dump($v); }
function gf(?float $v) { var_dump($v); }
function gb(?bool $v) { var_dump($v); }
foreach (["42", " 12", "12 ", "1e3", "1.5", 2.5, true, null, 7] as $v) { gi(box($v)); }
foreach (["abc", "12abc", "", 1e20, NAN, [1]] as $v) { try { gi(box($v)); } catch (TypeError $e) { show($e); } }
foreach (["1.5", "7", 3, true, null] as $v) { gf(box($v)); }
try { gf(box("abc")); } catch (TypeError $e) { show($e); }
foreach (["0", "", "abc", 0, 2.5, null] as $v) { gb(box($v)); }
try { gb(box([])); } catch (TypeError $e) { show($e); }
"#,
    );
    assert_eq!(
        out,
        "int(42)\nint(12)\nint(12)\nint(1000)\n[5] Implicit conversion from float-string \"1.5\" to int loses precision\nint(1)\n[5] Implicit conversion from float 2.5 to int loses precision\nint(2)\nint(1)\nNULL\nint(7)\ngi(): Argument #1 ($v) must be of type ?int, string given, called in F on line 9\ngi(): Argument #1 ($v) must be of type ?int, string given, called in F on line 9\ngi(): Argument #1 ($v) must be of type ?int, string given, called in F on line 9\ngi(): Argument #1 ($v) must be of type ?int, float given, called in F on line 9\ngi(): Argument #1 ($v) must be of type ?int, float given, called in F on line 9\ngi(): Argument #1 ($v) must be of type ?int, array given, called in F on line 9\nfloat(1.5)\nfloat(7)\nfloat(3)\nfloat(1)\nNULL\ngf(): Argument #1 ($v) must be of type ?float, string given, called in F on line 11\nbool(false)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\nNULL\ngb(): Argument #1 ($v) must be of type ?bool, array given, called in F on line 13\n"
    );
}

/// A scalar union picks the member PHP selects for a non-exact value: int, float, string, bool in
/// that order, a numeric string by its spelling for `int|float`, and a float outside the int range
/// falling through to the next member.
#[test]
fn test_mixed_args_pick_the_php_scalar_union_member() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $msg, string $file, int $line): bool { echo "[$line] $msg\n"; return true; });
class Name { function __toString(): string { return "name"; } }
function box(mixed $v): mixed { return $v; }
function show(TypeError $e): void { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
function is_(int|string $v) { var_dump($v); }
function ib(int|bool $v) { var_dump($v); }
function fs(float|string $v) { var_dump($v); }
function nf(int|float $v) { var_dump($v); }
function sb(string|bool|null $v) { var_dump($v); }
function sf(string|false $v) { var_dump($v); }
foreach ([2.5, 2.0, 1e20, true, "x", 5] as $v) { is_(box($v)); }
foreach ([1e20, "1.5", "abc", "", 3.0] as $v) { ib(box($v)); }
foreach ([true, 5, "7", new Name()] as $v) { fs(box($v)); }
foreach (["7", "1.5", "1e3", " 7", true, 2.5] as $v) { nf(box($v)); }
foreach (["x", "", new Name()] as $v) { try { nf(box($v)); } catch (TypeError $e) { show($e); } }
foreach ([2.5, 3, null, true, new Name()] as $v) { sb(box($v)); }
foreach ([false, true, 3] as $v) { sf(box($v)); }
try { sf(box(null)); } catch (TypeError $e) { show($e); }
"#,
    );
    assert_eq!(
        out,
        "[6] Implicit conversion from float 2.5 to int loses precision\nint(2)\nint(2)\nstring(7) \"1.0E+20\"\nint(1)\nstring(1) \"x\"\nint(5)\nbool(true)\n[7] Implicit conversion from float-string \"1.5\" to int loses precision\nint(1)\nbool(true)\nbool(false)\nint(3)\nfloat(1)\nfloat(5)\nstring(1) \"7\"\nstring(4) \"name\"\nint(7)\nfloat(1.5)\nfloat(1000)\nint(7)\nint(1)\nfloat(2.5)\nnf(): Argument #1 ($v) must be of type int|float, string given, called in F on line 16\nnf(): Argument #1 ($v) must be of type int|float, string given, called in F on line 16\nnf(): Argument #1 ($v) must be of type int|float, Name given, called in F on line 16\nstring(3) \"2.5\"\nstring(1) \"3\"\nNULL\nbool(true)\nstring(4) \"name\"\nbool(false)\nstring(1) \"1\"\nstring(1) \"3\"\nsf(): Argument #1 ($v) must be of type string|false, null given, called in F on line 19\n"
    );
}

/// Methods, static methods, promoted constructor parameters (named and positional), closures,
/// arrow functions and spread calls bind the same way, and a throwing `__toString()` propagates.
#[test]
fn test_nullable_scalar_binding_covers_methods_constructors_and_closures() {
    let out = compile_and_run(
        r#"<?php
class Name { function __toString(): string { return "name"; } }
class Boom { function __toString(): string { throw new RuntimeException("boom"); } }
function box(mixed $v): mixed { return $v; }
function show(Throwable $e): void { echo get_class($e), ": ", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
class M {
    function m(?string $s) { var_dump($s); }
    static function sm(?int $i) { var_dump($i); }
    function __construct(public ?string $p = null, public int|float $n = 0) {}
}
(new M())->m(box(new Name()));
M::sm(box("9"));
$o = new M(box(new Name()), box("2.5")); var_dump($o->p, $o->n);
$o = new M(n: box("8"), p: box(77)); var_dump($o->p, $o->n);
$f = function (?string $s) { var_dump($s); };
$f(box(5));
$a = fn(?float $x) => $x;
var_dump($a(box("3")));
$args = [box(new Name())];
(new M())->m(...$args);
try { M::sm(box("x")); } catch (TypeError $e) { show($e); }
try { new M(box([])); } catch (TypeError $e) { show($e); }
try { (new M())->m(box(new Boom())); } catch (RuntimeException $e) { show($e); }
try { $f(box(new M())); } catch (TypeError $e) { show($e); }
"#,
    );
    assert_eq!(
        out,
        "string(4) \"name\"\nint(9)\nstring(4) \"name\"\nfloat(2.5)\nstring(2) \"77\"\nint(8)\nstring(1) \"5\"\nfloat(3)\nstring(4) \"name\"\nTypeError: M::sm(): Argument #1 ($i) must be of type ?int, string given, called in F on line 21\nTypeError: M::__construct(): Argument #1 ($p) must be of type ?string, array given, called in F on line 22\nRuntimeException: boom\nTypeError: {closure:F:15}(): Argument #1 ($s) must be of type ?string, M given, called in F on line 24\n"
    );
}

/// Under `strict_types=1` only an exact member (or `null` when declared) passes, plus PHP's single
/// `int`-to-`float` widening; everything else throws, named and static calls included.
#[test]
fn test_strict_types_nullable_scalar_binding_accepts_exact_members_only() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
class Name { function __toString(): string { return "name"; } }
function box(mixed $v): mixed { return $v; }
function show(TypeError $e): void { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
function g(?string $s) { var_dump($s); }
function gi(?int $s) { var_dump($s); }
function gf(?float $s) { var_dump($s); }
function nf(int|float|null $s) { var_dump($s); }
class M { static function sm(?int $i) { var_dump($i); } }
g(box("x")); g(box(null)); gf(box(1)); gf(box(1.5)); nf(box(1)); nf(box(2.5)); gi(box(3));
foreach ([1, new Name(), true] as $v) { try { g(box($v)); } catch (TypeError $e) { show($e); } }
foreach (["5", 2.5] as $v) { try { gi(box($v)); } catch (TypeError $e) { show($e); } }
try { gi(s: box("5")); } catch (TypeError $e) { show($e); }
try { M::sm(box(2.5)); } catch (TypeError $e) { show($e); }
try { nf(box("7")); } catch (TypeError $e) { show($e); }
"#,
    );
    assert_eq!(
        out,
        "string(1) \"x\"\nNULL\nfloat(1)\nfloat(1.5)\nint(1)\nfloat(2.5)\nint(3)\ng(): Argument #1 ($s) must be of type ?string, int given, called in F on line 12\ng(): Argument #1 ($s) must be of type ?string, Name given, called in F on line 12\ng(): Argument #1 ($s) must be of type ?string, true given, called in F on line 12\ngi(): Argument #1 ($s) must be of type ?int, string given, called in F on line 13\ngi(): Argument #1 ($s) must be of type ?int, float given, called in F on line 13\ngi(): Argument #1 ($s) must be of type ?int, string given, called in F on line 14\nM::sm(): Argument #1 ($i) must be of type ?int, float given, called in F on line 15\nnf(): Argument #1 ($s) must be of type int|float|null, string given, called in F on line 16\n"
    );
}

/// Converted, retained, refused and `__toString()`-throwing bindings release every box, string
/// and sibling argument under heap debugging, for positional, named, spread, method, static and
/// constructor calls, in both null representations.
#[test]
fn test_nullable_scalar_binding_releases_every_value() {
    let source = r#"<?php
class S { function __toString(): string { return str_repeat("s", 40); } }
class T { function __toString(): string { throw new Exception("boom"); } }
class N {}
function box(mixed $v): mixed { return $v; }
function g(?string $s, array $a) { return $s === null ? "null" : strlen($s); }
function gi(?int $i, array $a) { return $i === null ? "null" : $i; }
function u(int|string|null $v, array $a) { return gettype($v); }
function nf(int|float $v, array $a) { return gettype($v); }
class M { function m(?string $s) { return strlen((string) $s); } static function sm(?int $i) { return $i; }
  function __construct(public ?string $p = null) {} }
for ($i = 0; $i < 3; $i++) {
    echo g(box(new S()), [str_repeat("a", 40)]), " ";
    echo g(box(str_repeat("x", 50)), [1]), " ";
    echo g(box(null), [1]), " ";
    echo g(box(12345), [1]), " ";
    echo gi(box("42"), [str_repeat("a", 40)]), " ";
    echo gi(box(null), [1]), " ";
    echo u(box(2.5e30), [1]), " ";
    echo nf(box("7"), [1]), " ";
    echo (new M())->m(box(new S())), " ", M::sm(box("9")), " ";
    $o = new M(box(new S())); echo strlen($o->p), " ";
    $o = new M(p: box(77)); echo $o->p, " ";
    try { g(box(new T()), [str_repeat("b", 40)]); } catch (Exception $e) { echo $e->getMessage(), " "; }
    try { g(box(new N()), [str_repeat("c", 40)]); } catch (TypeError $e) { echo "TE "; }
    try { gi(box("abc"), [str_repeat("c", 40)]); } catch (TypeError $e) { echo "TE "; }
    try { gi(a: [str_repeat("c", 40)], i: box([1])); } catch (TypeError $e) { echo "TE "; }
    try { nf(box("x"), [str_repeat("c", 40)]); } catch (TypeError $e) { echo "TE "; }
    $args = [box(new S()), [str_repeat("q", 40)]];
    echo g(...$args), " ";
    try { $bad = [box(new N()), [str_repeat("q", 40)]]; g(...$bad); } catch (TypeError $e) { echo "TE"; }
    echo "\n";
}
"#;
    let expected = "40 50 null 5 42 null string integer 40 9 40 77 boom TE TE TE TE 40 TE\n40 50 null 5 42 null string integer 40 9 40 77 boom TE TE TE TE 40 TE\n40 50 null 5 42 null string integer 40 9 40 77 boom TE TE TE TE 40 TE\n";
    for output in [compile_and_run_with_heap_debug(source), compile_and_run_with_heap_debug_tagged(source)] {
        assert!(output.success, "{}", output.stderr);
        assert_eq!(output.stdout, expected);
        assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
    }
}
