//! Purpose:
//! Regression tests for the internal array pointer being part of the array value: it follows
//! copies, mutations, by-name calls and `eval()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by running the fixture under PHP.
//! - The last two tests run with heap debugging, which poisons freed blocks.

use crate::support::*;

/// Appends, `unset()`, overwrites, growth and list-to-hash promotion keep the pointer;
/// sorts and the stack operations rewind it, and `array_push()` leaves it alone.
#[test]
fn test_array_pointer_survives_the_mutations_php_keeps_it_through() {
    let out = compile_and_run(
        r#"<?php
function s($t, $a) { echo $t, ": k=", var_export(key($a), true), " c=", var_export(current($a), true), "\n"; }
$a=[1]; next($a); $a[]=2; s("append after end",$a);
$a=[1,2]; end($a); next($a); $a[]=3; s("append after next off",$a);
$a=[1,2]; prev($a); $a[]=3; s("append after prev off",$a);
$a=[]; $a[]=5; s("append to empty",$a);
$a=[1,2,3]; next($a); unset($a[1]); s("unset current",$a);
$a=[1,2,3]; next($a); unset($a[0]); s("unset before",$a);
$a=[1,2,3]; end($a); unset($a[2]); s("unset current last",$a); $a[]=9; s(" then append",$a);
$a=[1,2,3]; next($a); $a[0]=7; s("overwrite",$a);
$a=[1,2,3]; next($a); array_pop($a); s("pop",$a);
$a=[1,2,3]; next($a); array_push($a,4); s("push",$a);
$a=[1,2,3]; next($a); array_shift($a); s("shift",$a);
$a=[1,2,3]; next($a); array_unshift($a,0); s("unshift",$a);
$a=[1,2,3]; next($a); array_splice($a,0,0); s("splice",$a);
$a=[3,1,2]; next($a); sort($a); s("sort",$a);
$a=[3,1,2]; next($a); usort($a,fn($x,$y)=>$x<=>$y); s("usort",$a);
$a=[3,1,2]; next($a); ksort($a); s("ksort",$a);
$a=[3,1,2]; next($a); asort($a); s("asort",$a);
$a=[3,1,2]; next($a); shuffle($a); echo "shuffle: ",key($a),"\n";
$a=[3,1,2]; next($a); foreach($a as &$v){} unset($v); s("foreach ref",$a);
$h1=["x"=>1,"y"=>2]; next($h1); $h1["z"]=3; s("hash add",$h1);
$h2=["x"=>1,"y"=>2,"z"=>3]; end($h2); unset($h2["x"]); s("hash unset before",$h2); echo var_export(prev($h2),true),"\n";
$h3=[1,2]; next($h3); $h3["s"]=3; s("to hash",$h3);
$a=range(1,4); next($a); for($i=0;$i<40;$i++) $a[]=$i; s("after grow",$a);
"#,
    );
    assert_eq!(
        out,
        r#"append after end: k=1 c=2
append after next off: k=2 c=3
append after prev off: k=2 c=3
append to empty: k=0 c=5
unset current: k=2 c=3
unset before: k=1 c=2
unset current last: k=NULL c=false
 then append: k=3 c=9
overwrite: k=1 c=2
pop: k=0 c=1
push: k=1 c=2
shift: k=0 c=2
unshift: k=0 c=0
splice: k=0 c=1
sort: k=0 c=1
usort: k=0 c=1
ksort: k=0 c=3
asort: k=1 c=1
shuffle: 0
foreach ref: k=1 c=1
hash add: k='y' c=2
hash unset before: k='z' c=3
2
to hash: k=1 c=2
after grow: k=1 c=2
"#
    );
}

/// A copy, a by-value parameter, a property, an array element and a by-reference parameter
/// each see the pointer the array carries, and moving a copy leaves the source alone.
#[test]
fn test_array_pointer_is_copied_with_the_array() {
    let out = compile_and_run(
        r#"<?php
function s($t, $a) { echo $t, ": k=", var_export(key($a), true), " c=", var_export(current($a), true), "\n"; }
$a=[1,2,3]; next($a); $b=$a; s("copy",$b); next($b); s("orig",$a); s("copy moved",$b);
$a=[3,1,2]; next($a); $b=$a; $b[]=4; s("copy then write",$b);
function f($x){ s("by value",$x); next($x); s(" in f",$x);} $a=[1,2,3]; next($a); f($a); s("after f",$a);
$a=[1,2]; next($a); $o=new stdClass; $o->p=$a; s("prop",$o->p); next($o->p); s("prop moved",$o->p); s("orig",$a);
$n=[[1,2],[3,4]]; next($n[0]); echo current($n[0]), current($n[1]), "\n";
echo end($n)[0], "\n";
function g() { return [5,6]; } echo current(g()), "\n";
function h(array &$r) { next($r); } $a=[1,2,3]; h($a); echo current($a), "\n";
$m = [1, "two", [3]]; next($m); echo current($m), key($m), "\n";
for ($i=0;$i<3;$i++) { $z=[7,8]; echo current($z); next($z); } echo "\n";
"#,
    );
    assert_eq!(
        out,
        r#"copy: k=1 c=2
orig: k=1 c=2
copy moved: k=2 c=3
copy then write: k=1 c=1
by value: k=1 c=2
 in f: k=2 c=3
after f: k=1 c=2
prop: k=1 c=2
prop moved: k=NULL c=false
orig: k=1 c=2
23
3
5
2
two1
777
"#
    );
}

/// `next`, `prev`, `end`, `reset`, `current` and `key` called through a string variable,
/// `call_user_func()` or `call_user_func_array()` act on the caller's array.
#[test]
fn test_pointer_builtins_called_by_name_move_the_callers_pointer() {
    let out = compile_and_run(
        r#"<?php
function s($t, $a) { echo $t, ": k=", var_export(key($a), true), " c=", var_export(current($a), true), "\n"; }
$a=[1,2,3]; $f='next'; echo $f($a), current($a), "\n";
$f='end'; $f($a); echo key($a), "\n";
$f='prev'; echo $f($a), key($a), "\n";
$f='current'; echo $f($a), "\n";
echo call_user_func('key', $a), "\n";
echo call_user_func_array('reset', [&$a]), key($a), "\n";
foreach (['next', 'next', 'next', 'prev'] as $name) { var_dump($name($a)); }
"#,
    );
    assert_eq!(
        out,
        r#"22
2
21
2
1
10
int(2)
int(3)
bool(false)
bool(false)
"#
    );
}

/// Compiled code and `eval()` read and move one pointer, and `eval()` keeps it through
/// `unset()`, `array_push()`, promotion to a hash and copies.
#[test]
fn test_eval_shares_the_array_pointer_with_compiled_code() {
    let out = compile_and_run(
        r#"<?php
$a=[1,2,3]; next($a); eval('echo current($a);');
eval('next($a);'); echo current($a), "\n";
$a=[1,2,3]; $b=$a; eval('next($a);'); echo current($a), current($b), "\n";
eval('$h=[1,2,3]; next($h); unset($h[0]); echo key($h); array_push($h,4); echo key($h); $h["s"]=5; echo key($h), "\n";');
eval('$h=[1,2,3]; end($h); unset($h[2]); var_dump(key($h)); $h[]=9; echo key($h), "\n";');
eval('$h=[1,2]; next($h); $h["s"]=3; echo key($h), current($h), "\n";');
eval('$h=[1,2,3]; next($h); $c=$h; next($c); echo current($h), current($c); $f="prev"; $f($c); echo current($c), current($h), "\n";');
"#,
    );
    assert_eq!(
        out,
        r#"23
21
111
NULL
3
12
2322
"#
    );
}

/// Regression: shuffling a list that `unset()` turned into a hash, then passing it by name,
/// crashed because the hash was not loaded into the register the shuffle helper reads.
#[test]
fn test_shuffle_of_a_hash_receiver_relinks_the_right_table() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a=[1,2,3]; unset($a[2]); $f="count"; shuffle($a); echo $f($a); $a=[5]; echo "B";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"2B"#);
}

/// Regression: `array_push()` onto a hash held in a local that a by-name call widened took an
/// extra reference on reload and freed the table the local still pointed at.
#[test]
fn test_array_push_on_a_hash_passed_by_name_keeps_one_owner() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a=[1,2,3]; unset($a[1]); array_push($a,4); foreach($a as $v) echo $v; array_push($a,5); foreach($a as $v) echo $v; $f='next'; $a=[1,2,3]; echo $f($a);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"13413452"#);
}

/// Regression: a by-name call widens the array local to `mixed`, and every mutating builtin
/// that ran on it before then leaked the reference it unboxed.
#[test]
fn test_mutating_builtins_on_a_local_widened_by_name_leave_the_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function h(array &$r): void {}
$a = [1, 2, 3];
array_push($a, 4);
echo array_push($a, 5), ":", array_pop($a), ":";
array_unshift($a, 0, -1);
array_shift($a);
$b = $a;
array_splice($a, 1, 1);
$x = array_splice($a, 0, 1, [7, 8, 9, 10, 11]);
for ($i = 0; $i < 3; $i++) { array_splice($a, 0, 1, [$i, $i]); }
next($a);
echo current($a), ":";
$f = "h";
$f($a);
echo implode(",", $a), ":", implode(",", $b), ":", implode(",", $x);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "5:5:2:2,2,1,0,8,9,10,11,2,3,4:-1,1,2,3,4:-1");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Inside `eval()`, moving the pointer of a nested array leaves the copies of its container,
/// and an element reference write keeps the container's pointer.
#[test]
fn test_eval_nested_array_pointer_does_not_move_in_copies() {
    let out = compile_and_run(
        r#"<?php
$code = $argc > 0 ? '$n = [[1, 2]]; $copy = $n; next($n[0]); echo current($n[0]), current($copy[0]), ";";
$o = new stdClass; $o->p = [1, 2]; $q = $o->p; next($o->p); echo current($o->p), current($q), ";";
function set_x(&$v) { $v = 9; }
$a = ["x" => 0, "y" => 2]; next($a); set_x($a["x"]); echo key($a);' : '';
eval($code);
"#,
    );
    assert_eq!(out, "21;21;y");
}

/// A pointer mover evaluates a computed property name and its receiver once, so the array it
/// read is the one it writes back.
#[test]
fn test_pointer_mover_evaluates_a_dynamic_property_place_once() {
    let out = compile_and_run(
        r#"<?php
class Holder { public array $a = [1, 2, 3]; public array $b = [4, 5, 6]; }
function pick(): string { static $n = 0; $n++; echo "pick;"; return $n % 2 ? 'a' : 'b'; }
function make(Holder $h): Holder { echo "make;"; return $h; }
function t(): void {
    $o = new Holder;
    echo next($o->{pick()}), ";";
    echo current($o->a), ";", current($o->b), ";", json_encode($o->b), ";";
    echo end(make($o)->b), ";", current($o->b), ";";
    $name = 'a';
    echo next(make($o)->$name), ";", current($o->a), ";";
}
t();
"#,
    );
    assert_eq!(out, "pick;2;2;4;[4,5,6];make;6;6;make;3;3;");
}
