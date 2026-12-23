//! Purpose:
//! Regression tests for static calls through a class name known only at run time
//! (`$class::method()`, issue #2484): the class the string names must be the called class
//! inside an inherited method, for `static::method()`, `static::class` and `new static`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core runtime_class_static_calls` through Rust's test harness.
//!
//! Key details:
//! - Class names stay unknown at compile time through `$argc`.
//! - The bug was missing class metadata: a subclass reached only through the runtime string had
//!   no static method table and no class name. Every fixture is therefore a program of its own
//!   and names its subclasses only in strings; a shared program, a `new static` or a direct
//!   `Sub::method()` call can register the class and hide the regression.

use crate::support::*;

/// Verifies an inherited method's `static::who()` runs the subclass override when the subclass is
/// named only by a runtime string. The call used to jump through a missing static method table.
#[test]
fn test_runtime_class_string_inherited_method_calls_override() {
    let out = compile_and_run(
        r#"<?php
class A { static function who() { return "a"; } static function run() { return static::who(); } }
class B extends A { static function who() { return "b"; } }
$c = $argc > 5 ? "A" : "B";
echo $c::run(), "\n";
"#,
    );
    assert_eq!(out, "b\n");
}

/// Verifies `static::class` and `get_called_class()` name the runtime-selected class in an
/// inherited method that nothing overrides, including a class name written with a leading
/// backslash or in another case. They used to be empty.
#[test]
fn test_runtime_class_string_inherited_static_class_name() {
    let out = compile_and_run(
        r#"<?php
class A { public static function n() { return static::class . "/" . get_called_class(); } }
class B extends A {}
class C extends B {}
function name_of(string $c) { return $c::n(); }
echo name_of($argc > 5 ? "A" : "C"), " ", name_of("\\B"), " ", name_of("b"), " ", name_of("A"), "\n";
"#,
    );
    assert_eq!(out, "C/C B/B B/B A/A\n");
}

/// Verifies `new static` in an inherited factory instantiates the runtime-selected class, and
/// that the instance dispatches `static::` to that class's override. This guards the behavior rather
/// than the original crash: `new static` itself registers the subclasses' metadata.
#[test]
fn test_runtime_class_string_inherited_new_static() {
    let out = compile_and_run(
        r#"<?php
class A {
    public $n;
    public function __construct(int $n = 1) { $this->n = $n; }
    public static function make(int $n) { return new static($n); }
    protected static function tag() { return "a"; }
    public function show() { return get_class($this) . ":" . static::tag() . ":" . $this->n; }
}
class B extends A { protected static function tag() { return "b"; } }
class C extends B {}
foreach (["A", "B", "C"] as $i => $name) {
    $c = $argc > 5 ? "A" : $name;
    echo $c::make($i + $argc)->show(), "\n";
}
"#,
    );
    assert_eq!(out, "A:a:1\nB:b:2\nC:b:3\n");
}

/// Verifies every level of a five-class chain selects its nearest override when the class name
/// is picked at run time, with overrides skipped at some levels and a `parent::` call that
/// forwards the called class.
#[test]
fn test_runtime_class_string_several_inheritance_levels() {
    let out = compile_and_run(
        r#"<?php
class A {
    static function who() { return "a"; }
    static function run() { return static::class . "=" . static::who(); }
}
class B extends A { static function who() { return "b"; } }
class C extends B {}
class D extends C {
    static function who() { return "d"; }
    static function run() { return "[" . parent::run() . "]"; }
}
class E extends D { static function who() { return "e<" . parent::who() . ">"; } }
function pick(array $names, int $i): string { return $names[$i % count($names)]; }
$names = ["A", "B", "C", "D", "E"];
for ($i = 0; $i < 5; $i++) {
    $c = pick($names, $i + $argc - 1);
    echo $c::run(), "\n";
}
"#,
    );
    assert_eq!(out, "A=a\nB=b\nC=b\n[D=d]\n[E=e<d>]\n");
}

/// Verifies int, float and bool arguments reach the inherited method unchanged next to the
/// hidden called-class id, including more integers than fit in the argument registers.
#[test]
fn test_runtime_class_string_scalar_arguments() {
    let out = compile_and_run(
        r#"<?php
class A {
    protected static function who() { return "a"; }
    static function mix(int $i, float $f, bool $b) {
        return static::who() . " " . ($i + 1) . " " . ($f * 2) . " " . ($b ? "yes" : "no");
    }
    static function many(int $a, int $b, int $c, int $d, int $e, int $f, int $g, int $h, int $i) {
        return static::who() . " $a$b$c$d$e$f$g$h$i";
    }
}
class B extends A { protected static function who() { return "b"; } }
$c = $argc > 5 ? "A" : "B";
echo $c::mix($argc, 1.25, $argc === 1), "\n";
echo $c::mix(-7, $argc / 4, $argc > 5), "\n";
echo $c::many($argc, 2, 3, 4, 5, 6, 7, 8, 9), "\n";
"#,
    );
    assert_eq!(out, "b 2 2.5 yes\nb -6 0.5 no\nb 123456789\n");
}

/// Verifies string arguments, literal and built at run time, and an omitted string default
/// reach the inherited method, and that the caller's string is intact afterwards.
#[test]
fn test_runtime_class_string_string_arguments() {
    let out = compile_and_run(
        r#"<?php
class A {
    protected static function who() { return "a"; }
    static function wrap(string $x, string $y = "dflt") { return static::who() . "[" . $x . "|" . $y . "]"; }
}
class B extends A { protected static function who() { return "b"; } }
$c = $argc > 5 ? "A" : "B";
$s = "run" . $argc;
echo $c::wrap("lit"), " ", $c::wrap($s, "y" . $argc), " ", $c::wrap("", $s), " ", $s, "\n";
"#,
    );
    assert_eq!(out, "b[lit|dflt] b[run1|y1] b[|run1] run1\n");
}

/// Verifies indexed and string-keyed array arguments reach the inherited method, and that the
/// callee's write to its array parameter does not change the caller's array.
#[test]
fn test_runtime_class_string_array_arguments() {
    let out = compile_and_run(
        r#"<?php
class A {
    protected static function who() { return "a"; }
    static function join(array $items, array $map) {
        $items[] = 99;
        $out = static::who();
        foreach ($items as $v) { $out .= "," . $v; }
        foreach ($map as $k => $v) { $out .= ";" . $k . "=" . $v; }
        return $out;
    }
}
class B extends A { protected static function who() { return "b"; } }
$c = $argc > 5 ? "A" : "B";
$items = [$argc, 2, 3];
echo $c::join($items, ["k" => $argc, "z" => "s"]), " ", count($items), "\n";
"#,
    );
    assert_eq!(out, "b,1,2,3,99;k=1;z=s 3\n");
}

/// Verifies the called class is bound when `$class::method()` runs inside a method, a static
/// method and a closure, whose dispatch also considers methods visible only from that scope.
#[test]
fn test_runtime_class_string_call_inside_class_scope() {
    let out = compile_and_run(
        r#"<?php
class A {
    static function who() { return "a"; }
    static function run($x) { return static::who() . static::class . $x; }
}
class B extends A { static function who() { return "b"; } }
class H {
    function go(string $c) { return $c::run(1); }
    static function sgo(string $c) { return $c::run(2); }
}
$c = $argc > 5 ? "A" : "B";
echo (new H)->go($c), H::sgo($c), (fn($k) => $k::run(3))($c), "\n";
"#,
    );
    assert_eq!(out, "bB1bB2bB3\n");
}
