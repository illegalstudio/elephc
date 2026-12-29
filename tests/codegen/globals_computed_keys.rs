//! Purpose:
//! End-to-end tests for `$GLOBALS[$key]` accesses whose key the compiler can evaluate, inside
//! code that EIR lowers from the checker's metadata instead of the optimized program AST.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every global starts from a value built with `$argc`, so neither the old nor the new value of
//!   a lost write can be folded into the `echo`.
//! - A key that stays unknown must be a compile error, never a write to a detached projection.

use crate::support::*;

/// Asserts that lowering refuses every source with the dynamic-key diagnostic.
fn assert_dynamic_key_refused(sources: &[&str]) {
    for source in sources {
        let message = match std::panic::catch_unwind(|| compile_and_run(source)) {
            Err(payload) => payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|value| value.to_string()))
                .unwrap_or_default(),
            Ok(output) => panic!("expected a compile error for {source:?}, got {output:?}"),
        };
        assert!(
            message.contains("Dynamic $GLOBALS keys are not supported"),
            "unexpected failure for {source:?}: {message}"
        );
    }
}

/// A computed key in an instance, static, inherited, trait, enum, constructor, destructor or
/// anonymous-class method writes the same global a plain function does.
#[test]
fn computed_globals_key_writes_reach_the_global_from_every_method_kind() {
    let out = compile_and_run(
        r#"<?php
function plain() { $n = "fl" . "ag"; $GLOBALS[$n] = "function"; }
class Base { function inherited() { $n = "fl" . "ag"; $GLOBALS[$n] = "inherited"; } }
trait Writes {
    function viaTrait() { $n = "fl" . "ag"; $GLOBALS[$n] = "trait " . static::class; }
}
class W extends Base {
    use Writes;
    function __construct() { $n = "fl" . "ag"; $GLOBALS[$n] = "constructor"; }
    function __destruct() { $n = "fl" . "ag"; $GLOBALS[$n] = "destructor"; }
    function instance() { $n = "fl" . "ag"; $GLOBALS[$n] = "instance"; }
    static function shared() { $n = "fl"; $n .= "ag"; $GLOBALS[$n] = "static"; }
}
class V { use Writes; }
enum E { case A; function go() { $n = "fl" . "ag"; $GLOBALS[$n] = "enum"; } }
$flag = "old" . $argc;
echo $flag, "\n";
plain(); echo $flag, "\n";
$w = new W; echo $flag, "\n";
$w->instance(); echo $flag, "\n";
W::shared(); echo $flag, "\n";
$w->inherited(); echo $flag, "\n";
$w->viaTrait(); echo $flag, "\n";
(new V)->viaTrait(); echo $flag, "\n";
E::A->go(); echo $flag, "\n";
unset($w); echo $flag, "\n";
$anonymous = new class { function go() { $n = "fl" . "ag"; $GLOBALS[$n] = "anonymous"; } };
$anonymous->go(); echo $flag, "\n";
"#,
    );
    assert_eq!(
        out,
        "old1\nfunction\nconstructor\ninstance\nstatic\ninherited\ntrait W\ntrait V\nenum\n\
         destructor\nanonymous\n"
    );
}

/// Closures inside a method reach the global whether they compute the key or capture it.
#[test]
fn computed_globals_key_reaches_the_global_from_closures_in_methods() {
    let out = compile_and_run(
        r#"<?php
class W {
    function computes() {
        $f = function () { $n = "fl" . "ag"; $GLOBALS[$n] = "computed"; };
        $f();
    }
    static function captures() {
        $n = "fl" . "ag";
        $f = static function () use ($n) { $GLOBALS[$n] = "captured"; };
        $f();
    }
}
$flag = "old" . $argc;
(new W)->computes(); echo $flag, "\n";
W::captures(); echo $flag, "\n";
"#,
    );
    assert_eq!(out, "computed\ncaptured\n");
}

/// Reads, `??`, compound assignment, nested writes and appends through a computed key all address
/// the program global from a method.
#[test]
fn computed_globals_key_reads_and_updates_reach_the_global_from_methods() {
    let out = compile_and_run(
        r#"<?php
trait Reads { function traitRead() { $n = "fl" . "ag"; return $GLOBALS[$n]; } }
enum E { case A; function read() { $n = "fl" . "ag"; return $GLOBALS[$n]; } }
class W {
    use Reads;
    function read() { $n = "fl" . "ag"; return $GLOBALS[$n]; }
    static function staticRead() { $n = "fl" . "ag"; return $GLOBALS[$n]; }
    function fallback() { $n = "fl" . "ag"; return $GLOBALS[$n] ?? "fallback"; }
    function nested() { $n = "li" . "st"; $GLOBALS[$n][0] = 7; }
    function append() { $n = "li" . "st"; $GLOBALS[$n][] = 8; }
    function add() { $n = "cou" . "nt"; $GLOBALS[$n] += 2; }
}
$w = new W;
$flag = "old" . $argc;
$list = [$argc];
$count = $argc;
echo $w->read(), W::staticRead(), $w->traitRead(), E::A->read(), "\n";
echo $w->fallback(), "\n";
$w->nested(); $w->append(); $w->add();
echo implode(",", $list), "|", $count, "\n";
"#,
    );
    assert_eq!(out, "old1old1old1old1\nold1\n7,8|3\n");
}

/// Property hooks are lowered like methods, so a computed key reaches the global there too.
#[test]
fn computed_globals_key_reaches_the_global_from_property_hooks() {
    let out = compile_and_run(
        r#"<?php
class W {
    public string $p {
        get { $n = "fl" . "ag"; return $GLOBALS[$n]; }
        set { $n = "fl" . "ag"; $GLOBALS[$n] = $value; }
    }
}
$w = new W;
$flag = "old" . $argc;
echo $w->p, "|";
$w->p = "new";
echo $flag;
"#,
    );
    assert_eq!(out, "old1|new");
}

/// Static closures in constants, property defaults and parameter defaults write the global a
/// literal key names.
#[test]
fn literal_globals_key_reaches_the_global_from_constant_expression_closures() {
    let out = compile_and_run(
        r#"<?php
class W {
    const F = static function () { $GLOBALS["flag"] = "constant"; };
    public $f = static function () { $GLOBALS["flag"] = "property"; };
    function go($f = static function () { $GLOBALS["flag"] = "parameter"; }) { $f(); }
}
$w = new W;
$flag = "old" . $argc;
(W::F)(); echo $flag, "\n";
($w->f)(); echo $flag, "\n";
$w->go(); echo $flag, "\n";
"#,
    );
    assert_eq!(out, "constant\nproperty\nparameter\n");
}

/// A key the compiler cannot evaluate is refused in every body kind, for reads and for writes.
/// The last two compute a constant key, but in forms constant propagation leaves alone, as it does
/// in a plain function.
#[test]
fn unknown_globals_key_in_a_method_is_a_compile_error() {
    assert_dynamic_key_refused(&[
        r#"<?php class W { function go($n) { $GLOBALS[$n] = 1; } } (new W)->go("a" . $argc);"#,
        r#"<?php class W { static function go($n) { return $GLOBALS[$n]; } } echo W::go("a" . $argc);"#,
        r#"<?php trait T { function go($n) { $GLOBALS[$n] = 1; } } class W { use T; } (new W)->go("a" . $argc);"#,
        r#"<?php enum E { case A; function go($n) { return $GLOBALS[$n]; } } echo E::A->go("a" . $argc);"#,
        r#"<?php class W { function go() { return function (string $n) { $GLOBALS[$n] = 1; }; } } (new W)->go()("a" . $argc);"#,
        r#"<?php class W { function go() { $n = "a" . "b"; unset($GLOBALS[$n]); } } (new W)->go();"#,
        r#"<?php class W { function go() { $n = "a" . "b"; return isset($GLOBALS[$n]); } } echo (new W)->go();"#,
    ]);
}

/// Defaults and constants are not folded by the optimizer copy the backend reads, so a computed
/// key in one of their closures is refused instead of being lost.
#[test]
fn computed_globals_key_in_a_constant_expression_closure_is_a_compile_error() {
    assert_dynamic_key_refused(&[
        r#"<?php class W { const F = static function ($n) { $GLOBALS[$n] = 1; }; } (W::F)("a");"#,
        r#"<?php class W { public $f = static function ($n) { $GLOBALS[$n] = 1; }; } ((new W)->f)("a");"#,
        r#"<?php class W { function go($f = static function ($n) { $GLOBALS[$n] = 1; }) { $f("a"); } } (new W)->go();"#,
        r#"<?php function go($f = static function () { $n = "a" . "b"; $GLOBALS[$n] = 1; }) { $f(); } go();"#,
    ]);
}

/// An unknown key in code the optimizer removes does not reject the program.
#[test]
fn unknown_globals_key_in_dead_method_code_still_compiles() {
    let out = compile_and_run(
        r#"<?php
class W { function go($n) { if (false) { $GLOBALS[$n] = 1; } return 3; } }
echo (new W)->go("a" . $argc);
"#,
    );
    assert_eq!(out, "3");
}
