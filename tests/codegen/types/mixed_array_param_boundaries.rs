//! Purpose:
//! Regression coverage for a `mixed` value reaching a by-value parameter declared `array`,
//! `?array` or a union of `array` with classes: the call compiles, an array arrives intact and
//! any other value throws PHP's `TypeError`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` 8.6 stdout. Messages end in `called in <file> on
//!   line N`; the fixtures either replace `__FILE__` or cut the message before that suffix.
//! - Values are routed through a `mixed` helper or parameter so the checker cannot decide the
//!   binding, and each fixture mixes accepted values with rejected ones.

use super::*;

/// A `mixed` parameter forwarded to an `array` parameter: lists, hashes and the empty array pass,
/// every other runtime type throws the `TypeError` PHP reports for the call line.
#[test]
fn test_mixed_reaches_array_parameter_with_runtime_type_errors() {
    let out = compile_and_run(
        r#"<?php
function total(array $xs): string { return count($xs) . ":" . implode(",", $xs); }
function relay(mixed $v): string { return total($v); }
function msg(TypeError $e): string { return str_replace(__FILE__, "F", $e->getMessage()); }
echo relay([1, 2, 3]), "\n";
echo relay(["a" => "x", "b" => "y"]), "\n";
echo relay([]), "\n";
foreach ([5, "str", null, 1.5, true, new stdClass()] as $bad) {
    try { echo relay($bad), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
}
$decoded = json_decode('{"items":[4,5,6]}', true);
echo total($decoded["items"]), "\n";
"#,
    );
    assert_eq!(out, r#"3:1,2,3
2:x,y
0:
total(): Argument #1 ($xs) must be of type array, int given, called in F on line 3
total(): Argument #1 ($xs) must be of type array, string given, called in F on line 3
total(): Argument #1 ($xs) must be of type array, null given, called in F on line 3
total(): Argument #1 ($xs) must be of type array, float given, called in F on line 3
total(): Argument #1 ($xs) must be of type array, true given, called in F on line 3
total(): Argument #1 ($xs) must be of type array, stdClass given, called in F on line 3
3:4,5,6
"#);
}

/// `?array`, `array|Foo` and `array|Foo|null` accept exactly the members they declare, and the
/// message spells the declaration as PHP does.
#[test]
fn test_mixed_reaches_nullable_and_union_array_parameters() {
    let out = compile_and_run(
        r#"<?php
class Foo { public string $tag = "foo"; }
function nul(?array $a): string { return $a === null ? "null" : "array(" . count($a) . ")"; }
function uni(array|Foo $v): string { return is_array($v) ? "array(" . count($v) . ")" : $v->tag; }
function all(array|Foo|null $v): string { return $v === null ? "null" : (is_array($v) ? "array(" . count($v) . ")" : $v->tag); }
function m(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
foreach ([[1, 2], ["k" => 1], null, new Foo(), 7, "s", new stdClass()] as $v) {
    foreach (["nul", "uni", "all"] as $f) {
        try {
            echo match ($f) { "nul" => nul(m($v)), "uni" => uni(m($v)), "all" => all(m($v)) }, "\n";
        } catch (TypeError $e) { echo msg($e), "\n"; }
    }
}
"#,
    );
    assert_eq!(out, r#"array(2)
array(2)
array(2)
array(1)
array(1)
array(1)
null
uni(): Argument #1 ($v) must be of type Foo|array, null given
null
nul(): Argument #1 ($a) must be of type ?array, Foo given
foo
foo
nul(): Argument #1 ($a) must be of type ?array, int given
uni(): Argument #1 ($v) must be of type Foo|array, int given
all(): Argument #1 ($v) must be of type Foo|array|null, int given
nul(): Argument #1 ($a) must be of type ?array, string given
uni(): Argument #1 ($v) must be of type Foo|array, string given
all(): Argument #1 ($v) must be of type Foo|array|null, string given
nul(): Argument #1 ($a) must be of type ?array, stdClass given
uni(): Argument #1 ($v) must be of type Foo|array, stdClass given
all(): Argument #1 ($v) must be of type Foo|array|null, stdClass given
"#);
}

/// Constructors, instance methods, static methods, named arguments and an untyped constructor
/// parameter forwarded to `parent::__construct(array $items)` all check the array at run time.
#[test]
fn test_mixed_reaches_array_parameters_of_methods_and_constructors() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public function __construct(protected array $items) {}
    public function size(): int { return count($this->items); }
    public function with(array $more): int { return count($this->items) + count($more); }
    public static function of(array $items): static { return new static($items); }
}
class Loose extends Bag {
    public function __construct($items) { parent::__construct($items); }
}
function m(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
echo (new Bag(m([1, 2])))->size(), "\n";
echo (new Loose([1, 2, 3]))->size(), "\n";
echo (new Loose(["a" => 1]))->with(m([7, 8])), "\n";
echo Bag::of(m(["x" => 1, "y" => 2]))->size(), "\n";
echo (new Bag([]))->with(more: m([1])), "\n";
try { new Bag(m("nope")); } catch (TypeError $e) { echo msg($e), "\n"; }
try { new Loose(42); } catch (TypeError $e) { echo msg($e), "\n"; }
try { (new Bag([]))->with(m(null)); } catch (TypeError $e) { echo msg($e), "\n"; }
try { Bag::of(m(1.5)); } catch (TypeError $e) { echo msg($e), "\n"; }
try { (new Bag([]))->with(more: m(new Bag([]))); } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert_eq!(out, r#"2
3
3
2
1
Bag::__construct(): Argument #1 ($items) must be of type array, string given
Bag::__construct(): Argument #1 ($items) must be of type array, int given
Bag::with(): Argument #1 ($more) must be of type array, null given
Bag::of(): Argument #1 ($items) must be of type array, float given
Bag::with(): Argument #1 ($more) must be of type array, Bag given
"#);
}

/// PHP evaluates every argument before it checks a declared parameter type, so a rejected
/// `mixed` argument still lets a later argument's side effects run, positional or named.
#[test]
fn test_mixed_array_parameter_checks_run_after_later_arguments() {
    let out = compile_and_run(
        r#"<?php
function take(array $a, mixed $later): string { return "body " . count($a); }
function opt(?array $a, mixed $later): string { return "opt " . ($a === null ? "null" : count($a)); }
function m(mixed $v): mixed { return $v; }
function side(string $label): int { echo "side ", $label, "\n"; return 1; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
try { echo take(m(42), side("a")), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo take(later: side("b"), a: m("s")), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo take(m([1, 2]), side("c")), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo opt(m(false), side("d")), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo opt(m(null), side("e")), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert_eq!(out, r#"side a
take(): Argument #1 ($a) must be of type array, int given
side b
take(): Argument #1 ($a) must be of type array, string given
side c
body 2
side d
opt(): Argument #1 ($a) must be of type ?array, false given
side e
opt null
"#);
}

/// The optimizer must see the runtime check of an `array` parameter: a call into an empty or
/// pure body keeps its `TypeError` and the `catch` that observes it.
#[test]
fn test_array_parameter_checks_keep_calls_and_catches_in_optimizer() {
    let out = compile_and_run(
        r#"<?php
function arr(array $a): void {}
function nul(?array $a): int { return 1; }
function uni(array|ArrayObject $a): void { echo "uni body\n"; }
function run(mixed $m): void {
    try { arr($m); echo "arr ok\n"; } catch (TypeError $e) { echo "caught arr\n"; }
    try { nul($m); echo "nul ok\n"; } catch (TypeError $e) { echo "caught nul\n"; }
    try { uni($m); } catch (TypeError $e) { echo "caught uni\n"; }
    echo "after\n";
}
run(42);
run([1]);
"#,
    );
    assert_eq!(out, r#"caught arr
caught nul
caught uni
after
arr ok
nul ok
uni body
after
"#);
}

/// A dynamically unpacked argument reaching an `array` parameter is checked like a direct one.
#[test]
fn test_unpacked_mixed_argument_reaches_array_parameter_check() {
    let out = compile_and_run(
        r#"<?php
function first(array $a, int $n): string { return count($a) . "/" . $n; }
function m(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
function spread(array $args): string { return first(...$args); }
echo spread([[1, 2, 3], 9]), "\n";
echo spread([["k" => 1], 4]), "\n";
try { echo spread(["no", 4]), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
try { echo spread([null, 4]), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert_eq!(out, r#"3/9
1/4
first(): Argument #1 ($a) must be of type array, string given
first(): Argument #1 ($a) must be of type array, null given
"#);
}

/// An accepted array keeps copy-on-write isolation from the caller's `mixed` value, and a check
/// that throws after the variadic tail was built releases everything while unwinding.
#[test]
fn test_mixed_array_parameter_keeps_copy_on_write_and_releases_on_type_error() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function grow(array $a): int { $a[] = 99; return count($a); }
function tail(array $first, array ...$rest): int { return count($first) + count($rest); }
function m(mixed $v): mixed { return $v; }
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
$src = m([1, 2, 3]);
echo grow($src), " ", count($src), "\n";
$hash = m(["a" => "x"]);
echo grow($hash), " ", count($hash), "\n";
try { tail(m("bad"), [1], [2]); } catch (TypeError $e) { echo msg($e), "\n"; }
echo tail(m([1]), [1], [2]), "\n";
for ($i = 0; $i < 3; $i++) {
    try { grow(m($i === 1 ? "s" . $i : [$i])); } catch (TypeError $e) { echo msg($e), "\n"; }
}
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, r#"4 3
2 1
tail(): Argument #1 ($first) must be of type array, string given
3
grow(): Argument #1 ($a) must be of type array, string given
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `strict_types=1` changes nothing for arrays: an array passes and a numeric string is still
/// not an array.
#[test]
fn test_mixed_reaches_array_parameter_under_strict_types() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function take(array $a): int { return count($a); }
function m(mixed $v): mixed { return $v; }
echo take(m([1, 2])), "\n";
try { take(m("1")); } catch (TypeError $e) { echo explode(", called in", $e->getMessage())[0], "\n"; }
"#,
    );
    assert_eq!(out, r#"2
take(): Argument #1 ($a) must be of type array, string given
"#);
}

/// The `TypeError` of an `array` or class-typed parameter names the line where the call starts,
/// as PHP's `called in` does, not the line of the refused argument.
#[test]
fn test_boundary_type_errors_name_the_line_of_the_call() {
    let out = compile_and_run(
        r#"<?php
class X {}
class Box { public function __construct(public array $items = []) {} public function put(array $a, int $n = 0): int { return count($a) + $n; } }
function total(array $a): int { return count($a); }
function pick(?X $x): int { return 1; }
function msg(TypeError $e): string { return str_replace(__FILE__, "F", $e->getMessage()); }
function go(mixed $v): void {
    try {
        total(
            $v
        );
    } catch (TypeError $e) { echo msg($e), "\n"; }
    try {
        pick(
            $v
        );
    } catch (TypeError $e) { echo msg($e), "\n"; }
    try {
        $b = new Box(
            $v
        );
    } catch (TypeError $e) { echo msg($e), "\n"; }
    try {
        (new Box())->put(
            n: 1,
            a: $v
        );
    } catch (TypeError $e) { echo msg($e), "\n"; }
}
go("str");
"#,
    );
    assert_eq!(out, r#"total(): Argument #1 ($a) must be of type array, string given, called in F on line 9
pick(): Argument #1 ($x) must be of type ?X, string given, called in F on line 14
Box::__construct(): Argument #1 ($items) must be of type array, string given, called in F on line 19
Box::put(): Argument #1 ($a) must be of type array, string given, called in F on line 24
"#);
}

/// A method no class below the receiver overrides, and a call PHP binds without virtual dispatch
/// (`parent::m()`, `C::m()`), check a `mixed` argument at their `array` parameter even when a
/// subclass widens the parameter elsewhere: the method named is the method that runs.
#[test]
fn test_mixed_reaches_array_parameters_of_exactly_bound_methods() {
    let out = compile_and_run(
        r#"<?php
class A {
    public function f(array $a): string { return "A::f " . count($a); }
    public function plain(array $a): string { return "A::plain " . count($a); }
    public static function s(array $a): string { return "A::s " . count($a); }
}
class B extends A {
    public function f(mixed $a): string { return "B::f " . gettype($a); }
    public static function s(mixed $a): string { return "B::s " . gettype($a); }
    public function up(mixed $v): string { return parent::f($v); }
    public static function ups(mixed $v): string { return parent::s($v); }
}
function msg(TypeError $e): string { return explode(", called in", $e->getMessage())[0]; }
function plain(A $a, mixed $v): string { return $a->plain($v); }
echo plain(new B(), [1, 2]), "\n";
try { echo plain(new A(), "str"), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
echo (new B())->up([1]), "\n";
try { echo (new B())->up("str"), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
echo B::ups([1, 2, 3]), "\n";
try { echo B::ups(7), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
function direct(mixed $v): string { return A::s($v); }
echo direct([1]), "\n";
try { echo direct(null), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert_eq!(out, r#"A::plain 2
A::plain(): Argument #1 ($a) must be of type array, string given
A::f 1
A::f(): Argument #1 ($a) must be of type array, string given
A::s 3
A::s(): Argument #1 ($a) must be of type array, int given
A::s 1
A::s(): Argument #1 ($a) must be of type array, null given
"#);
}

/// An untyped parameter whose type was inferred as an array from one call site keeps accepting
/// any value from another: it declares no `array` contract, so no check runs (found by the
/// differential fuzzer).
#[test]
fn test_untyped_parameter_inferred_as_array_accepts_other_values() {
    let out = compile_and_run(
        r#"<?php
function depth($a): int { if (!is_array($a)) { return 0; } $m = 0; foreach ($a as $v) { $m = max($m, depth($v)); } return $m + 1; }
function probe(int $n): void {
    $v0 = [$n, ['a' => 's', ($n + 1), 'k' => [['a' => ($n + 1), 's', 255], ['a' => $n, 'b' => ($n + 1), 's']]]];
    echo depth($v0), "\n";
    echo depth([[$n], 's']), "\n";
}
probe($argc);
"#,
    );
    assert_eq!(out, r#"4
2
"#);
}

/// A private method is bound to the calling scope, never to the runtime class: `$this->f()` and
/// `static::s()` keep the `array` check when a subclass exists, and when a subclass declares
/// its own private method of the same name with a wider parameter.
#[test]
fn test_mixed_reaches_array_parameters_of_private_methods_with_subclasses() {
    let out = compile_and_run(
        r#"<?php
function msg(TypeError $e): string { return str_replace(__FILE__, "F", $e->getMessage()); }
class A {
    private function f(array $a): string { return "A::f " . count($a); }
    private static function s(array $a): string { return "A::s " . count($a); }
    public function go(mixed $v): string { return $this->f($v); }
    public static function gos(mixed $v): string { return static::s($v); }
}
class B extends A {}
class C extends A {
    private function f(mixed $a): string { return "C::f " . gettype($a); }
    private static function s(mixed $a): string { return "C::s " . gettype($a); }
    public function own(mixed $v): string { return $this->f($v); }
}
foreach ([new A(), new B(), new C()] as $o) {
    echo $o->go([1, 2]), "\n";
    try { echo $o->go("str"), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
}
echo (new C())->own("str"), "\n";
echo B::gos([1]), "\n";
try { echo B::gos(7), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
"#,
    );
    assert_eq!(out, r#"A::f 2
A::f(): Argument #1 ($a) must be of type array, string given, called in F on line 6
A::f 2
A::f(): Argument #1 ($a) must be of type array, string given, called in F on line 6
A::f 2
A::f(): Argument #1 ($a) must be of type array, string given, called in F on line 6
C::f string
A::s 1
A::s(): Argument #1 ($a) must be of type array, int given, called in F on line 7
"#);
}

/// `static::s()` on a private static method runs a subclass's public redeclaration, and the
/// `array` check names the method that runs (`B::s()` for `B` and its child, `A::s()` for the
/// scope class and a child without a redeclaration), even when both declare one signature.
#[test]
fn test_array_parameter_check_names_the_late_static_redeclaration() {
    let out = compile_and_run(
        r#"<?php
function msg(TypeError $e): string { return str_replace(__FILE__, "F", $e->getMessage()); }
class A {
    private static function s(array $a): string { return "A::s " . count($a); }
    public static function gos(mixed $v): string { return static::s($v); }
}
class B extends A {
    public static function s(array $a): string { return "B::s " . count($a); }
}
class C extends B {}
class D extends A {}
echo A::gos([1]), "\n";
echo B::gos([1, 2]), "\n";
echo C::gos([1, 2, 3]), "\n";
echo D::gos([]), "\n";
foreach (["A", "B", "C", "D"] as $class) {
    try { echo $class::gos("str"), "\n"; } catch (TypeError $e) { echo msg($e), "\n"; }
}
"#,
    );
    assert_eq!(out, r#"A::s 1
B::s 2
B::s 3
A::s 0
A::s(): Argument #1 ($a) must be of type array, string given, called in F on line 5
B::s(): Argument #1 ($a) must be of type array, string given, called in F on line 5
B::s(): Argument #1 ($a) must be of type array, string given, called in F on line 5
A::s(): Argument #1 ($a) must be of type array, string given, called in F on line 5
"#);
}
