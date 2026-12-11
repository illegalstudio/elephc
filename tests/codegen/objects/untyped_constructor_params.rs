//! Purpose:
//! Regression coverage for constructor parameters written without a type hint: how the
//! checker types them inside the constructor body, and what they may be forwarded to.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A parameter with a default is typed from that default, so it reaches `array` and
//!   class-typed boundaries (a typed parent constructor, a typed method, a typed property).
//!   Typing it `mixed` refused all of those at compile time (issue #2701).
//! - A parameter without a default has no such evidence and stays `mixed`, which keeps the
//!   runtime method dispatch on it.
//! - The storage is boxed either way: an argument of another type keeps its runtime type.

use crate::support::*;

/// Verifies the issue's program: an untyped `$a = []` forwarded to a parent constructor that
/// declares `array $a`, called with a list, a string-keyed array and the default.
#[test]
fn test_untyped_defaulted_constructor_param_forwards_to_typed_parent_constructor() {
    let out = compile_and_run(
        r#"<?php
class P { public function __construct(array $a = [], int $f = 0) { echo count($a), ":", $f, "\n"; } }
class C extends P { public function __construct($a = [], int $f = 0) { parent::__construct($a, $f); } }
new C([1, 2]);
new C(["x" => 1, "y" => 2, "z" => 3], 7);
new C();
"#,
    );
    assert_eq!(out, "2:0\n3:7\n0:0\n");
}

/// Verifies the custom-exception shape: untyped `$message`, `$code` and `$previous = null`
/// forwarded to `Exception::__construct`, whose `$previous` is declared `?Throwable`.
#[test]
fn test_untyped_defaulted_constructor_params_forward_to_exception_constructor() {
    let out = compile_and_run(
        r#"<?php
class MyEx extends Exception {
    function __construct($message = "", $code = 0, $previous = null) {
        parent::__construct($message, $code, $previous);
    }
}
$e = new MyEx("boom", 3, new RuntimeException("inner"));
echo $e->getMessage(), " ", $e->getCode(), " ", $e->getPrevious()->getMessage(), "\n";
$e = new MyEx("solo");
echo $e->getMessage(), " ", $e->getCode(), " ", var_export($e->getPrevious(), true), "\n";
"#,
    );
    assert_eq!(out, "boom 3 inner\nsolo 0 NULL\n");
}

/// Verifies the same forward into a compiler-injected parent, `ArrayIterator`, whose
/// constructor takes the array in its raw storage.
#[test]
fn test_untyped_defaulted_constructor_param_forwards_to_builtin_array_parent() {
    let out = compile_and_run(
        r#"<?php
class K extends ArrayIterator {
    public function __construct($a = [], int $f = 0) { parent::__construct($a, $f); }
}
$k = new K([1, 2, 3]);
echo count($k), "\n";
foreach ($k as $i => $v) { echo "$i=$v\n"; }
"#,
    );
    assert_eq!(out, "3\n0=1\n1=2\n2=3\n");
}

/// Verifies the other `array` and class-typed boundaries a constructor body hands the
/// parameter to: a method, a static method, a function, typed properties and array builtins.
#[test]
fn test_untyped_defaulted_constructor_param_reaches_typed_boundaries_in_body() {
    let out = compile_and_run(
        r#"<?php
function takes(array $x) { echo "t", count($x), "\n"; }
class C {
    public function __construct($a = []) { $this->show($a); self::stat($a); }
    private function show(array $x) { echo implode(",", $x), "\n"; }
    private static function stat(array $x) { echo count($x), "\n"; }
}
class D {
    public array $items = [];
    public ?Throwable $prev = null;
    function __construct($items = [], $prev = null) {
        $this->items = $items;
        $this->prev = $prev;
        takes($items);
        sort($items);
        echo implode("-", $items), "\n";
        foreach ($items as $i) { echo $i; }
        echo "\n";
    }
}
new C([1, 2]);
$d = new D([3, 1, 2], new Exception("e"));
echo count($d->items), " ", $d->prev->getMessage(), "\n";
new D();
"#,
    );
    assert_eq!(out, "1,2\n2\nt3\n1-2-3\n123\n3 e\nt0\n\n\n");
}

/// Verifies a defaulted untyped parameter still holds whatever the caller passes: the
/// default types the body, the boxed storage keeps the runtime type.
#[test]
fn test_untyped_defaulted_constructor_param_keeps_runtime_type_of_other_arguments() {
    let out = compile_and_run(
        r#"<?php
class C {
    function __construct($a = [], $n = 0, $s = "x", $z = null) {
        echo gettype($a), " ", gettype($n), " ", gettype($s), " ", gettype($z), "\n";
    }
}
new C();
new C("str", [1, 2], 3.5, new C());
new C(["k" => "v"], "7", null, false);
"#,
    );
    assert_eq!(
        out,
        "array integer string NULL\n\
         array integer string NULL\n\
         string array double object\n\
         array string NULL boolean\n"
    );
}

/// Verifies an untyped parameter WITHOUT a default stays `mixed`: a method call on it is
/// dispatched from the runtime class instead of being typed from a placeholder.
#[test]
fn test_untyped_constructor_param_without_default_dispatches_at_runtime() {
    let out = compile_and_run(
        r#"<?php
class Tool { function name() { return "hammer"; } }
class Box {
    public $label;
    function __construct($tool) { $this->label = $tool->name(); }
}
$b = new Box(new Tool());
echo $b->label, "\n";
"#,
    );
    assert_eq!(out, "hammer\n");
}
