//! Purpose:
//! Checks that `$GLOBALS[...]` inside an `eval()` fragment reads and writes the program's own
//! globals, or fails visibly when it cannot reach them.
//!
//! Called from:
//! - The codegen integration test harness.
//!
//! Key details:
//! - A fragment used to treat `$GLOBALS` as an ordinary local array, so its writes were silently
//!   lost. Every case therefore checks the value the compiled program sees afterwards.
//! - No case names the global anywhere but in the fragment unless it says so: a `global` or
//!   `$GLOBALS['name']` in compiled code would give the variable shared storage by itself.

use crate::support::*;

/// A literal key in a function's fragment reaches the top-level variable, not a same-named local.
#[test]
fn test_eval_globals_literal_key_writes_global_from_function() {
    let output = compile_and_run_with_heap_debug(r#"<?php
$flag = "old";
function f() {
    $flag = "local";
    eval('$GLOBALS["flag"] = "new"; echo $GLOBALS["flag"], "|";');
    echo $flag, "|";
}
f();
echo $flag;
"#);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "new|local|new");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A key the fragment computes selects the global at run time, from a function and at top level.
#[test]
fn test_eval_globals_computed_key_writes_global() {
    let output = compile_and_run_with_heap_debug(r#"<?php
$flag = "old";
$other = "kept";
function f($name) {
    eval('$n = "fl" . "ag"; $GLOBALS[$n] = "new"; echo $GLOBALS[$n], "|"; $GLOBALS[$name] .= "+";');
}
f("other");
echo $flag, "|", $other, "|";
eval('$n = "fl" . "ag"; $GLOBALS[$n] = "top"; echo $GLOBALS[$n], "|";');
echo $flag;
"#);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "new|new|kept+|top|top");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Methods and closures reach the global like a plain function does.
#[test]
fn test_eval_globals_from_methods_and_closures() {
    let output = compile_and_run(r#"<?php
$flag = "";
trait T { function t() { eval('$GLOBALS["flag"] .= "t";'); } }
class A {
    use T;
    function i() { eval('$n = "fl" . "ag"; $GLOBALS[$n] .= "i";'); }
    static function s() { eval('$GLOBALS["flag"] .= "s";'); }
}
enum E { case One; function e() { eval('$GLOBALS["flag"] .= "e";'); } }
(new A)->i();
(new A)->t();
A::s();
E::One->e();
$c = function () { eval('$GLOBALS["flag"] .= "c";'); };
$c();
echo $flag;
"#);
    assert_eq!(output, "itsec");
}

/// Compound, element, property, reference and `unset` writes all apply to the global itself.
#[test]
fn test_eval_globals_write_forms() {
    let output = compile_and_run_with_heap_debug(r#"<?php
$s = "a"; $i = 1; $a = ["x" => 1]; $gone = 1; $o = new stdClass; $o->p = 1;
function f() {
    eval('$k = "i"; $GLOBALS["i"]++; $GLOBALS[$k] += 5; ++$GLOBALS[$k];
        $k = "a"; $GLOBALS["a"]["y"] = 2; $GLOBALS[$k][] = 3; unset($GLOBALS["a"]["x"]);
        $GLOBALS["o"]->p = 9;
        $r =& $GLOBALS["s"]; $r .= "b";
        $k = "gone"; unset($GLOBALS[$k]);
        echo isset($GLOBALS[$k]) ? "set" : "unset", $GLOBALS[$k] ?? "-default", "|";');
}
f();
echo $s, "|", $i, "|", json_encode($a), "|", $o->p, "|";
echo isset($gone) ? "set" : "unset";
unset($o, $a, $s);
"#);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, r#"unset-default|ab|8|{"y":2,"0":3}|9|unset"#);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// By-reference builtins receive the global's own storage.
#[test]
fn test_eval_globals_by_reference_builtin_arguments() {
    let output = compile_and_run(r#"<?php
$l = [3, 1, 2];
function f() { eval('sort($GLOBALS["l"]); $k = "l"; array_push($GLOBALS[$k], 9);'); }
f();
echo json_encode($l);
"#);
    assert_eq!(output, "[1,2,3,9]");
}

/// A global that only a fragment creates is visible to compiled `$GLOBALS` reads, and a read of
/// one that nothing defines warns like PHP.
#[test]
fn test_eval_globals_creates_global_and_warns_when_undefined() {
    let output = compile_and_run_capture(r#"<?php
function f() { eval('$GLOBALS["fresh"] = "made";'); }
echo isset($GLOBALS["fresh"]) ? "early|" : "none|";
f();
echo $GLOBALS["fresh"], "|";
function g() { eval('$n = "no" . "pe"; echo $GLOBALS[$n];'); }
g();
"#);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    let all = format!("{}{}", output.stdout, output.stderr);
    assert!(output.stdout.starts_with("none|made|"), "{all}");
    assert!(all.contains("Undefined global variable $nope"), "{all}");
}

/// `global` inside a literal fragment binds a variable that no compiled code shares.
#[test]
fn test_eval_literal_global_statement_shares_main_variable() {
    let output = compile_and_run(r#"<?php
$flag = "old";
function f() { eval('global $flag; $flag = "new";'); }
f();
echo $flag;
"#);
    assert_eq!(output, "new");
}

/// A native function the fragment calls keeps its own global write: the fragment must not restore
/// the older value it was given when it started.
#[test]
fn test_eval_keeps_global_written_by_native_callee() {
    let output = compile_and_run(r#"<?php
$flag = "old"; $b = "b";
function k() { global $flag; $flag .= "k"; }
function f() { eval('$GLOBALS["b"] .= "1"; k();'); }
f();
echo $flag, "|", $b;
"#);
    assert_eq!(output, "oldk|b1");
}

/// Source known only at run time reaches a global that compiled code shares.
#[test]
fn test_eval_opaque_globals_write_reaches_shared_global() {
    let output = compile_and_run(r#"<?php
$flag = "old";
function read_flag() { global $flag; return $flag; }
function f($code) { eval($code); }
f($argc > 0 ? '$k = "flag"; $GLOBALS[$k] = "new";' : '');
echo read_flag(), "|", $flag;
"#);
    assert_eq!(output, "new|new");
}

/// Source known only at run time cannot reach a variable that lives in main's frame alone, so the
/// access throws instead of losing the write.
#[test]
fn test_eval_opaque_globals_write_to_unshared_variable_throws() {
    let output = compile_and_run(r#"<?php
$flag = "old";
function f($code) {
    try { eval($code); echo "lost"; } catch (Error $e) { echo $e->getMessage(); }
}
f($argc > 0 ? '$k = "flag"; $GLOBALS[$k] = "new";' : '');
echo "|", $flag;
"#);
    assert_eq!(
        output,
        "$GLOBALS['flag'] is not shared with this eval() call; name it in compiled code, \
         for example with `global $flag;`|old"
    );
}

/// Compiled code that calls a function an earlier fragment declared has no global scope to write
/// back from, so the access throws instead of losing the write.
#[test]
fn test_eval_declared_function_globals_write_from_compiled_call_throws() {
    let output = compile_and_run(r#"<?php
$flag = "old";
eval('function g() { $GLOBALS["flag"] = "new"; } g();');
echo $flag, "|";
try { g(); echo "lost"; } catch (Error $e) { echo $e->getMessage(); }
"#);
    assert_eq!(
        output,
        "new|$GLOBALS is not available in code declared by eval() when compiled code calls it"
    );
}

/// PHP rejects `$GLOBALS[] = ...` at compile time; the fragment must not run past it.
#[test]
fn test_eval_globals_append_is_rejected() {
    let output = compile_and_run_capture("<?php eval('$GLOBALS[] = 1; echo \"ran\";');");
    assert!(!output.success, "stdout={}", output.stdout);
    assert!(!output.stdout.contains("ran"), "{}", output.stdout);
}
