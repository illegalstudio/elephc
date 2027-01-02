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

/// A reference to a global keeps the old value once the global is unset and created again, from a
/// function and at the top level, for literal source and source known only at run time.
#[test]
fn test_eval_reference_survives_unset_of_the_global() {
    let output = compile_and_run(r#"<?php
$g = "old" . $argc;
function share() { global $g; return $g; }
function f() {
    eval('$r =& $GLOBALS["g"]; unset($GLOBALS["g"]); $GLOBALS["g"] = "new"; echo $r, "|", $GLOBALS["g"], "|";');
}
function o($code) { eval($code); }
f();
echo share(), "|";
o($argc > 0 ? '$k = "g"; $r =& $GLOBALS[$k]; unset($GLOBALS[$k]); $GLOBALS[$k] = "last"; echo $r, "|";' : '');
echo share(), "|";
eval('$t =& $GLOBALS["g"]; unset($GLOBALS["g"]); $GLOBALS["g"] = "top"; echo $t, "|", $g;');
"#);
    assert_eq!(output, "old1|new|new|new|last|last|top");
}

/// Keeping the value for the reference neither leaks it nor frees it twice.
#[test]
fn test_eval_reference_surviving_unset_is_heap_clean() {
    let output = compile_and_run_with_heap_debug(r#"<?php
$g = "seed" . $argc;
function f() {
    global $g;
    eval('$r =& $GLOBALS["g"]; unset($GLOBALS["g"]); $GLOBALS["g"] = "n" . strlen($r); echo $r, "|";');
}
f(); f();
echo $g;
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "seed1|n5|n2");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// An `eval()` nested in a function declared by an earlier fragment throws too when compiled code
/// calls that function, and still reaches the global when a fragment calls it.
#[test]
fn test_eval_nested_in_declared_function_from_compiled_call_throws() {
    let output = compile_and_run(r#"<?php
$flag = "old";
eval('function g() { eval(\'$GLOBALS["flag"] = "new";\'); } g();');
echo $flag, "|";
$flag = "again";
try { g(); echo "lost"; } catch (Error $e) { echo $e->getMessage(); }
echo "|", $flag;
"#);
    assert_eq!(
        output,
        "new|$GLOBALS is not available in code declared by eval() when compiled code calls it|again"
    );
}

/// `$GLOBALS` keys convert like array keys, and an object never names a global.
#[test]
fn test_eval_globals_keys_convert_like_array_keys() {
    let output = compile_and_run(r#"<?php
class Named { function __toString() { return "flag"; } }
$flag = "old";
eval('$k = false; $GLOBALS[$k] = "zero"; echo $GLOBALS["0"], "|", isset($GLOBALS[""]) ? "set" : "unset", "|";
$k = new Named();
try { $GLOBALS[$k] = "new"; echo "lost"; } catch (TypeError $e) { echo $e->getMessage(); }');
echo "|", $flag;
"#);
    assert_eq!(output, "zero|unset|Cannot access offset of type Named on array|old");
}

/// A global that only literal fragments name lives on between separate function calls.
#[test]
fn test_eval_global_named_only_by_fragments_persists() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function put() { eval('$GLOBALS["fresh"] = "v" . strlen("abc");'); }
function put_declared() { eval('global $other; $other = [1, 2];'); }
function show() { eval('echo $GLOBALS["fresh"], "|", count($GLOBALS["other"]), "|";'); }
function drop() { eval('unset($GLOBALS["fresh"]);'); }
put(); put_declared(); show();
eval('echo $GLOBALS["fresh"], "|";');
drop();
eval('echo isset($GLOBALS["fresh"]) ? "set" : "unset";');
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "v3|2|v3|unset");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// Source known only at run time cannot create a global the compiler never saw from a function:
/// its scope ends with the call, so the write throws instead of being lost.
#[test]
fn test_eval_opaque_creation_of_unknown_global_throws() {
    let output = compile_and_run(r#"<?php
function put($code) {
    try { eval($code); echo "lost"; } catch (Error $e) { echo $e->getMessage(); }
}
put($argc > 0 ? '$GLOBALS["fresh"] = 7;' : '');
"#);
    assert_eq!(
        output,
        "$GLOBALS['fresh'] is not shared with this eval() call; name it in compiled code, \
         for example with `global $fresh;`"
    );
}

/// A fragment sees a shared global that is not defined yet, or unset by compiled code, as
/// undefined with PHP's warning, and one that holds null as defined.
#[test]
fn test_eval_undefined_shared_global_warns() {
    let output = compile_and_run_capture(r#"<?php
function show() { eval('echo "[", $GLOBALS["g"], "]";'); }
function drop() { unset($GLOBALS["g"]); }
show();
$g = "v" . $argc;
show();
$g = null;
show();
drop();
show();
"#);
    assert!(output.success, "{}", output.stderr);
    let warnings = output.stdout.matches("Undefined global variable $g").count()
        + output.stderr.matches("Undefined global variable $g").count();
    assert_eq!(warnings, 2, "stdout={} stderr={}", output.stdout, output.stderr);
    assert!(output.stdout.contains("v1]"), "{}", output.stdout);
}

/// A builtin's by-reference output cannot create a global that would end with the function call.
#[test]
fn test_eval_builtin_reference_to_unknown_global_throws() {
    let output = compile_and_run(r#"<?php
function run($code) {
    try { eval($code); echo "lost|"; } catch (Error $e) { echo substr($e->getMessage(), 0, 17), "|"; }
}
run($argc > 0 ? 'mb_parse_str("x=1", $GLOBALS["fresh"]);' : '');
run($argc > 0 ? '$a = [&$GLOBALS["fresh"]]; $a[0] = 3;' : '');
eval($argc > 0 ? 'mb_parse_str("x=1", $GLOBALS["main"]); echo $GLOBALS["main"]["x"];' : '');
"#);
    assert_eq!(output, "$GLOBALS['fresh']|$GLOBALS['fresh']|1");
}

/// An undefined global passed by value warns once per read; passed by reference it does not.
#[test]
fn test_eval_undefined_global_argument_warns_by_value_only() {
    let output = compile_and_run_capture(r#"<?php
eval('function take($v) {} function fill(&$r) { $r = 5; }
class K { function __construct($v = 1) {} function m($v) {} static function s($v) {} }
take($GLOBALS["m1"]);
take(v: $GLOBALS["m2"]);
$k = new K($GLOBALS["m3"]);
$k->m($GLOBALS["m4"]);
K::s($GLOBALS["m5"]);
$f = function($v) {};
$f($GLOBALS["m6"]);
take(0, $GLOBALS["m7"]);
fill($GLOBALS["ref"]);
take($GLOBALS["ref"]);
echo $GLOBALS["ref"];');
"#);
    assert!(output.success, "{}", output.stderr);
    let all = format!("{}{}", output.stdout, output.stderr);
    for name in ["m1", "m2", "m3", "m4", "m5", "m6", "m7"] {
        let warning = format!("Undefined global variable ${name} ");
        assert_eq!(all.matches(&warning).count(), 1, "{name}: {all}");
    }
    assert!(!all.contains("variable $ref"), "{all}");
    assert!(output.stdout.trim_end().ends_with('5'), "{}", output.stdout);
}

/// A key selects a global by its PHP bytes, however the source escapes them, UTF-8 or not.
#[test]
fn test_eval_globals_key_escapes_select_one_global() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function put() { eval('$GLOBALS["\xC3\xA9"] = "a"; $GLOBALS["\xFF"] = "b";'); }
function show() { eval('$k = "\xC3\xA9"; $b = "\xFF"; echo $GLOBALS["é"], $GLOBALS[$k], $GLOBALS[$b];'); }
$é = "z";
put();
show();
echo $é;
eval('$GLOBALS["\xC3\xA9"] .= "c"; unset($GLOBALS["\xFF"]); echo $GLOBALS["é"], isset($GLOBALS["\xFF"]) ? "set" : "unset";');
echo $é;
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "aabaacunsetac");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// Taking a reference to an undefined global defines it as null, visible to later calls.
#[test]
fn test_eval_reference_to_undefined_global_defines_it() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function bind() { eval('$r =& $GLOBALS["g"]; echo "[", $GLOBALS["g"], "]"; $r = 5; echo $GLOBALS["g"];'); }
function bind_only() { eval('$r =& $GLOBALS["h"];'); }
function show() { eval('echo "[", $GLOBALS["h"], "]", array_key_exists("x", ["x" => $GLOBALS["h"]]) ? "ok" : "no";'); }
bind();
bind_only();
show();
eval($argc > 0 ? '$a = [&$GLOBALS["e"]]; echo "[", $GLOBALS["e"], "]"; $a[0] = 3; echo $GLOBALS["e"];' : '');
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "[]5[]ok[]3");
    assert!(!output.stderr.contains("Undefined"), "{}", output.stderr);
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A write keeps the global its key selected when its value runs the same code again.
#[test]
fn test_eval_globals_write_keeps_its_target_across_nested_eval() {
    let output = compile_and_run_with_heap_debug(r#"<?php
$set = '$GLOBALS[$k . ""] = $k === "a" ? eval(($k = "b") ? $set : "") ?? 7 : 1;';
$dot = '$GLOBALS[$k . ""] .= $k === "a" ? eval(($k = "b") ? $dot : "") ?? 7 : 1;';
$item = '$GLOBALS[$k . ""][0] = $k === "p" ? eval(($k = "q") ? $item : "") ?? 7 : 1;';
$prop = '$GLOBALS[$k . ""]->v = $k === "o" ? eval(($k = "u") ? $prop : "") ?? 7 : 1;';
$throw = '$GLOBALS[$k . ""] = $k === "a" ? eval(($k = "b") ? "try { eval(\$throw); } catch (Exception \$e) {} return 8;" : "") : throw new Exception("x");';
if ($argc > 5) { $set = $dot = $item = $prop = $throw = ''; }
$a = $b = "-";
$p = [0]; $q = [0];
$o = new stdClass; $u = new stdClass; $o->v = 0; $u->v = 0;
$k = "a"; eval($set); echo $a, $b, "|";
$k = "a"; eval($dot); echo $a, $b, "|";
$k = "p"; eval($item); echo $p[0], $q[0], "|";
$k = "o"; eval($prop); echo $o->v, $u->v, "|";
$k = "a"; eval($throw); echo $a, $b, "|";
function f($k, $set) { global $a, $b; eval($set); echo $a, $b; }
f("a", $set);
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "71|7711|71|71|811|71");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A superglobal that fragments name only through `$GLOBALS` is shared between function calls.
#[test]
fn test_eval_globals_superglobal_write_survives_the_call() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function put() { eval('$GLOBALS["_GET"]["x"] = 1; $GLOBALS["_SERVER"]["zz"] = 5; $GLOBALS["_SESSION"] = ["s" => 7];'); }
function show() { eval('echo $GLOBALS["_GET"]["x"], $GLOBALS["_SERVER"]["zz"], $GLOBALS["_SESSION"]["s"];'); }
function probe() { eval('echo isset($GLOBALS["_GET"]) ? "y" : "n", isset($GLOBALS["_SESSION"]) ? "y" : "n", $GLOBALS["_SESSION"], "|";'); }
probe();
put();
show();
probe_unset();
function probe_unset() { eval('unset($GLOBALS["_SESSION"]);'); eval('echo "|", isset($GLOBALS["_SESSION"]) ? "y" : "n";'); }
"#);
    assert!(output.success, "{}", output.stderr);
    let all = format!("{}{}", output.stdout, output.stderr);
    assert_eq!(all.matches("Undefined global variable $_SESSION").count(), 1, "{all}");
    assert!(output.stdout.starts_with("yn"), "{}", output.stdout);
    assert!(output.stdout.ends_with("|157|n"), "{}", output.stdout);
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// Run-time-only source cannot create a superglobal that would vanish with the function call.
#[test]
fn test_eval_globals_unshared_superglobal_write_throws() {
    let output = compile_and_run_with_heap_debug(r#"<?php
$code = '$GLOBALS["_SESS" . "ION"]["x"] = 1;';
if ($argc > 5) { $code = ''; }
function run($code) { try { eval($code); echo "lost"; } catch (Error $e) { echo $e->getMessage(); } }
run($code);
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "$GLOBALS['_SESSION'] is not shared with this eval() call; name it in compiled code, \
         for example with `isset($_SESSION);`",
    );
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A global or superglobal that only class methods name in compiled code is shared with `eval()`.
#[test]
fn test_eval_shares_globals_that_only_methods_name() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class A {
    static function put($code) { global $q; $q = 1; $_SESSION["a"] = 1; eval($code); }
    function show() { global $q; echo $q, $_SESSION["a"], $_SESSION["b"] ?? "lost"; }
}
$code = '$GLOBALS["q"] = 2; $_SESSION["b"] = 3;';
if ($argc > 5) { $code = ''; }
A::put($code);
(new A)->show();
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "213");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// A superglobal that only fragments name stays defined after a fragment stores null in it.
#[test]
fn test_eval_globals_superglobal_keeps_a_stored_null() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function put() { eval('$GLOBALS["_SESSION"] = null; $GLOBALS["_REQUEST"] = null;'); }
function show() { eval('echo "[", $GLOBALS["_SESSION"], $GLOBALS["_REQUEST"], "]";'); }
function drop() { eval('unset($GLOBALS["_SESSION"]);'); }
put();
show();
drop();
eval('echo "[", $GLOBALS["_REQUEST"], "]";');
show();
"#);
    assert!(output.success, "{}", output.stderr);
    let all = format!("{}{}", output.stdout, output.stderr);
    assert!(output.stdout.starts_with("[][]["), "{all}");
    assert_eq!(all.matches("Undefined global variable").count(), 1, "{all}");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}
