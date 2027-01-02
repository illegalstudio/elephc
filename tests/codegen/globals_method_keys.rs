//! Purpose:
//! End-to-end regression tests for computed `$GLOBALS` keys inside class-like method bodies.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core globals_method_keys::`.
//!
//! Key details:
//! - Methods are lowered from the checker's flattened declarations, not from the optimized AST, so
//!   a key that constant propagation folds in a plain function stayed computed in a method and the
//!   access went to a detached `$GLOBALS` copy.
//! - Top-level values depend on `$argc`, so no expected output can come from constant folding.

use crate::support::*;

/// Verifies instance and static methods write, update, append to and read the global a computed
/// key names.
#[test]
fn computed_key_reaches_the_global_from_instance_and_static_methods() {
    let out = compile_and_run(
        r#"<?php
class W {
    function write() { $n = "fl" . "ag"; $GLOBALS[$n] = "new"; }
    function read() { $n = "fl" . "ag"; return $GLOBALS[$n]; }
    function append() { $n = "li" . "st"; $GLOBALS[$n][] = 3; }
    function update() { $n = "li" . "st"; $GLOBALS[$n][0] += 5; }
    function probe() { $n = "ab" . "sent"; return $GLOBALS[$n] ?? "none"; }
    static function put() { $n = "fl" . "ag"; $GLOBALS[$n] .= "+static"; }
    static function get() { $n = "fl" . "ag"; return $GLOBALS[$n]; }
}
$w = new W;
$flag = "old" . $argc;
$list = [$argc, 2];
echo $w->read(), "|", W::get(), "|";
$w->write();
echo $flag, "|", $w->read(), "|";
W::put();
echo $flag, "|", W::get(), "|";
$w->append();
$w->update();
echo implode(",", $list), "|";
echo $w->probe();
"#,
    );
    assert_eq!(out, "old1|old1|new|new|new+static|new+static|6,2,3|none");
}

/// Verifies trait methods, including an aliased and a nested-trait import, reach the global, and
/// that `__CLASS__` is bound to the using class both as a key and in a folded comparison.
#[test]
fn computed_key_reaches_the_global_from_trait_methods() {
    let out = compile_and_run(
        r#"<?php
trait Inner {
    function write($v) { $n = "fl" . "ag"; $GLOBALS[$n] = $v; }
}
trait T {
    use Inner;
    function who() {
        $n = "fl" . "ag";
        $c = __CLASS__;
        $GLOBALS[$n] = $c === "A" ? "is-A" : "not-A";
    }
    static function read() { $n = "fl" . "ag"; return $GLOBALS[$n]; }
    function own() { $GLOBALS[__CLASS__] = "own"; return $GLOBALS[__CLASS__]; }
}
class A { use T; }
class B {
    use T { write as protected put; }
    function go() { $this->put("aliased"); }
}
$flag = "old" . $argc;
$A = "A" . $argc;
$B = "B" . $argc;
echo A::read(), "|";
(new A)->write("trait");
echo $flag, "|";
(new B)->go();
echo $flag, "|", B::read(), "|";
(new A)->who();
echo $flag, "|";
(new B)->who();
echo $flag, "|";
echo (new A)->own(), "|", $A, "|", $B;
"#,
    );
    assert_eq!(out, "old1|trait|aliased|aliased|is-A|not-A|own|own|B1");
}

/// Verifies enum methods, property hooks, anonymous-class methods and closures written inside a
/// method reach the global.
#[test]
fn computed_key_reaches_the_global_from_enums_hooks_and_closures() {
    let out = compile_and_run(
        r#"<?php
enum E {
    case X;
    function write() { $n = "fl" . "ag"; $GLOBALS[$n] = "enum"; }
    static function read() { $n = "fl" . "ag"; return $GLOBALS[$n]; }
}
class W {
    public string $p {
        get { $n = "fl" . "ag"; return "get:" . $GLOBALS[$n]; }
        set { $n = "fl" . "ag"; $GLOBALS[$n] = $value; }
    }
    function inner() {
        $f = function () { $n = "fl" . "ag"; $GLOBALS[$n] = "closure"; };
        $f();
        $g = function () { $n = "fl" . "ag"; return $GLOBALS[$n]; };
        return $g();
    }
    static function make() {
        return new class {
            function write() { $n = "fl" . "ag"; $GLOBALS[$n] = "anon"; }
        };
    }
}
$flag = "old" . $argc;
echo E::read(), "|";
E::X->write();
echo $flag, "|";
$w = new W;
$w->p = "hook";
echo $flag, "|", $w->p, "|";
echo $w->inner(), "|", $flag, "|";
W::make()->write();
echo $flag;
"#,
    );
    assert_eq!(out, "old1|enum|hook|get:hook|closure|closure|anon");
}

/// Verifies a write through a computed key can create a global and change a global's type.
#[test]
fn computed_key_creates_and_retypes_globals_from_a_method() {
    let out = compile_and_run(
        r#"<?php
class W {
    function make() { $n = "cre" . "ated"; $GLOBALS[$n] = 7; }
    function retype() { $n = "num" . "ber"; $GLOBALS[$n] = [1, 2]; }
}
$number = $argc;
$w = new W;
$w->make();
$w->retype();
echo $GLOBALS["created"], "|", json_encode($number);
"#,
    );
    assert_eq!(out, "7|[1,2]");
}

/// Verifies a key known only at run time refuses the program in every method-like body, for writes
/// and for reads, instead of touching a detached projection. `isset` and `unset` operands are not
/// constant-folded, so there a computed key is refused too, as it is in a plain function.
#[test]
fn runtime_key_in_a_method_is_a_compile_error() {
    for source in [
        r#"<?php class W { function go($n) { $GLOBALS[$n] = 1; } } (new W)->go("x" . $argc);"#,
        r#"<?php class W { static function go($n) { return $GLOBALS[$n]; } } echo W::go("x" . $argc);"#,
        r#"<?php trait T { function go($n) { $GLOBALS[$n] = 1; } } class W { use T; } (new W)->go("x" . $argc);"#,
        r#"<?php enum E { case X; function go($n) { return $GLOBALS[$n]; } } echo E::X->go("x" . $argc);"#,
        r#"<?php class W { function go($n) { $f = function () use ($n) { $GLOBALS[$n] = 1; }; $f(); } } (new W)->go("x" . $argc);"#,
        r#"<?php class W { function go() { $n = "fl" . "ag"; return isset($GLOBALS[$n]); } } echo (new W)->go();"#,
        r#"<?php class W { function go() { $n = "fl" . "ag"; unset($GLOBALS[$n]); } } (new W)->go();"#,
    ] {
        let payload = std::panic::catch_unwind(|| compile_and_run(source))
            .expect_err("a run-time $GLOBALS key must be refused");
        let message = payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|value| value.to_string()))
            .unwrap_or_default();
        assert!(
            message.contains("Dynamic $GLOBALS keys are not supported"),
            "{source}: {message}"
        );
    }
}
