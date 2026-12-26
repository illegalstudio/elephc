//! Purpose:
//! Checks that compiled code and runtime `eval()` fragments share one storage for every program
//! global: writes, unsets and reference bindings made by either side are visible to the other
//! while the fragment runs and after it returns.
//!
//! Called from:
//! - Codegen CI through the eval test module.
//!
//! Key details:
//! - Runtime-selected source keeps every fragment on the interpreter bridge.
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
    ];
    assert_bundle_with(&cases, |source| {
        let output = compile_and_run_with_heap_debug(source);
        assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
        output.stdout
    });
}
