//! Purpose:
//! Regression coverage for a `mixed` or `?Throwable` value reaching the nullable class
//! parameter of a class the compiler provides: `?Throwable $previous` of the throwable
//! constructors and `?DateTimeZone $timezone` of the date classes.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` 8.6 stdout. PHP's `TypeError` for an internal
//!   method has no `called in` suffix and names the class that declares the constructor
//!   (`Exception::__construct()` for a `RuntimeException`).
//! - The compact throwable payload stores the previous object itself, so a boxed operand is
//!   unboxed by the `new` lowering; the heap-debug fixture pins its retain/release balance.

use crate::support::*;

/// Task f760cdb9 repro: untyped constructor parameters without defaults are `mixed`, and
/// forwarding them with `parent::__construct($message, $code, $previous)` or passing a `mixed`
/// to `new Exception(...)` binds `?Throwable` with PHP's runtime check.
#[test]
fn test_mixed_reaches_previous_of_exception_constructors() {
    let out = compile_and_run(
        r#"<?php
class MyEx extends Exception {
    public function __construct($message, $code, $previous) { parent::__construct($message, $code, $previous); }
}
class Deep extends RuntimeException {
    public function __construct($previous) { parent::__construct("deep", 4, $previous); }
}
function mk(mixed $p): Exception { return new Exception("m", 1, $p); }
function mk2(mixed $p): RuntimeException { return new RuntimeException("m", 1, $p); }
$e = new MyEx("boom", 3, new RuntimeException("inner"));
echo $e->getMessage(), " ", $e->getCode(), " ", $e->getPrevious()->getMessage(), "\n";
$e = new MyEx("solo", 1, null);
echo $e->getMessage(), " ", var_export($e->getPrevious(), true), "\n";
try { new MyEx("bad", 1, 5); } catch (TypeError $t) { echo $t->getMessage(), "\n"; }
echo (new Deep(new LogicException("root")))->getPrevious()->getMessage(), "\n";
try { new Deep("text"); } catch (TypeError $t) { echo $t->getMessage(), "\n"; }
echo mk(new LogicException("in"))->getPrevious()->getMessage(), "\n";
echo var_export(mk(null)->getPrevious(), true), "\n";
try { mk("str"); } catch (TypeError $t) { echo $t->getMessage(), "\n"; }
try { mk2([1]); } catch (TypeError $t) { echo $t->getMessage(), "\n"; }
echo mk2(new Exception("deep"))->getPrevious()->getMessage(), "\n";
"#,
    );
    assert_eq!(out, r#"boom 3 inner
solo NULL
Exception::__construct(): Argument #3 ($previous) must be of type ?Throwable, int given
root
Exception::__construct(): Argument #3 ($previous) must be of type ?Throwable, string given
in
NULL
Exception::__construct(): Argument #3 ($previous) must be of type ?Throwable, string given
Exception::__construct(): Argument #3 ($previous) must be of type ?Throwable, array given
deep
"#);
}

/// `ErrorException` and the `Error` family take the same `?Throwable $previous`; the message
/// names the declaring constructor and the parameter position of each.
#[test]
fn test_mixed_reaches_previous_of_error_constructors() {
    let out = compile_and_run(
        r#"<?php
function wrap(mixed $p): string {
    $e = new ErrorException("m", 1, E_WARNING, "f.php", 7, $p);
    return ($e->getPrevious()?->getMessage() ?? "none") . "/" . $e->getLine();
}
function werr(mixed $p): string {
    $e = new TypeError("t", 2, $p);
    return get_class($e) . ":" . ($e->getPrevious()?->getMessage() ?? "none");
}
echo wrap(new LogicException("deep")), "\n";
echo wrap(null), "\n";
try { echo wrap(3.5), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo werr(new Exception("in")), "\n";
echo werr(null), "\n";
try { echo werr(new stdClass()), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, r#"deep/7
none/7
ErrorException::__construct(): Argument #6 ($previous) must be of type ?Throwable, float given
TypeError:in
TypeError:none
Error::__construct(): Argument #3 ($previous) must be of type ?Throwable, stdClass given
"#);
}

/// `?DateTimeZone $timezone` of the date constructors and of `DateTime::createFromFormat()`
/// accepts a `mixed` holding a zone or null and throws for anything else.
#[test]
fn test_mixed_reaches_timezone_of_date_constructors() {
    let out = compile_and_run(
        r#"<?php
function m(mixed $v): mixed { return $v; }
$d = new DateTime("2024-01-02 03:04:05", m(new DateTimeZone("Europe/Rome")));
echo $d->format("Y-m-d H:i T"), "\n";
$d = new DateTime("2024-01-02 03:04:05", m(null));
echo $d->format("Y-m-d H:i"), "\n";
try { new DateTime("now", m(5)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$i = new DateTimeImmutable("2024-06-01 12:00", m(new DateTimeZone("UTC")));
echo $i->format("c"), "\n";
try { new DateTimeImmutable("now", m("UTC")); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$x = DateTime::createFromFormat("Y-m-d H:i", "2024-03-04 05:06", m(new DateTimeZone("Asia/Tokyo")));
echo $x->format("c"), "\n";
try { DateTime::createFromFormat("Y-m-d", "2024-03-04", m([1])); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, r#"2024-01-02 03:04 CET
2024-01-02 03:04
DateTime::__construct(): Argument #2 ($timezone) must be of type ?DateTimeZone, int given
2024-06-01T12:00:00+00:00
DateTimeImmutable::__construct(): Argument #2 ($timezone) must be of type ?DateTimeZone, string given
2024-03-04T05:06:00+09:00
DateTime::createFromFormat(): Argument #3 ($timezone) must be of type ?DateTimeZone, array given
"#);
}

/// A `?Throwable` local handed to `new Exception(...)` is boxed: the compact payload must store
/// the unboxed object, where it used to store the box and `getPrevious()` returned garbage.
#[test]
fn test_new_exception_unboxes_a_nullable_previous() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function direct(?Throwable $p): string {
    $e = new Exception("m", 1, $p);
    $q = $e->getPrevious();
    return $q === null ? "null" : get_class($q) . ":" . $q->getMessage();
}
function walk(?Throwable $t): string {
    return $t === null ? "end" : $t->getMessage() . ">" . walk($t->getPrevious());
}
function chained(?Throwable $p): string {
    return walk(new RuntimeException("outer", 2, new LogicException("mid", 3, $p)));
}
class MyEx extends Exception {
    public function __construct(?Throwable $previous) { parent::__construct("x", 2, $previous); }
}
echo direct(new LogicException("in")), "\n";
echo direct(null), "\n";
echo chained(new DomainException("leaf")), "\n";
echo chained(null), "\n";
echo (new MyEx(new LogicException("inc")))->getPrevious()->getMessage(), "\n";
for ($i = 0; $i < 3; $i++) { echo direct($i === 1 ? null : new Exception("loop" . $i)), "\n"; }
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, r#"LogicException:in
null
outer>mid>leaf>end
outer>mid>end
inc
Exception:loop0
null
Exception:loop2
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `parent::m()` or `self::s()` call that fails its parameter check names the class that
/// declares the method, as PHP does, not the class the call form spelled.
#[test]
fn test_parent_call_type_error_names_the_declaring_class() {
    let out = compile_and_run(
        r#"<?php
class T {}
class A { public function m(T $t, int $n): string { return "A::m"; } public static function s(T $t): string { return "A::s"; } }
class B extends A {}
class C extends B {
    public function m($t, $n): string { return parent::m($t, $n); }
    public function viaSelf(mixed $t): string { return self::s($t); }
    public function viaParentStatic(mixed $t): string { return parent::s($t); }
}
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
$c = new C();
echo $c->m(new T(), 1), "\n";
try { $c->m(5, 1); } catch (TypeError $e) { echo msg($e), "\n"; }
try { $c->viaSelf("x"); } catch (TypeError $e) { echo msg($e), "\n"; }
try { $c->viaParentStatic(1.5); } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert_eq!(out, r#"A::m
A::m(): Argument #1 ($t) must be of type T, int given
A::s(): Argument #1 ($t) must be of type T, string given
A::s(): Argument #1 ($t) must be of type T, float given
"#);
}

/// An `int` local in widened storage (`$x++` may overflow to float, so the slot is a boxed
/// cell) reaches the `$code` of a builtin throwable as its integer value, where the compact
/// payload used to store the cell's address.
#[test]
fn test_new_exception_narrows_a_boxed_code() {
    let out = compile_and_run(
        r#"<?php
class P { public function __construct(public int $c = 0) {} }
function f(int $c): void { echo "f:", $c, "\n"; }
function g(int $x): void {
    try {
        f($x);
        $p = new P($x);
        echo "P:", $p->c, "\n";
        $e = new Exception("m", $x);
        echo "E:", $e->getCode(), "\n";
        $r = new RuntimeException("m", $x);
        echo "R:", $r->getCode(), "\n";
    } finally { $x++; }
}
g(5);
"#,
    );
    assert_eq!(out, r#"f:5
P:5
E:5
R:5
"#);
}
