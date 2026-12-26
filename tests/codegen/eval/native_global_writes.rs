//! Purpose:
//! Checks that compiled code and runtime `eval()` fragments share one storage for every program
//! global: writes, unsets and reference bindings made by either side are visible to the other
//! while the fragment runs and after it returns.
//!
//! Called from:
//! - Codegen CI through the eval test module.
//!
//! Key details:
//! - Runtime-selected source keeps a fragment on the interpreter bridge. The `literal_*` cases mix
//!   it with literal fragments, which are compiled but share the same scope.
//! - The cases run as one program under `--heap-debug`, so a value owned twice or leaked by any
//!   of them fails the bundle. Expected output comes from PHP 8.3.

use crate::support::*;

/// Every way either side can change a global is visible to the other, with balanced ownership.
#[test]
fn test_eval_native_global_writes_bundle() {
    let cases = [
        // Compiled function writes, seen by the running fragment and after it.
        BundleCase {
            name: "compiled_function_write",
            source: r#"<?php
function repro_setit() { global $repro_q; $repro_q = "new"; }
$repro_q = "old";
eval($argc > 0 ? 'repro_setit(); echo $repro_q, "\n";' : '');
echo $repro_q, "\n";
"#,
            expected: r#"new
new
"#,
        },
        // Interpreted writes, seen by compiled code while the fragment runs.
        BundleCase {
            name: "interpreted_write",
            source: r#"<?php
function evalwrite_show() { global $evalwrite_q; echo "[", $evalwrite_q, "]\n"; }
function evalwrite_bump() { global $evalwrite_q; $evalwrite_q++; }
$evalwrite_q = 1;
eval($argc > 0 ? '$evalwrite_q = 5; evalwrite_show(); evalwrite_bump(); evalwrite_show(); $evalwrite_q += 10; evalwrite_show(); echo $evalwrite_q, "\n";' : '');
evalwrite_show(); echo $evalwrite_q, "\n";
"#,
            expected: r#"[5]
[6]
[16]
16
[16]
16
"#,
        },
        // A global only compiled methods name.
        BundleCase {
            name: "global_only_methods_name",
            source: r#"<?php
class onlymethod_T { public function m() { global $onlymethod_only; $onlymethod_only = [1, 2]; } }
$onlymethod_t = new onlymethod_T;
eval($argc > 0 ? '$onlymethod_t->m(); var_dump($onlymethod_only); $onlymethod_only[] = 3;' : '');
class onlymethod_U { public static function show() { global $onlymethod_only; var_dump($onlymethod_only); } }
onlymethod_U::show();
"#,
            expected: r#"array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
"#,
        },
        // Methods, constructors, destructors and an implicit `__toString()`.
        BundleCase {
            name: "methods_and_magic_methods",
            source: r#"<?php
class tostring_T { public function __toString(): string { global $tostring_q; $tostring_q = "ts" . strlen($tostring_q); return "S"; } 
 public static function st() { global $tostring_q; $tostring_q .= "|st"; } public function __construct() { $GLOBALS['tostring_q'] .= "|ctor"; }
 public function __destruct() { global $tostring_q; $tostring_q .= "|dtor"; } }
$tostring_q = "old";
eval($argc > 0 ? '$tostring_t = new tostring_T; echo $tostring_q, "\n"; echo "$tostring_t $tostring_q\n"; tostring_T::st(); echo $tostring_q, "\n"; $tostring_t = null; echo $tostring_q, "\n";' : '');
echo $tostring_q, "\n";
"#,
            expected: r#"old|ctor
S ts8
ts8|st
ts8|st|dtor
ts8|st|dtor
"#,
        },
        // `unset()` from either side.
        BundleCase {
            name: "unset",
            source: r#"<?php
function unset_show() { global $unset_q; var_dump($unset_q); }
function unset_un() { unset($GLOBALS['unset_q']); }
function unset_has() { return isset($GLOBALS['unset_q']); }
function unset_mk() { $GLOBALS['unset_q'] = "made"; }
$unset_q = "v";
eval($argc > 0 ? 'unset($unset_q); var_dump(isset($unset_q), unset_has()); unset_mk(); var_dump($unset_q); unset_un(); var_dump(isset($unset_q)); unset_mk(); unset_un();' : '');
var_dump(isset($unset_q), array_key_exists('unset_q', $GLOBALS));
unset_show();
"#,
            expected: r#"bool(false)
bool(false)
string(4) "made"
bool(false)
bool(false)
bool(false)
NULL
"#,
        },
        // Replaced objects are destroyed at the PHP-observable point.
        BundleCase {
            name: "object_lifetimes",
            source: r#"<?php
class objects_D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n, "\n"; } }
function objects_clear() { global $objects_o; $objects_o = null; echo "cleared\n"; }
function objects_put($n) { global $objects_o; $objects_o = new objects_D($n); }
$objects_o = new objects_D("a");
eval($argc > 0 ? 'objects_clear(); objects_put("b"); echo $objects_o->n, "\n"; $objects_o = new objects_D("c"); echo "x\n"; objects_clear(); objects_put("d"); $objects_o->n = "dd"; unset($objects_o); echo "end\n"; objects_put("e");' : '');
echo $objects_o->n, "\n"; $objects_o = null; echo "fin\n";
"#,
            expected: r#"~a
cleared
b
~b
x
~c
cleared
~dd
end
e
~e
fin
"#,
        },
        // Reference sets created by the interpreter include the compiled name.
        BundleCase {
            name: "reference_sets",
            source: r#"<?php
function refs_setit($refs_v) { global $refs_q; $refs_q = $refs_v; }
function refs_app(&$refs_r) { $refs_r .= "app"; }
$refs_q = "old"; $refs_o = 1;
eval($argc > 0 ? '$refs_a = &$refs_q; refs_setit("n1"); echo $refs_a, $refs_q, "\n"; $refs_a = "viaa"; echo $refs_q, "\n"; refs_app($refs_q); echo $refs_a, $refs_q, "\n"; refs_app($refs_a); echo $refs_q, "\n";' : '');
echo $refs_q, "\n"; refs_setit("n2"); echo $refs_q, "\n";
eval($argc > 0 ? 'echo $refs_a, "\n"; $refs_a = "back";' : ''); echo $refs_q, "\n";
eval($argc > 0 ? '$refs_z = "zed"; $refs_q = &$refs_z; refs_setit("n3"); echo $refs_z, "\n"; $refs_copy = $refs_q; refs_setit("n4"); echo $refs_copy, $refs_z, "\n"; $refs_arr = [&$refs_q]; refs_setit("n5"); echo $refs_arr[0], "\n"; $refs_arr[0] = "elem";' : '');
echo $refs_q, "\n";
eval($argc > 0 ? 'unset($refs_q); refs_setit("fresh"); echo $refs_q, $refs_z, "\n"; $refs_q = &$refs_z; unset($refs_z); $refs_f = function() use (&$refs_q) { $refs_q .= "cl"; }; $refs_f(); echo $refs_q, "\n"; refs_setit("n6"); $refs_f(); echo $refs_q, "\n";' : '');
$refs_c = $refs_q; $refs_q = "last"; echo $refs_c, $refs_q, "\n";
eval($argc > 0 ? '$refs_f(); echo $refs_q, "\n";' : ''); echo $refs_q, "\n";
"#,
            expected: r#"n1n1
viaa
viaaappviaaapp
viaaappapp
viaaappapp
n2
n2
back
n3
n3n4
n5
elem
freshelem
elemcl
n6cl
n6cllast
lastcl
lastcl
"#,
        },
        // Compiled reads copy out of a reference set, and compiled `unset` leaves it.
        BundleCase {
            name: "compiled_reads_and_unset_of_a_reference",
            source: r#"<?php
function e1_app2(&$e1_r) { global $e1_q; $e1_q = "x"; $e1_r .= "y"; }
function e1_get() { global $e1_q; return $e1_q; }
function e1_id($e1_v) { $e1_v .= "!"; return $e1_v; }
function e1_pass() { global $e1_q; $l = $e1_q; $l .= "L"; $e1_arr = [$e1_q, 'k' => $e1_q]; $e1_q = "chg"; return $l . $e1_arr[0] . $e1_arr['k'] . e1_id($e1_q) . $e1_q; }
function e1_un() { unset($GLOBALS['e1_q']); }
function e1_setit($e1_v) { global $e1_q; $e1_q = $e1_v; }
$e1_q = "old";
eval($argc > 0 ? 'e1_app2($e1_q); echo $e1_q, "\n";' : '');
eval($argc > 0 ? '$e1_a = &$e1_q; e1_app2($e1_q); echo $e1_a, "\n"; e1_app2($e1_a); echo $e1_q, "\n"; echo e1_pass(), "\n"; echo e1_get(), $e1_a, "\n";' : '');
$e1_b = $e1_q; $e1_q .= "Z"; echo $e1_b, $e1_q, "\n"; echo e1_pass(), "\n"; 
$e1_q = [1]; $e1_m = $e1_q; $e1_m[] = 2; $e1_q[] = 3; echo json_encode([$e1_m, $e1_q]), "\n";
eval($argc > 0 ? 'echo json_encode($e1_a), "\n"; $e1_a[] = 4; e1_un(); var_dump(isset($e1_q)); echo json_encode($e1_a), "\n"; e1_setit("re"); echo $e1_q, json_encode($e1_a), "\n";' : '');
echo $e1_q, "\n";
"#,
            expected: r#"xy
xy
xy
xyLxyxychg!chg
chgchg
chgchgZ
chgZLchgZchgZchg!chg
[[1,2],[1,3]]
[1,3]
bool(false)
[1,3,4]
re[1,3,4]
re
"#,
        },
        // Array writes from both sides, with and without a reference set.
        BundleCase {
            name: "array_writes",
            source: r#"<?php
function e2_setit($e2_v) { global $e2_q; $e2_q = $e2_v; }
function e2_show() { global $e2_q; echo json_encode($e2_q), "\n"; }
function e2_push($e2_v) { global $e2_q; $e2_q[] = $e2_v; }
$e2_q = [1, 2];
eval($argc > 0 ? 'e2_push(9); $e2_q[] = 10; e2_show(); $e2_q["n"] = 5; e2_push(["z"]); unset($e2_q[0]); e2_show(); $e2_c = $e2_q; e2_push(1); echo count($e2_c), count($e2_q), "\n"; $e2_r = &$e2_q; e2_push(3); $e2_r[] = 4; e2_show(); e2_setit([5]); echo json_encode($e2_r), json_encode($e2_c), "\n"; unset($e2_q); e2_show(); e2_setit(7); echo $e2_q, json_encode($e2_r), "\n";' : '');
e2_show();
"#,
            expected: r#"[1,2,9,10]
{"1":2,"2":9,"3":10,"n":5,"4":["z"]}
56
{"1":2,"2":9,"3":10,"n":5,"4":["z"],"5":1,"6":3,"7":4}
[5]{"1":2,"2":9,"3":10,"n":5,"4":["z"]}
null
7[5]
7
"#,
        },
        // Fragments running inside functions and methods.
        BundleCase {
            name: "function_and_method_fragments",
            source: r#"<?php
function e4_setit($e4_v) { global $e4_q; $e4_q = $e4_v; }
function e4_rd() { global $e4_q; return $e4_q; }
function e4_f($e4_c) { $e4_q = "local"; eval($e4_c); echo $e4_q, "\n"; }
$e4_q = "old";
e4_f($argc > 0 ? '$e4_q .= "L"; e4_setit("glob"); echo $e4_q, "\n"; echo e4_rd(), "\n"; function e4_eg() { global $e4_q; $e4_q .= "+"; e4_setit($e4_q . "-"); return $e4_q; } echo e4_eg(), "\n";' : '');
echo $e4_q, "\n";
class e4_K { private $v = 1; public function run($e4_c) { global $e4_q; $e4_q = "k"; eval($e4_c); return $e4_q; } public function s() { global $e4_q; $e4_q .= $this->v; } }
echo (new e4_K())->run($argc > 0 ? '$this->s(); echo $e4_q, "\n"; $e4_q .= "e"; $this->s();' : ''), $e4_q, "\n";
"#,
            expected: r#"localL
glob
glob+-
localL
glob+-
k1
k1e1k1e1
"#,
        },
        // Values already read keep their value when compiled code replaces the global.
        BundleCase {
            name: "captured_operands",
            source: r#"<?php
function operands_setit($operands_v) { global $operands_q; $operands_q = $operands_v; return "r"; }
$operands_q = "old" . $argc;
eval($argc > 0 ? '$operands_x = [$operands_q, operands_setit([1]), $operands_q]; echo json_encode($operands_x), "\n"; foreach ($operands_q as $operands_v) { operands_setit("gone"); echo $operands_v, "\n"; } echo $operands_q, "\n"; $operands_q = ["k" => ["a" => 1]]; ' : '');
echo json_encode($operands_q), "\n";
"#,
            expected: r#"["old1","r",[1]]
1
gone
{"k":{"a":1}}
"#,
        },
        // Declared-only globals, thrown exceptions, nested eval and `$argc`.
        BundleCase {
            name: "declarations_throws_and_nested_eval",
            source: r#"<?php
function vars_decl() { global $vars_n1; }
function vars_setn() { global $vars_n2; $vars_n2 = null; }
function vars_thr() { global $vars_q; $vars_q = "thrown"; throw new Exception("x"); }
$vars_q = 3;
eval($argc > 0 ? 'vars_decl(); vars_setn(); var_dump($vars_n1, $vars_n2); try { vars_thr(); } catch (Exception $vars_e) { echo $vars_q, "\n"; } $vars_v = get_defined_vars(); echo $vars_v["vars_q"], isset($vars_v["vars_n1"]) ? 1 : 0, array_key_exists("vars_n1", $vars_v) ? 1 : 0, "\n"; echo $argc, count($argv), "\n"; $argc = 50;' : '');
echo $vars_q, $argc, "\n";
try { eval($argc > 0 ? '$vars_q = "a"; vars_thr();' : ''); } catch (Exception $vars_e) { echo $vars_q, "\n"; }
eval($argc > 0 ? 'eval(\'vars_thr2(); echo $vars_q, "\n";\');' : '');
function vars_thr2() { global $vars_q; $vars_q = "nested"; }
echo $vars_q, "\n";
"#,
            expected: r#"NULL
NULL
thrown
thrown01
11
thrown50
thrown
nested
nested
"#,
        },
        // Alternating writes in a loop.
        BundleCase {
            name: "loop",
            source: r#"<?php
function loopnum_inc() { global $loopnum_sum; $loopnum_sum++; }
$loopnum_sum = 0;
for ($loopnum_i = 0; $loopnum_i < 5; $loopnum_i++) { eval($argc > 0 ? '$loopnum_sum = $loopnum_sum + $loopnum_i;' : ''); loopnum_inc(); }
echo $loopnum_sum, "\n";
"#,
            expected: r#"15
"#,
        },
        // Compiled literal fragments write through a reference set made by an interpreted one.
        BundleCase {
            name: "literal_writes_to_a_reference_set",
            source: r#"<?php
function m1_rd() { global $m1_q; return $m1_q; }
$m1_q = 1;
eval($argc > 0 ? '$m1_alias = &$m1_q;' : '');
eval('$m1_q = 2;');
eval($argc > 0 ? 'echo $m1_alias, $m1_q, m1_rd(), "\n"; $m1_alias = 3;' : '');
echo $m1_q, "\n";
eval('$m1_q = $m1_q + 1; echo $m1_q, "\n";');
eval($argc > 0 ? 'echo $m1_alias, $m1_q, m1_rd(), "\n";' : '');
eval('unset($m1_q);');
eval($argc > 0 ? 'echo $m1_alias, isset($m1_q) ? "set" : "unset", "\n";' : '');
"#,
            expected: r#"222
3
4
444
4unset
"#,
        },
        // The same inside functions, and literal reads copy out of the set.
        BundleCase {
            name: "literal_fragments_in_functions",
            source: r#"<?php
function m4_rd() { global $m4_q; return $m4_q; }
function m4_w($c) { global $m4_q; eval($c); }
function m4_lit() { global $m4_q; eval('$m4_q = 2;'); echo $m4_q, "\n"; }
function m4_lit2() { global $m4_q; eval('$m4_q = $m4_q . "x"; echo $m4_q, "\n";'); }
$m4_q = 1;
eval($argc > 0 ? '$m4_alias = &$m4_q;' : '');
m4_lit();
eval($argc > 0 ? 'echo $m4_alias, $m4_q, m4_rd(), "\n"; $m4_alias = 3;' : '');
m4_lit2();
eval($argc > 0 ? 'echo $m4_alias, $m4_q, m4_rd(), "\n";' : '');
eval('$m4_copy = $m4_q;');
eval($argc > 0 ? '$m4_q = "z"; echo $m4_copy, $m4_alias, "\n";' : '');
"#,
            expected: r#"2
222
3x
3x3x3x
3xz
"#,
        },
        // Literal fragments keep no hidden owner, also when a destructor throws.
        BundleCase {
            name: "literal_fragments_and_object_lifetimes",
            source: r#"<?php
class D9 { public $n = 1; function __destruct() { echo "~D\n"; } }
function m9_peek() { global $m9_q; return isset($m9_q) ? "set" : "null"; }
$m9_q = new D9;
eval('$m9_q = $m9_q;');
eval($argc > 0 ? '$m9_q = null; echo "after\n";' : '');
echo m9_peek(), "\n";
class T9 { function __destruct() { throw new Exception("dtor"); } }
$m9_q = new T9; eval($argc > 0 ? '$m9_z = &$m9_q;' : '');
try { eval('$m9_q = 4;'); } catch (Exception $m9_e) { echo $m9_e->getMessage(), "\n"; }
echo $m9_q, "\n"; eval($argc > 0 ? 'echo $m9_z, "\n"; ' : '');
function m9_h($c) { global $m9_q; $m9_q = new T9; try { eval('$m9_q = 6;'); } catch (Exception $m9_e) { echo $m9_e->getMessage(), "\n"; } eval($c); echo $m9_q, "\n"; }
m9_h($argc > 0 ? 'echo $m9_q, "\n"; $m9_q .= "h";' : ''); echo $m9_q, "\n"; eval($argc > 0 ? 'echo $m9_z, "\n"; ' : '');
eval('$m9_y = $_SERVER["argc"]; $_GET["a"] = 1;');
function m9_sg($c) { eval('$_GET["b"] = 2;'); eval($c); } m9_sg($argc > 0 ? 'echo json_encode($_GET), "\n";' : '');
echo json_encode($_GET), "\n";
"#,
            expected: r#"~D
after
null
dtor
4
4
dtor
6
6h
6h
6h
{"a":1,"b":2}
{"a":1,"b":2}
"#,
        },
    ];
    assert_bundle_with(&cases, |source| {
        let output = compile_and_run_with_heap_debug(source);
        assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
        output.stdout
    });
}

/// Compiled code that replaces a global while a fragment is using it must not free the value the
/// fragment still reads, nor keep it alive once the fragment is done with it.
#[test]
fn test_eval_native_global_replacement_bundle() {
    let cases = [
        // Index, name, argument and case expressions replace the variable they are applied to.
        BundleCase {
            name: "replaced_while_in_use",
            source: r#"<?php
class G1So { public $s = "init"; }
class G1Aa implements ArrayAccess {
    public $v = "vv";
    function offsetExists($k): bool { return true; }
    function offsetGet($k): mixed { global $g1_aa; $g1_aa = null; return $this->v . $k; }
    function offsetSet($k, $v): void {}
    function offsetUnset($k): void { global $g1_aa; $g1_aa = null; $j = str_repeat("k", 30); echo "u", $k, $this->v, "\n"; }
}
function g1_show($v) { echo json_encode($v), "\n"; }
function g1_reset() { global $g1_q, $g1_s, $g1_o, $g1_aa; $g1_q = ["a" => str_repeat("o", 3), "b" => [1, 2], "c" => 3]; $g1_s = str_repeat("a", 3); $g1_o = new G1So; $g1_o->s = str_repeat("i", 2); $g1_aa = new G1Aa; }
function g1_arr($k) { global $g1_q; $g1_q = ["a" => str_repeat("n", 3), "b" => [7, 8], "z" => 9]; $junk = [str_repeat("j", 40), str_repeat("k", 40)]; return $k; }
function g1_clr($k) { global $g1_q; $g1_q = null; $junk = [str_repeat("j", 40)]; return $k; }
function g1_str($v) { global $g1_s; $g1_s = str_repeat("n", 3); $junk = str_repeat("j", 9); return $v; }
function g1_obj($k) { global $g1_o; $g1_o = new G1So; $g1_o->s = str_repeat("r", 3); return $k; }
function g1_thr() { global $g1_s; $g1_s = str_repeat("t", 3); throw new Exception("thr"); }
function g1_run($c) { global $g1_q, $g1_s; g1_reset(); eval($c); g1_show([$g1_q, $g1_s]); }
$n = $argc > 0 ? '' : 'return;';
g1_run($n . 'unset($g1_q[g1_arr("a")]);');
g1_run($n . 'unset($g1_q[g1_clr("a")]);');
g1_run($n . 'g1_show($g1_q[g1_arr("a")]); g1_show($g1_q["b"][g1_arr(0)] > 0);');
g1_run($n . 'g1_show($g1_q[g1_arr("a")] ?? "d"); g1_show(isset($g1_q[g1_clr("a")])); g1_show(empty($g1_q[g1_arr("z")]));');
g1_run($n . 'global $g1_o; g1_show($g1_o->{g1_obj("s")}); $g1_o->s = "p"; g1_show($g1_o->{g1_obj("s")} ?? 1); unset($g1_o->{g1_obj("x")}); g1_show($g1_o->s);');
g1_run($n . 'g1_show(str_pad($g1_s, strlen(g1_str("zzzzzzzz")), "-")); g1_show(str_pad($g1_s ?? "", strlen(g1_str("zzzz")), "+"));');
g1_run($n . 'g1_show(array_key_exists(g1_arr("c"), $g1_q)); g1_show(implode(g1_str(","), [$g1_s, $g1_s]));');
g1_run($n . 'try { g1_show(str_pad($g1_s, g1_thr())); } catch (Exception $e) { echo $e->getMessage(), "\n"; }');
g1_run($n . 'switch ($g1_s) { case g1_str("x"): echo "one\n"; break; case "nnn": echo "live\n"; break; default: echo "def\n"; }');
g1_run($n . 'switch ($g1_q["a"]) { case g1_arr("x"): echo "no\n"; break; case "ooo": g1_clr(1); echo "hit\n"; }');
g1_run($n . 'global $g1_aa; g1_show($g1_aa["k"]); g1_reset(); unset($g1_aa["k"]);');
g1_run($n . 'function g1_in() { global $g1_q; unset($g1_q[g1_arr("a")]); return $g1_q["b"][g1_arr(1)]; } g1_show(g1_in());');
"#,
            expected: r#"[{"b":[7,8],"z":9},"aaa"]
[null,"aaa"]
"nnn"
true
[{"a":"nnn","b":[7,8],"z":9},"aaa"]
"nnn"
false
false
[{"a":"nnn","b":[7,8],"z":9},"aaa"]
"rrr"
"rrr"
"rrr"
[{"a":"ooo","b":[1,2],"c":3},"aaa"]
"aaa-----"
"nnn+"
[{"a":"ooo","b":[1,2],"c":3},"nnn"]
false
"nnn,nnn"
[{"a":"nnn","b":[7,8],"z":9},"nnn"]
thr
[{"a":"ooo","b":[1,2],"c":3},"ttt"]
live
[{"a":"ooo","b":[1,2],"c":3},"nnn"]
hit
[null,"aaa"]
"vvk"
ukvv
[{"a":"ooo","b":[1,2],"c":3},"aaa"]
8
[{"a":"nnn","b":[7,8],"z":9},"aaa"]
"#,
        },
        // Conditions, calls and nested statements keep no hidden owner afterwards.
        BundleCase {
            name: "released_after_use",
            source: r#"<?php
class G2D { function __destruct() { echo "~D\n"; } }
class G2T { function __destruct() { throw new Exception("dt"); } }
function g2_peek() { global $g2_d, $g2_t; return isset($g2_d) || isset($g2_t); }
function g2_clear($c) { global $g2_t; $g2_t = null; return $c; }
$n = $argc > 0 ? '' : 'return;';
$g2_d = new G2D; eval($n . 'if ($g2_d) { $g2_d = null; echo "after if\n"; }');
$g2_d = new G2D; eval($n . 'switch ($g2_d) { default: $g2_d = null; echo "after switch\n"; }');
$g2_d = new G2D; eval($n . 'is_object($g2_d); $g2_d = null; echo "after call\n";');
$g2_d = new G2D; eval($n . 'echo strlen(eval(\'if ($g2_d) { $g2_d = null; echo "after nested\n"; } return "x";\')), "\n";');
$g2_d = new G2D; eval($n . 'function g2_in() { global $g2_d; if ($g2_d) { $g2_d = null; echo "after body\n"; } return "xy"; } echo strlen(g2_in()), "\n";');
$g2_t = new G2T; eval($n . 'try { echo is_a($g2_t, g2_clear("G2T")) ? "is\n" : "not\n"; } catch (Exception $e) { echo $e->getMessage(), "\n"; }');
var_dump(g2_peek());
"#,
            expected: r#"~D
after if
~D
after switch
~D
after call
~D
after nested
1
~D
after body
2
dt
bool(false)
"#,
        },
        // Every call form owns an argument's array or object only while reading it.
        BundleCase {
            name: "element_arguments",
            source: r#"<?php
class G3D { public $n; public $p = 1; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n, "\n"; } }
class G3A extends G3D implements ArrayAccess { public $in = ["x" => 1];
  function offsetExists($k): bool { return true; } function offsetGet($k): mixed { global $g3; $g3 = null; $j = str_repeat("j", 40); return $this->n . $k; }
  function offsetSet($k, $v): void {} function offsetUnset($k): void {} }
function g3_f($v) { global $g3; $g3 = null; echo "in ", json_encode($v), "\n"; return 1; }
function g3_ref(&$v) { $v = 9; }
function g3_two($a, $b) { echo json_encode([$a, $b]), "\n"; }
function g3_put($k) { global $g3; $g3 = ["k" => [5, 6], "m" => 7]; $j = [str_repeat("j", 40)]; return $k; }
class G3M { function f($v) { g3_f($v); } static function s($v) { g3_f($v); } function r(&$v) { $v = 8; } }
$n = $argc > 0 ? '' : 'return;'; $f = "g3_f"; $o = new G3M;
$g3 = ["d" => new G3D("a"), "k" => 1]; eval($n . 'g3_f($g3["k"]); echo "z\n";');
$g3 = ["d" => new G3D("b"), "k" => 1]; eval($n . '$f($g3["k"]); echo "z\n";');
$g3 = ["d" => new G3D("c"), "k" => 1]; eval($n . '$o->f($g3["k"]); echo "z\n";');
$g3 = ["d" => new G3D("d"), "k" => 1]; eval($n . 'G3M::s($g3["k"]); echo "z\n";');
$g3 = new G3A("e"); eval($n . '$f($g3["k"]); echo "z\n";');
$g3 = new G3A("f"); eval($n . 'g3_f($g3["k"]); echo "z\n";');
$g3 = new G3D("g"); eval($n . '$f($g3->p); echo "z\n";');
$g3 = ["k" => [1, 2], "m" => 3]; eval($n . 'g3_ref($g3["m"]); $o->r($g3["k"][1]); $r = "g3_ref"; $r($g3["k"][0]); $r($g3["new"]); echo json_encode($g3), "\n";');
$g3 = ["k" => [1, 2], "m" => 3]; eval($n . '$t = "g3_two"; $t($g3[g3_put("k")][1], $g3["m"]);');
$g3 = ["a" => new G3A("h")]; eval($n . '$f($g3["a"]["k"]); echo "z\n";');
eval($n . '$t = "g3_two"; $t($g3["nope"] ?? 0, 1);');
g3_aa(); eval($n . '$x = $f($g3["k"]);');
class G3N { public $x; function __construct($a) { $this->x = $a; } function g($a) { return $a; } static function st($a) { return $a; } }
function g3_aa() { global $g3; $g3 = new G3A(str_repeat("v", 5)); }
$k = "G3N"; $o = new G3N(0); $c = function ($a) { return $a; }; $a = [];
g3_aa(); eval($n . '$x = $c($g3["k"]); $a[] = $x;');
g3_aa(); eval($n . '$x = $o->g($g3["k"]); $a[] = $x;');
g3_aa(); eval($n . '$x = $o?->g($g3["k"]); $a[] = $x;');
g3_aa(); eval($n . '$x = $o->{"g"}($g3["k"]); $a[] = $x;');
g3_aa(); eval($n . '$x = $k::st($g3["k"]); $a[] = $x;');
g3_aa(); eval($n . '$x = new G3N($g3["k"]); $a[] = $x->x;');
g3_aa(); eval($n . '$x = (new $k($g3["k"]))->x; $a[] = $x;');
g3_aa(); eval($n . '$x = [$o, "g"]($g3["k"]); $a[] = $x;');
g3_aa(); eval($n . '$x = ($o->g(...))($g3["k"]); $a[] = $x;');
eval($n . 'class G3E implements ArrayAccess { public $n = "e"; function offsetExists($k): bool { return true; } function offsetGet($k): mixed { g3_f(0); return $this->n . $k; } function offsetSet($k, $v): void {} function offsetUnset($k): void {} } $g3 = new G3E; $x = $c($g3["k"]); $a[] = $x;');
eval($n . 'class G3P { public $n = "p"; function __get($k) { g3_f(1); return $this->n . $k; } } $g3 = new G3P; $x = $c($g3->zz); $a[] = $x; $g3 = new G3P; $x = $o->g($g3->zz); $a[] = $x; $g3 = new G3P; $x = $f($g3->n); $a[] = $x;');
echo implode(",", $a), "\n";
"#,
            expected: r#"~a
in 1
z
~b
in 1
z
~c
in 1
z
~d
in 1
z
~e
in "ek"
z
~f
in "fk"
z
~g
in 1
z
{"k":[9,8],"m":9,"new":9}
[6,7]
~h
in "hk"
z
[0,1]
~vvvvv
in "vvvvvk"
~vvvvv
~vvvvv
~vvvvv
~vvvvv
~vvvvv
~vvvvv
~vvvvv
~vvvvv
~vvvvv
in 0
in 1
in 1
in "p"
vvvvvk,vvvvvk,vvvvvk,vvvvvk,vvvvvk,vvvvvk,vvvvvk,vvvvvk,vvvvvk,ek,pzz,pzz,1
"#,
        },
        // A global used to compute an argument is destroyed when PHP destroys it, not after the call.
        BundleCase {
            name: "argument_operands",
            source: r#"<?php
class G4D { public $p = 1; public $l = [1, 2]; public $n; function __construct($n) { $this->n = $n; }
  function __destruct() { echo "~", $this->n, " "; } function g() { return 5; } function __toString(): string { return "s"; } }
class G4M { function f($v) { return g4_f($v); } static function s($v) { return g4_f($v); } }
function g4_f($v, $w = 0) { global $g4; $g4 = null; echo "in "; return $v; }
function g4_clr($v) { global $g4; $g4 = null; echo "clr "; return $v; }
$n = $argc > 0 ? '' : 'return;'; $o = new G4M; $f = "g4_f";
foreach (['g4_f($g4->p)', 'g4_f($g4->l[1])', 'g4_f($g4->{"p"})', 'g4_f($g4->g())', 'g4_f($g4 ? 1 : 2)', 'g4_f("$g4")', 'g4_f([1, $g4->p])[1]',
  'g4_f(1, $g4->p)', '$o->f($g4->p)', 'G4M::s($g4->p)', '$f($g4->l[0])', 'max($g4->p, g4_clr(3))', 'is_object($g4) + g4_clr(3)',
  'str_pad($g4 ? $g4->l[1] : "", g4_clr(3), "-")', 'max($g4->nope ?? 4, g4_clr(3))'] as $i => $c) {
  $g4 = new G4D($i); eval($n . '$x = ' . $c . '; echo $x, " end\n";');
}
"#,
            expected: r#"~0 in 1 end
~1 in 2 end
~2 in 1 end
~3 in 5 end
~4 in 1 end
~5 in s end
~6 in 1 end
~7 in 1 end
~8 in 1 end
~9 in 1 end
~10 in 1 end
~11 clr 3 end
~12 clr 4 end
~13 clr 2-- end
~14 clr 4 end
"#,
        },
    ];
    assert_bundle_with(&cases, |source| {
        let output = compile_and_run_with_heap_debug(source);
        assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
        output.stdout
    });
}
