//! Purpose:
//! End-to-end coverage for locals whose binding may be missing on one path: a plain store after a
//! branch that returned replaces the value whatever class the branch stored, and a body checked on
//! demand from inside a loop of another body widens its own maybe-missing reads.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected outputs are php 8.5's (`php -n`); the run is under heap debug and must end clean.

use crate::support::*;

/// A local assigned one class in an `if` that returns, then another class after it, is the second class at its read, whatever statements sit between (a short ternary, a closure, a clone): the missing-binding `null` the read view carried made the second store merge into the first class (`elephc-hnb1`, Doctrine's `PersistentCollection::matching`).
#[test]
fn test_second_store_after_a_returning_branch_replaces_the_class() {
    let source = r####"<?php
interface CP { public function load(int $a, int $b): array; }
interface EP { public function load(int $a): array; }
class CPi implements CP { public function load(int $a, int $b): array { return [$a, $b]; } }
class EPi implements EP { public function load(int $a): array { return [$a]; } }
class U { public function cp(): CP { return new CPi; } public function ep(): EP { return new EPi; } }
final class A {
    public function u(): U { return new U; }
    public function plain(bool $many): array {
        if ($many) { $p = $this->u()->cp(); return $p->load(1, 2); }
        $p = $this->u()->ep();
        return $p->load(1);
    }
    public function afterShortTernary(bool $many, array $o): array {
        if ($many) { $p = $this->u()->cp(); return $p->load(1, 2); }
        $x = $o ?: [1];
        $p = $this->u()->ep();
        return $many ? [$x] : $p->load(count($x));
    }
    public function afterClosure(bool $many, array $o): array {
        if ($many) { $p = $this->u()->cp(); return $p->load(1, 2); }
        $x = $o ?: array_map(static fn (string $s): string => strtoupper($s), $o);
        $p = $this->u()->ep();
        return $p->load(count($x));
    }
    public function afterClone(int $c): array {
        if ($c > 5) { $p = $this->u()->cp(); return array_merge($p->load(1, 2), []); }
        $e = $c > 3 ? 1 : 2;
        $c = clone new DateTime("2020-01-01");
        $p = $this->u()->ep();
        return $e === 1 ? [] : array_merge($p->load($e));
    }
}
$a = new A;
echo json_encode([$a->plain(true), $a->plain(false)]), "\n";
echo json_encode([$a->afterShortTernary(true, []), $a->afterShortTernary(false, [])]), "\n";
echo json_encode([$a->afterClosure(true, []), $a->afterClosure(false, ['a'])]), "\n";
echo json_encode([$a->afterClone(9), $a->afterClone(4), $a->afterClone(1)]), "\n";"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "[[1,2],[1]]\n[[1,2],[1]]\n[[1,2],[1]]\n[[1,2],[],[2]]\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A method inferred on demand while another body's loop is being checked starts outside any loop: its maybe-missing read still widens with `null`, so the inferred return type is `?int` and the boxed NULL is returned as php's NULL instead of being coerced to 0.
#[test]
fn test_a_body_checked_from_inside_a_loop_widens_its_own_maybe_missing_reads() {
    let source = r####"<?php
class R {
    public function maybe(int $n) {
        if ($n > 5) { $v = 1; }
        return @$v;
    }
}
$r = new R;
for ($i = 0; $i < 8; $i += 7) {
    var_dump($r->maybe($i));
}"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "NULL\nint(1)\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A copy of a possibly unbound local into storage that cannot widen (a reference alias, a `static`, the profiler listener's `$usageIndexReference = $usageIndexValue` in a `finally`) is accepted: the `null` the missing binding adds to the read is the warning path of the read, not a type the storage must hold (symfony's `ProfilerListener::onKernelResponse`).
#[test]
fn test_a_copy_of_a_maybe_unbound_local_into_fixed_storage_compiles() {
    let source = r####"<?php
class S { private int $u = 5; public function &getUsageIndex(): int { return $this->u; } public function get(): int { return $this->u; } }
function f(?S $session, bool $c) {
    if ($session instanceof S) {
        $v = $r = &$session->getUsageIndex();
        $r = PHP_INT_MIN;
    }
    try {
        if ($c) { return 1; }
    } finally {
        if ($session instanceof S) {
            $r = $v;
        }
    }
    return $session ? $session->get() : -1;
}
function t1(bool $c) { $r = 0; $q = &$r; if ($c) { $v = 1; } $q = $v; return $r; }
function t16(bool $c) { if ($c) { $v = 1; } static $k = 0; $k = $v; return $k; }
function t27(bool $c) { static $k = 0; $r = &$k; if ($c) { $v = 1; } $r = $v; return $k; }
$s = new S;
echo f($s, false), "\n", f($s, true), "\n", f(null, false), "\n";
echo t1(true), t16(true), t27(true), "\n";"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "5\n1\n-1\n111\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `$b = &$z` on a name nothing assigned yet creates `$z` holding null, as php does.
#[test]
fn test_reference_to_an_unassigned_name_creates_it() {
    let source = r####"<?php
function t31() { $b = &$z; $z = 2; return [$b, $z]; }
function t32() { $b = &$z; return $b; }
echo json_encode(t31()), json_encode(t32()), "\n";"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[2,2]null\n");
}

/// A maybe-null store (an `int|null` call result, a maybe-unbound copy) through a `=&` alias, a static, a reference to a static, a by-reference capture or an element append stores php's null, not 0: the cell of the whole alias group is boxed (php 8.5, `php -n`).
#[test]
fn test_a_maybe_null_store_into_a_reference_cell_boxes_the_alias_group() {
    let source = r####"<?php
function maybe($a) { return $a > 5 ? 3 : null; }
function t1() { $v = maybe($GLOBALS['argc']); $r = 5; $r = &$v; var_dump($r); $r = $v; var_dump($r); }
function t2() { $v = maybe($GLOBALS['argc']); $r = 5; $q = &$r; $q = $v; var_dump($r); }
function t3() { static $s = 5; $v = maybe($GLOBALS['argc']); $s = $v; var_dump($s); }
function t4() { $v = maybe($GLOBALS['argc']); $r = 5; $f = function () use (&$r, $v) { $r = $v; }; $f(); var_dump($r); }
function t5() { $a = &$unbound; var_dump($a); $b = 7; $c = &$b; $c = $unbound2 ?? null; var_dump($b); }
function t6() { $v = maybe($GLOBALS['argc']); $arr = [1, 2]; $ref = &$arr; $ref[] = $v; var_dump($arr); $q = [1]; $r = &$q; $q[] = $v; var_dump($r); }
function t7() { static $s = 1; $v = maybe($GLOBALS['argc']); $r = &$s; $r = $v; var_dump($s); }
t1(); t2(); t3(); t4(); t5(); t6(); t7();
"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    let expected = r####"NULL
NULL
NULL
NULL
NULL
NULL
NULL
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  NULL
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  NULL
}
NULL
"####;
    assert_eq!(out.stdout.trim_end(), expected.trim_end());
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A store of another type (string, null) through a reference alias, a static, a by-reference capture or an array append reaches every name of the group instead of a raw box pointer (`php -n`).
#[test]
fn test_another_typed_store_through_a_reference_cell_keeps_its_value() {
    let source = r####"<?php
function a1() { $r = 1; $q = &$r; $q = "s"; var_dump($r); }
function a2() { static $s = 1; $s = "x"; var_dump($s); }
function a3() { $r = 1; $f = function () use (&$r) { $r = "z"; }; $f(); var_dump($r); }
function a4() { $r = 1; $q = &$r; $q = null; var_dump($r); }
function a5() { $r = [1]; $q = &$r; $q[] = null; var_dump($r); }
a1(); a2(); a3(); a4(); a5();
"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    let expected = r####"string(1) "s"
string(1) "x"
string(1) "z"
NULL
array(2) {
  [0]=>
  int(1)
  [1]=>
  NULL
}
"####;
    assert_eq!(out.stdout.trim_end(), expected.trim_end());
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Alias chains, statics aliased by a local, by-reference captures, loops and the top level widen their whole group; a group that only ever stores its own type is not boxed (`php -n`).
#[test]
fn test_reference_alias_groups_widen_together_and_one_typed_cells_stay_raw() {
    let source = r####"<?php
function maybe($a) { return $a > 5 ? 3 : null; }
function u1() { $a = &$v; var_dump($a); $a = 5; var_dump($v); }
function u2() { static $s = 1; $r = &$s; $r = maybe($GLOBALS['argc']); var_dump($s); $r = "str"; var_dump($s); }
function u3() { $x = 1; $y = &$x; $z = &$y; $z = "abc"; var_dump($x, $y); $x = null; var_dump($z); }
function u4() { $n = 0; $inc = function () use (&$n) { $n++; }; $inc(); $inc(); var_dump($n); }
function u5() { $log = ""; $add = function ($s) use (&$log) { $log .= $s; }; $add("a"); $add("b"); var_dump($log); $log = null; $add("c"); var_dump($log); }
function u6() { $t = 0; for ($i = 0; $i < 3; $i++) { $r = &$t; $r += $i; } var_dump($t); $r = 1.5; var_dump($t); }
function u7() { $arr = [1]; $q = &$arr; for ($i = 0; $i < 3; $i++) { $q[] = $i > 0 ? null : "s"; } var_dump($arr); }
u1(); u2(); u3(); u4(); u5(); u6(); u7();
$g = 1; $h = &$g; $h = null; var_dump($g); $h = "top"; var_dump($g);
"####;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    let expected = r####"NULL
int(5)
NULL
string(3) "str"
string(3) "abc"
string(3) "abc"
NULL
int(2)
string(2) "ab"
string(1) "c"
int(3)
float(1.5)
array(4) {
  [0]=>
  int(1)
  [1]=>
  string(1) "s"
  [2]=>
  NULL
  [3]=>
  NULL
}
NULL
string(3) "top"
"####;
    assert_eq!(out.stdout.trim_end(), expected.trim_end());
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
