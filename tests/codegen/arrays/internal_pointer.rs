//! Purpose:
//! Integration tests for PHP's internal array pointer family: `key`, `current`, `next`,
//! `prev`, `reset` and `end`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries; assertions compare stdout.
//! - Every expected value in this file was produced by running the same fixture under
//!   `LC_ALL=C php` (PHP 8.4.20), not derived from the implementation.
//! - Coverage spans indexed arrays (`O(1)` ordinal reads) and associative hashes
//!   (insertion-order chain walk), the single unrecoverable invalid cursor, empty
//!   containers, `foreach` leaving the pointer alone, reassignment rewinding it, and
//!   case-insensitive/namespaced spellings.

use crate::support::*;

/// Verifies the full read/seek cycle over an indexed array, including the one-way invalid
/// cursor: after `end()` + `next()` runs off the back, `prev()` does NOT walk back in.
/// Fixture: a three-element indexed array driven through every member of the family.
#[test]
fn test_array_internal_pointer_indexed_cycle() {
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
echo current($a), "|", key($a), "|";
echo next($a), "|", key($a), "|";
echo end($a), "|", key($a), "|";
var_dump(next($a)); var_dump(key($a));
var_dump(prev($a));
echo reset($a), "|", key($a), "|";
var_dump(prev($a)); var_dump(key($a));
"#,
    );
    assert_eq!(
        out,
        "10|0|20|1|30|2|bool(false)\nNULL\nbool(false)\n10|0|bool(false)\nNULL\n"
    );
}

/// Verifies the family walks an associative hash in insertion order and reports string keys.
/// Fixture: a three-entry string-keyed hash; `prev()` from the first entry invalidates.
#[test]
fn test_array_internal_pointer_assoc_cycle() {
    let out = compile_and_run(
        r#"<?php
$a = ["x" => 1, "y" => 2, "z" => 3];
echo current($a), key($a), next($a), key($a), end($a), key($a), reset($a), key($a);
var_dump(prev($a)); var_dump(key($a));
"#,
    );
    assert_eq!(out, "1x2y3z1xbool(false)\nNULL\n");
}

/// Verifies every family member reports the empty position on an empty array.
/// Fixture: `[]`, where `key()` yields null and the other five yield false.
#[test]
fn test_array_internal_pointer_empty_array() {
    let out = compile_and_run(
        r#"<?php
$e = [];
var_dump(current($e), key($e), next($e), prev($e), reset($e), end($e));
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nNULL\nbool(false)\nbool(false)\nbool(false)\nbool(false)\n"
    );
}

/// Verifies the canonical `while (current(...) !== false) { ...; next(...); }` traversal
/// runs to completion for both storage kinds — the cursor must survive loop iterations
/// rather than being re-seeded on each one.
/// Fixture: a four-element indexed array and a three-entry hash.
#[test]
fn test_array_internal_pointer_while_traversal() {
    let out = compile_and_run(
        r#"<?php
$w = [1, 2, 3, 4];
reset($w);
while (($v = current($w)) !== false) { echo key($w), "=>", $v, " "; next($w); }
echo "|";
$h = ["a"=>1,"b"=>2,"c"=>3];
reset($h);
while (($v = current($h)) !== false) { echo key($h), "=>", $v, " "; next($h); }
"#,
    );
    assert_eq!(out, "0=>1 1=>2 2=>3 3=>4 |a=>1 b=>2 c=>3 ");
}

/// Verifies `foreach` does not move the internal pointer, by value or by reference.
/// PHP 7+ iterates an internal copy, so the pointer must sit where `next()` left it.
/// Fixture: pointer advanced to key 1, then two full `foreach` passes.
#[test]
fn test_array_internal_pointer_foreach_does_not_move_it() {
    let out = compile_and_run(
        r#"<?php
$f = [10, 20, 30];
next($f);
foreach ($f as $k => $vv) {}
var_dump(key($f));
foreach ($f as &$r) {}
unset($r);
var_dump(key($f));
"#,
    );
    assert_eq!(out, "int(1)\nint(1)\n");
}

/// Verifies binding the variable to a different array rewinds its pointer, because PHP's
/// pointer belongs to the hashtable rather than to the variable.
/// Fixture: advance the pointer, then assign a fresh array over the same local.
#[test]
fn test_array_internal_pointer_reassignment_rewinds() {
    let out = compile_and_run(
        r#"<?php
$r = [1,2,3]; next($r); $r = [4,5,6]; echo key($r), "|", current($r);
"#,
    );
    assert_eq!(out, "0|4");
}

/// Verifies string elements are returned (and persisted) correctly by the seek family.
/// Fixture: a three-element string array walked off the end.
#[test]
fn test_array_internal_pointer_string_elements() {
    let out = compile_and_run(
        r#"<?php
$t = ["a", "bb", "ccc"];
var_dump(reset($t), next($t), next($t), next($t));
"#,
    );
    assert_eq!(
        out,
        "string(1) \"a\"\nstring(2) \"bb\"\nstring(3) \"ccc\"\nbool(false)\n"
    );
}

/// Verifies `current()` preserves each element's runtime type in a heterogeneous array.
/// Fixture: int, string, float, bool and null in one array, read one position at a time.
#[test]
fn test_array_internal_pointer_heterogeneous_values() {
    let out = compile_and_run(
        r#"<?php
$m = [1, "two", 3.5, true, null];
reset($m);
var_dump(current($m)); next($m);
var_dump(current($m)); next($m);
var_dump(current($m)); next($m);
var_dump(current($m)); next($m);
var_dump(current($m));
"#,
    );
    assert_eq!(
        out,
        "int(1)\nstring(3) \"two\"\nfloat(3.5)\nbool(true)\nNULL\n"
    );
}

/// Verifies `key()` reports the real integer keys of a sparse-looking integer-keyed hash
/// rather than the cursor ordinal.
/// Fixture: a hash keyed `5` and `9`.
#[test]
fn test_array_internal_pointer_integer_hash_keys() {
    let out = compile_and_run(
        r#"<?php
$a = [5 => "a", 9 => "b"];
var_dump(key($a)); next($a); var_dump(key($a));
"#,
    );
    assert_eq!(out, "int(5)\nint(9)\n");
}

/// Verifies the family resolves case-insensitively and through a root-namespace prefix,
/// like every other PHP-visible builtin.
/// Fixture: `CURRENT`, `\key`, `Next`, `RESET` and `End` on one array.
#[test]
fn test_array_internal_pointer_case_insensitive_and_namespaced() {
    let out = compile_and_run(
        r#"<?php
$a = [7, 8];
echo CURRENT($a), "|", \key($a), "|", Next($a), "|", RESET($a), "|", End($a);
"#,
    );
    assert_eq!(out, "7|0|8|7|8");
}

/// Verifies `function_exists()` now reports the whole family, since they are registry
/// builtins rather than unknown names.
/// Fixture: a `function_exists()` probe per name.
#[test]
fn test_array_internal_pointer_function_exists() {
    let out = compile_and_run(
        r#"<?php
foreach (["key","current","next","prev","reset","end"] as $f) {
    echo function_exists($f) ? "y" : "n";
}
"#,
    );
    assert_eq!(out, "yyyyyy");
}

/// Verifies two array locals keep independent cursors, so moving one does not disturb the
/// other — each variable owns its own hidden cursor slot.
/// Fixture: two arrays advanced by different amounts.
#[test]
fn test_array_internal_pointer_independent_per_variable() {
    let out = compile_and_run(
        r#"<?php
$a = [1,2,3];
$b = [4,5,6];
next($a);
next($b); next($b);
echo key($a), "|", key($b), "|", current($a), "|", current($b);
"#,
    );
    assert_eq!(out, "1|2|2|6");
}

/// Verifies an array built INSIDE a loop body gets its pointer rewound on every iteration.
///
/// Regression: the rewind lives in the local store, but the cursor slot is created lazily
/// at the first pointer call, which the loop body lowers AFTER the store. Without the
/// loop pre-declaration pass the second iteration inherited the first iteration's cursor
/// and printed `18` where PHP prints `07`.
/// Fixture: two iterations that rebuild `$z` and then advance its pointer.
#[test]
fn test_array_internal_pointer_loop_local_rewinds_each_iteration() {
    let out = compile_and_run(
        r#"<?php
for ($i = 0; $i < 2; $i++) {
    $z = [7, 8];
    echo key($z), current($z), " ";
    next($z);
    echo key($z), current($z), " ";
}
"#,
    );
    assert_eq!(out, "07 18 07 18 ");
}

/// Verifies the family works inside a user function and that a second call to the same
/// function starts from a fresh pointer, since the cursor is a frame slot.
/// Fixture: a helper that walks a locally-built array, called twice.
#[test]
fn test_array_internal_pointer_inside_function_is_per_call() {
    let out = compile_and_run(
        r#"<?php
function walk(): string {
    $a = [1, 2, 3];
    $out = "";
    reset($a);
    while (($v = current($a)) !== false) { $out .= key($a) . ":" . $v . " "; next($a); }
    return $out;
}
echo walk(), "|", walk();
"#,
    );
    assert_eq!(out, "0:1 1:2 2:3 |0:1 1:2 2:3 ");
}

/// Verifies `current()` returns a nested array element intact, exercising the boxed
/// container retain path in `__rt_mixed_from_value`.
/// Fixture: an array of arrays walked one position forward.
#[test]
fn test_array_internal_pointer_nested_array_values() {
    let out = compile_and_run(
        r#"<?php
$n = [[1,2],[3,4]];
$x = current($n);
echo $x[0], $x[1], "|";
next($n);
$y = current($n);
echo $y[0], $y[1];
"#,
    );
    assert_eq!(out, "12|34");
}

/// Verifies the family also works inside `eval()`, so the compiled registry and the
/// magician interpreter agree on the pointer semantics.
/// Fixture: an indexed walk and an associative read, both executed through `eval()`.
#[test]
fn test_array_internal_pointer_through_eval() {
    let out = compile_and_run(
        r#"<?php
eval('$a = [10, 20, 30]; echo current($a), "|", key($a), "|"; echo next($a), "|", key($a), "|"; echo end($a), "|", key($a), "|"; var_dump(next($a)); var_dump(key($a)); echo reset($a), "|", key($a);');
echo "\n";
eval('$h = ["x"=>1,"y"=>2]; echo current($h), key($h); next($h); echo current($h), key($h);');
"#,
    );
    assert_eq!(out, "10|0|20|1|30|2|bool(false)\nNULL\n10|0\n1x2y");
}


/// The whole pointer family over a hash whose VALUES are boxed `Mixed` cells.
///
/// A hash entry carries its own `value_tag`, and `__rt_array_ptr_value` handed it straight to
/// `__rt_mixed_from_value`. Tag 7 says the payload IS a Mixed cell, and that helper's tag-7 arm
/// retains it and allocates ANOTHER cell around it — a Mixed holding a Mixed, which no display
/// path unwraps twice, so every one of these printed nothing while `key()` stayed correct.
///
/// Checked arithmetic is what boxes the values here (`2 * $n` can overflow to float), which is
/// the ordinary way an `array<string, mixed>` appears. Raw int and string payloads were always
/// right, and so was an INDEXED array of boxed cells — it delegates to `__rt_array_get_mixed_key`,
/// which understands every `value_type`. Only the hash branch boxed blind.
#[test]
fn test_pointer_family_over_a_hash_of_boxed_mixed_values() {
    let out = compile_and_run(
        r#"<?php
$n = 2;
$h = ["b" => 2 * $n, "a" => 1 * $n];
echo current($h), "|", key($h), "|";
next($h);
echo current($h), "|", key($h), "|";
reset($h);
echo current($h), "|", key($h), "|";
echo end($h), "|", key($h);
"#,
    );
    assert_eq!(out, "4|b|2|a|4|b|2|a");
}

/// The entry's own cell is returned with a retain instead of a fresh wrapper, so the caller's
/// release has to balance it. Five hundred reads would leak five hundred cells if it did not —
/// and the boxed case now allocates FEWER blocks than the raw one, because the wrapper is gone.
#[test]
fn test_repeated_pointer_reads_over_boxed_values_do_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$n = 2;
$h = ["b" => 2 * $n, "a" => 1 * $n];
$t = 0;
for ($i = 0; $i < 500; $i++) { reset($h); $t += current($h); next($h); $t += current($h); }
echo $t;
"#,
    );
    assert_eq!(out.stdout, "3000", "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// A temporary call result owns no caller-visible pointer, so lowering materializes it into a
/// hidden local; `current`/`key` read that copy exactly as PHP reads the temporary.
#[test]
fn test_pointer_family_accepts_temporary_call_results() {
    let out = compile_and_run(
        r#"<?php
function pointer_source(): array { return ["b" => 2, "a" => 1]; }
class PointerBox { public function values(): array { return [10, 20, 30]; } }
var_dump(current(pointer_source()), key(pointer_source()));
var_dump(current((new PointerBox())->values()), key((new PointerBox())->values()));
"#,
    );
    assert_eq!(out, "int(2)\nstring(1) \"b\"\nint(10)\nint(0)\n");
}

/// The pointer of an array held by a PHP reference keeps advancing inside `eval()`, where the
/// variable is a reference wrapper around the array.
#[test]
fn test_eval_internal_pointer_advances_through_a_reference() {
    let out = compile_and_run(
        r#"<?php
$code = '$a = [1, 2, 3]; $keep = [&$a]; echo next($a), next($a), current($a), key($a), ";";
$h = ["x" => 1, "y" => 2, "z" => 3]; $held = [&$h];
echo next($h), key($h), next($h), key($h), end($h), reset($h);';
eval($argc > 0 ? $code : '');
"#,
    );
    assert_eq!(out, "2332;2y3z31");
}

/// Removing entries before, at and after the pointer keeps it on the same element, whichever
/// end of the table is nearer, and a pointer that ran off the end stays just past it.
#[test]
fn test_unset_keeps_the_pointer_from_either_end() {
    let out = compile_and_run(
        r#"<?php
$h = ["a" => 1, "b" => 2, "c" => 3, "d" => 4, "e" => 5, "f" => 6];
end($h);
prev($h);
unset($h["f"]);
echo key($h);
unset($h["a"]);
echo key($h);
unset($h["c"]);
echo key($h);
unset($h["e"]);
echo key($h) ?? "-";
next($h);
unset($h["d"]);
echo key($h) ?? "-";
$h["g"] = 7;
echo key($h);
"#,
    );
    assert_eq!(out, "eee--g");
}

/// Verifies that a hash whose PHP table is full drops its empty positions on the next
/// insert, so a pointer past the end lands that many elements later, as PHP does.
#[test]
fn test_pointer_past_end_moves_when_a_full_table_drops_its_holes() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function show(array &$h) { echo key($h) ?? "F", " "; }
function appended(array &$h, int $n) { show($h); for ($i = 0; $i < $n; $i++) { $h["z$i"] = 1; show($h); } echo "|"; }
function filled(int $n) { $h = []; for ($i = 0; $i < $n; $i++) { $h["k$i"] = $i; } return $h; }
function full() { $h = filled(8); unset($h["k2"]); end($h); next($h); appended($h, 4); }
function roomy() { $h = filled(5); unset($h["k2"]); end($h); next($h); appended($h, 3); }
function sparse() { $h = filled(64); unset($h["k2"]); unset($h["k3"]); end($h); next($h); appended($h, 4); }
function listed() { $h = [0,1,2,3,4,5,6,7]; unset($h[2]); end($h); next($h); $h[] = 8; show($h); echo "|"; }
function converted() { $h = [0,1,2,3,4,5,6,7]; unset($h[2]); end($h); next($h); $h["s"] = 1; appended($h, 3); }
full(); roomy(); sparse(); listed(); converted();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "F F z1 z1 z1 |F z0 z0 z0 |F F F z2 z2 |8 |F z0 z0 z0 |"
    );
}

/// Verifies the pointer of a list whose next key jumps over removed positions, and of a
/// duplicated array, which PHP rewinds when its pointer had run past the end.
#[test]
fn test_pointer_across_key_gaps_and_duplicates() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function show(array &$h) { echo key($h) ?? "F", " "; }
function gap() { $h = [0,1,2]; unset($h[2]); next($h); next($h); $h[] = 3; show($h); $c = $h; $c["w"] = 1; show($c); echo "|"; }
function shrunk() { $h = [0,1,2,3,4,5,6,7]; unset($h[0]); unset($h[1]); end($h); unset($h[7]); unset($h[6]); $h[] = 8; show($h); echo "|"; }
function trimmed() { $h = [0,1,2]; unset($h[2]); next($h); next($h); $h[] = 3; unset($h[3]); $h[] = 4; show($h); echo "|"; }
function filled() { $h = [0,1,2,3,4,5,6,7]; unset($h[2]); end($h); unset($h[7]); $h[] = 8; show($h); $h[2] = 2; show($h); echo "|"; }
function shared() { $a = [1,2]; end($a); next($a); $b = $a; $b["s"] = 3; show($b); show($a); echo "|"; }
function back() { $h = ["a"=>1,"b"=>2]; end($h); next($h); prev($h); $h["c"] = 3; show($h); echo "|"; }
function sorted() { $h = ["a"=>3,"b"=>1,"c"=>2,"d"=>0,"e"=>5,"f"=>4,"g"=>6,"h"=>7]; unset($h["c"]); asort($h); end($h); next($h); $h["i"] = 9; show($h); }
gap(); shrunk(); trimmed(); filled(); shared(); back(); sorted();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "3 3 |F |4 |8 2 |0 F |c |i ");
}

/// Verifies that appending a key to a list that lost elements moves the next automatic key
/// to follow it, even downwards, while a hash keeps its insertion history.
#[test]
fn test_next_key_follows_a_key_appended_to_a_list_after_removals() {
    let out = compile_and_run(
        r#"<?php
function keys(array $h) { echo implode(",", array_keys($h)), "|"; }
function emptied() { $h = [0,1]; unset($h[1], $h[0]); $h[0] = 7; $h[] = 2; keys($h); }
function shortened() { $h = [0,1,2]; unset($h[2], $h[1]); $h[1] = 7; $h[] = 2; keys($h); }
function updated() { $h = [0,1,2]; unset($h[2]); $h[0] = 7; $h[] = 2; keys($h); }
function hashed() { $h = ["a" => 1]; $h[3] = 1; unset($h[3]); $h[0] = 1; $h[] = 2; keys($h); }
emptied(); shortened(); updated(); hashed();
"#,
    );
    assert_eq!(out, "0,1|0,1,2|0,1,3|a,0,4|");
}

/// Verifies that an array allocated inside retired hash storage starts on its first element,
/// whatever positions the hash had recorded there.
#[test]
fn test_new_arrays_in_retired_hash_storage_start_rewound() {
    let out = compile_and_run(
        r#"<?php
function old() { $h = []; for ($i = 0; $i < 64; $i++) { $h["k$i"] = $i; } unset($h["k0"]); }
function probe() {
    $keep = []; $bad = 0;
    for ($i = 0; $i < 400; $i++) { $a = [$i, $i + 1, $i + 2]; if ($i % 2) { $a = [$i, $i + 1]; } if (current($a) !== $i) { $bad++; } $keep[] = $a; }
    echo $bad, " ";
}
for ($r = 0; $r < 3; $r++) { old(); probe(); }
"#,
    );
    assert_eq!(out, "0 0 0 ");
}

/// A `__toString()` that replaces the variable during a sort leaves the sort's hold as the old
/// array's last owner, so the pointer is rewound before that hold is released.
#[test]
fn test_sort_rewinds_before_releasing_the_last_owner_of_its_source() {
    let out = compile_and_run(
        r#"<?php
class S { public function __construct(public string $s) {}
    public function __toString(): string { global $g; $g = [1, 2, 3, 4]; next($g); return $this->s; } }
function go(array &$a) { sort($a); }
$g = [new S("b"), "a", new S("c")];
go($g);
echo count($g), ":", current($g);
"#,
    );
    // The replacement is not the sorted array, so its own pointer stays where it was.
    assert_eq!(out, "4:2");
}

/// A `$flags` call emits both the regular and the flagged sort: each rewinds its array,
/// whether or not the other one holds its source.
#[test]
fn test_sorts_with_flags_rewind_on_both_branches() {
    let out = compile_and_run(
        r#"<?php
foreach ([SORT_REGULAR, SORT_STRING] as $flags) {
    $f = $flags + $argc - 1;
    $a = [3, 1, 2]; next($a); sort($a, $f); echo key($a), current($a), " ";
    $b = ["c", "a", "b"]; next($b); rsort($b, $f); echo key($b), current($b), " ";
    $c = [3, 1, 2]; next($c); asort($c, $f); echo key($c), current($c), " ";
    $d = [3, 1, 2]; next($d); arsort($d, $f); echo key($d), current($d), "|";
}
"#,
    );
    assert_eq!(out, "01 0c 11 03|".repeat(2));
}

/// Changing a list's layout ahead of a branch must not move its pointer. The pointer rewinds
/// only when the branch writes the array, as PHP's copy-on-write does.
#[test]
fn test_skipped_layout_changes_keep_the_pointer() {
    let out = compile_and_run(
        r#"<?php
function sorted(bool $run) {
    $a = [1, 2]; end($a); next($a); $copy = $a;
    $run && asort($a);
    echo key($a) ?? "-", key($copy) ?? "-", " ";
}
function written(int $times) {
    $a = [1, 2]; end($a); next($a); $copy = $a;
    for ($i = 0; $i < $times; $i++) { $a["x"] = 1; }
    echo key($a) ?? "-", key($copy) ?? "-", " ";
}
sorted($argc > 5); sorted($argc > 0); written($argc - 1); written($argc);
"#,
    );
    assert_eq!(out, "-- 0- -- 0- ");
}

/// A copy separated only because of a layout change still counts as shared: whichever array is
/// written or moved first rewinds alone, and a released copy leaves the other one untouched.
#[test]
fn test_separated_copies_rewind_whichever_is_written_first() {
    let out = compile_and_run(
        r#"<?php
function released(bool $run) {
    $a = [1, 2]; end($a); next($a); $copy = $a;
    $run && asort($a);
    echo key($copy) ?? "-"; unset($copy); $a[0] = 9; echo key($a) ?? "-", " ";
}
function appended(bool $run) {
    $a = [1, 2]; end($a); next($a); $copy = $a;
    $run && asort($a);
    $copy[] = 3; echo key($copy) ?? "-", key($a) ?? "-", " ";
}
function moved(bool $run) {
    $a = [1, 2]; end($a); next($a); $copy = $a;
    $run && asort($a);
    end($copy); $a[0] = 9; echo key($copy), key($a) ?? "-", " ";
}
function widened_twice(int $n) {
    $a = ["a", "b"]; end($a); next($a); $copy = $a;
    if ($n > 5) { $a["k"] = "v"; }
    if ($n > 5) { $a["j"] = 1; }
    echo key($a) ?? "-"; $copy[] = "z"; echo key($copy) ?? "-", key($a) ?? "-", " ";
}
released($argc > 5); appended($argc > 5); moved($argc > 5); widened_twice($argc);
"#,
    );
    assert_eq!(out, "-- 0- 1- -0- ");
}

/// Appending through a `mixed` value that shares a list rewinds the written copy only.
#[test]
fn test_append_through_a_mixed_copy_rewinds_only_the_copy() {
    let out = compile_and_run(
        r#"<?php
function through_mixed(mixed $a) {
    end($a); next($a); $d = $a; $d[] = "z"; echo key($d) ?? "-", key($a) ?? "-", " ";
}
function through_union(int $n) {
    $a = [1, 2]; end($a); next($a);
    $d = $n > 0 ? $a : "s"; $d[] = 3; echo key($d) ?? "-", key($a) ?? "-", " ";
}
through_mixed(["a", "b"]); through_union($argc);
"#,
    );
    assert_eq!(out, "0- 0- ");
}

/// Moving the pointer of a property, static property or element whose array is also held
/// elsewhere starts from the rewound duplicate, and leaves the other holder past the end.
#[test]
fn test_moving_a_shared_property_or_element_rewinds_the_moved_array() {
    let out = compile_and_run(
        r#"<?php
class Holder { public array $typed = [1, 2]; public mixed $boxed = [1, 2]; public $plain = [1, 2]; public static array $shared = [1, 2]; }
function show($moved, $key, $other) { echo var_export($moved, true), ":", $key ?? "-", ":", $other ?? "-", " "; }
function properties(int $n) {
    $o = new Holder;
    end($o->typed); next($o->typed); $c = $o->typed; $v = next($o->typed); show($v, key($o->typed), key($c));
    end($o->boxed); next($o->boxed); $c = $o->boxed; $v = next($o->boxed); show($v, key($o->boxed), key($c));
    end($o->plain); next($o->plain); $c = $o->plain; $v = next($o->plain); show($v, key($o->plain), key($c));
    end(Holder::$shared); next(Holder::$shared); $c = Holder::$shared; $v = next(Holder::$shared);
    show($v, key(Holder::$shared), key($c));
}
function elements(int $n) {
    $a = [[1, 2]]; end($a[0]); next($a[0]); $b = $a; $v = next($b[0]); show($v, key($b[0]), key($a[0]));
    $a = [[1, 2]]; end($a[0]); next($a[0]); $c = $a[0]; $v = next($a[0]); show($v, key($a[0]), key($c));
    $h = ["x" => [1, 2]]; end($h["x"]); next($h["x"]); $g = $h; $v = next($g["x"]); show($v, key($g["x"]), key($h["x"]));
}
properties($argc); elements($argc);
"#,
    );
    assert_eq!(out, "2:1:- 2:1:- 2:1:- 2:1:- 2:1:- 2:1:- 2:1:- ");
}

/// `eval()` separates a shared array before moving its pointer, for variables, properties,
/// static properties, parameters and calls by name.
#[test]
fn test_eval_moving_a_copied_array_rewinds_the_moved_array() {
    let out = compile_and_run(
        r#"<?php
eval('class Holder { public $p = [1, 2]; public static $s = [1, 2]; }
function show($moved, $key, $other) { echo json_encode($moved), ":", $key ?? "-", ":", $other ?? "-", " "; }
$a = [1, 2]; end($a); next($a); $b = $a; $v = next($b); show($v, key($b), key($a));
$o = new Holder; end($o->p); next($o->p); $c = $o->p; $v = next($o->p); show($v, key($o->p), key($c));
end(Holder::$s); next(Holder::$s); $c = Holder::$s; $v = next($c); show($v, key($c), key(Holder::$s));
function byRef(&$x) { $v = next($x); show($v, key($x), null); }
$a = [1, 2]; end($a); next($a); $b = $a; byRef($b); echo key($a) ?? "-", " ";
$a = [1, 2]; end($a); next($a); $b = $a; $f = "next"; $v = $f($b); show($v, key($b), key($a));');
"#,
    );
    assert_eq!(out, "2:1:- 2:1:- 2:1:- 2:1:- - 2:1:- ");
}

/// A pointer move deep inside nested arrays separates every level first, so a copy of the
/// outer array never moves with it, and keys are evaluated once.
#[test]
fn test_moving_a_nested_element_of_a_copied_array_leaves_the_copy_alone() {
    let out = compile_and_run(
        r#"<?php
function key_once() { echo "[k]"; return "x"; }
function past_end(int $n) {
    $h = [[[1, 2]]]; end($h[0][0]); next($h[0][0]); $g = $h;
    $v = next($g[0][0]); echo $v, key($h[0][0]) ?? "-", key($g[0][0]), " ";
    $s = ["x" => ["y" => [1, 2]]]; end($s["x"]["y"]); next($s["x"]["y"]); $c = $s;
    $v = next($c["x"]["y"]); echo $v, key($s["x"]["y"]) ?? "-", " ";
}
function in_range(int $n) {
    $h = [[[1, 2]]]; next($h[0][0]); $g = $h;
    $v = reset($g[0][0]); echo $v, key($h[0][0]), " ";
    $s = ["x" => ["y" => [1, 2, 3]]]; $c = $s;
    echo next($c[key_once()]["y"]), key($s["x"]["y"]), " ";
    while (($v = next($s["x"]["y"])) !== false) echo $v;
    echo key($s["x"]["y"]) ?? "-";
}
past_end($argc); in_range($argc);
"#,
    );
    assert_eq!(out, "2-1 2- 11 [k]20 23-");
}

/// Moving the pointer of a `mixed` property holding a scalar or `null` throws a catchable
/// `TypeError` instead of reading it as an array.
#[test]
fn test_moving_a_non_array_mixed_property_throws() {
    let out = compile_and_run(
        r#"<?php
class Holder { public mixed $p = 1; public mixed $s = "abc"; public mixed $n = null; }
function move(mixed $o) {
    foreach (["p", "s", "n"] as $name) {
        try { next($o->$name); echo "moved"; } catch (TypeError $e) { echo "T"; }
    }
    try { next($o->p); } catch (TypeError $e) { echo "T"; }
}
move(new Holder);
"#,
    );
    assert_eq!(out, "TTTT");
}

/// A write into a copy inside `eval()` rewinds a pointer past the end, while the only holder
/// of an array keeps it.
#[test]
fn test_eval_writing_a_copy_rewinds_a_pointer_past_the_end() {
    let out = compile_and_run(
        r#"<?php
eval('$a = [1, 2]; end($a); next($a); $b = $a; array_push($b, 3); echo key($b) ?? "-", key($a) ?? "-", " ";
$a = [1, 2]; end($a); next($a); $b = $a; $b[] = 3; echo key($b) ?? "-", key($a) ?? "-", " ";
$a = ["x" => 1]; end($a); next($a); $b = $a; array_push($b, 3); echo key($b) ?? "-", key($a) ?? "-", " ";
$a = [1, 2]; end($a); next($a); array_push($a, 3); echo key($a) ?? "-", " ";
$a = [1, 2]; end($a); next($a); $b = $a; unset($b[0]); echo key($b) ?? "-", key($a) ?? "-", " ";
$a = [1, 2]; next($a); $b = $a; array_push($b, 3); echo key($b), key($a);');
"#,
    );
    assert_eq!(out, "0- 0- x- 2 1- 11");
}

/// Inside `eval()`, an element of a copied or by-reference array moves as PHP moves it: a
/// pointer past the end rewinds only when the element is really shared, and the reads made
/// to move it are not counted as holders.
#[test]
fn test_eval_moving_nested_elements_rewinds_only_shared_ones() {
    let out = compile_and_run(
        r#"<?php
eval('function k($v) { return $v ?? "-"; }
class Holder { public $p = [[1, 2]]; public static $s = [[1, 2]]; }
$a = [[1, 2, 3, 4]]; while (($v = next($a[0])) !== false) echo $v; echo k(key($a[0])), " ";
$a = ["x" => ["y" => [1, 2, 3]]]; $b = $a; while (($v = next($a["x"]["y"])) !== false) echo $v;
echo k(key($a["x"]["y"])), key($b["x"]["y"]), " ";
$o = new Holder; end($o->p[0]); next($o->p[0]); $c = $o->p; $v = next($o->p[0]); echo k($v), k(key($c[0])), " ";
end(Holder::$s[0]); next(Holder::$s[0]); $c = Holder::$s; $v = next(Holder::$s[0]); echo k($v), k(key($c[0])), " ";
function f($a) { $v = next($a[0]); echo k($v), k(key($a[0])), " "; }
$a = [[1, 2]]; end($a[0]); next($a[0]); f($a); echo k(key($a[0])), " ";
function g(&$a) { $v = next($a[0]); echo k($v), k(key($a[0])), " "; }
g($a); echo k(key($a[0])), " ";
function h(&$a) { $v = next($a); echo k($v), k(key($a)); }
$a = [1, 2]; end($a); next($a); h($a);');
"#,
    );
    assert_eq!(out, "234- 23-0 2- 2- 21 - - - -");
}

/// Moving the pointer of an element read through an `ArrayAccess` object only calls
/// `offsetGet()`: PHP moves the returned copy and writes nothing back, compiled or in `eval()`.
#[test]
fn test_moving_an_array_access_element_never_writes_it_back() {
    let out = compile_and_run(
        r#"<?php
class Box implements ArrayAccess {
    private array $d = [[1, 2], [3, 4]];
    public function offsetExists(mixed $o): bool { return true; }
    public function offsetGet(mixed $o): mixed { echo "get "; return $this->d[$o ?? 0]; }
    public function offsetSet(mixed $o, mixed $v): void { echo "SET "; }
    public function offsetUnset(mixed $o): void {}
}
class Holder { public mixed $p = null; }
function move(mixed $a) { echo next($a[0]), "|", end($a[1]), "|"; }
function nested(mixed $a) { echo next($a["x"][0]), "|"; }
function typed(Box $a) { echo next($a[0]), "|", next($a[0]), "|"; }
function property() {
    $h = new Holder;
    $h->p = new Box;
    echo next($h->p[0]), "|";
    $h->p = [[1, 2]];
    $copy = $h->p;
    echo next($h->p[0]), current($copy[0]), "|";
}
move(new Box);
nested(["x" => new Box]);
typed(new Box);
$box = new Box;
echo end($box[1]), "|";
property();
eval('$a = new Box; echo next($a[0]), "|", next($a[0]), "|"; $w = ["x" => new Box]; echo next($w["x"][1]), "|";');
"#,
    );
    assert_eq!(out, "get 2|get 4|get 2|get 2|get 2|get 4|get 2|21|get 2|get 2|get 4|");
}

/// Moving the pointer of an element read through a magic property only calls `__get()` once:
/// PHP asks neither `__isset()` nor `__set()`, and moves a copy it never writes back.
#[test]
fn test_moving_a_magic_property_element_only_calls_get() {
    let out = compile_and_run(
        r#"<?php
class Magic {
    private array $p = [[1, 2]];
    public function __get(string $n): mixed { echo "get "; return $this->p; }
    public function __isset(string $n): bool { echo "ISSET "; return true; }
    public function __set(string $n, mixed $v): void { echo "SET "; }
    public function inside(): void { echo next($this->p[0]), "|", next($this->p[0]), "|"; }
}
class Child extends Magic {}
function move(mixed $o) { echo next($o->p[0]), "|", next($o->p[0]), "|"; }
function typed(Magic $o) { echo next($o->p[0]), "|"; }
$m = new Magic;
move($m);
typed($m);
$m->inside();
move(new Child);
"#,
    );
    assert_eq!(out, "get 2|get 2|get 2|2||get 2|get 2|");
}

/// An `ArrayObject` or `ArrayIterator` hands out its own storage, so PHP moves its element in
/// place, unless a subclass replaces `offsetGet()`. A typed property may hold the object.
#[test]
fn test_moving_an_array_object_element_moves_its_storage() {
    let out = compile_and_run(
        r#"<?php
class Own extends ArrayObject {
    public function offsetGet(mixed $k): mixed { echo "get "; return parent::offsetGet($k); }
}
class Holder { public ArrayObject $items; }
$o = new ArrayObject([[1, 2, 3]]);
echo next($o[0]), "|", key($o[0]), next($o[0]), "|";
function move(mixed $a) { echo next($a[0]), "|", key($a[0]), "|"; }
move(new ArrayObject([[1, 2]]));
move(new ArrayIterator([[1, 2]]));
move(new Own([[1, 2]]));
$h = new Holder;
$h->items = new ArrayObject([[1, 2]]);
echo next($h->items[0]), "|", key($h->items[0]);
"#,
    );
    assert_eq!(out, "2|13|2|1|2|1|get 2|get 0|2|1");
}

/// A pointer move refuses a missing or null element with PHP's `TypeError`, creating it as
/// null where its array can hold one, and a string offset with PHP's `Error`.
#[test]
fn test_moving_a_missing_element_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
function f(array $a) {
    try { next($a["nope"]); } catch (TypeError $e) { echo $e->getMessage(), "|"; }
    try { end($a["x"]["y"]); } catch (TypeError $e) { echo "TE|"; }
    echo json_encode($a), "|";
}
function g(mixed $m) {
    try { next($m[0][0]); } catch (Error $e) { echo $e->getMessage(), "|"; }
}
f(["k" => [1, 2]]);
g(["abc"]);
$t = ["k" => [1, 2]];
try { next($t["nope"]); } catch (TypeError $e) { echo "TE|"; }
var_dump(isset($t["nope"]));
"#,
    );
    assert_eq!(
        out,
        "next(): Argument #1 ($array) must be of type array, null given|TE|\
         {\"k\":[1,2],\"nope\":null,\"x\":{\"y\":null}}|\
         Cannot create references to/from string offsets|TE|bool(false)\n"
    );
}

/// An element of a call's result moves as a temporary, evaluating the call once.
#[test]
fn test_moving_an_element_of_a_call_result() {
    let out = compile_and_run(
        r#"<?php
function g() { echo "g "; return [[1, 2]]; }
class K { function m() { return ["x" => [[1, 2]]]; } }
echo next(g()[0]), "|", next((new K)->m()["x"][0]);
"#,
    );
    assert_eq!(out, "g 2|2");
}

/// Moving the copy read through `offsetGet()` or `__get()` raises PHP's notice, compiled and
/// in `eval()`.
#[test]
fn test_moving_an_overloaded_element_raises_the_notice() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($n, $m) { echo "[$n $m]"; return true; });
class Box implements ArrayAccess {
    public function offsetExists(mixed $o): bool { return true; }
    public function offsetGet(mixed $o): mixed { return [1, 2]; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
class Magic { private $h = [[1, 2]]; public function __get(string $n): mixed { return $this->h; } }
function box(mixed $a) { echo next($a[0]), "|"; }
function magic(mixed $a) { echo next($a->h[0]), "|"; }
box(new Box);
magic(new Magic);
eval('class Held { private $h = [[1, 2]]; public function __get($n) { return $this->h; } }
$b = new Box; echo next($b[0]), "|"; $m = new Held; echo next($m->h[0]);');
"#,
    );
    let element = "[8 Indirect modification of overloaded element of Box has no effect]2|";
    let property = "[8 Indirect modification of overloaded property Magic::$h has no effect]2";
    let held = property.replace("Magic", "Held");
    assert_eq!(out, format!("{element}{property}|{element}{held}"));
}

/// In `eval()`, an `ArrayObject` element moves in its storage, a `__get()` root is a copy,
/// and a missing element is a `TypeError`.
#[test]
fn test_eval_moving_overloaded_and_missing_elements() {
    let out = compile_and_run(
        r#"<?php
eval('class Magic { private $h = [[1, 2]]; function __get($n) { return $this->h; } }
$o = new ArrayObject([[1, 2, 3]]); echo next($o[0]), next($o[0]), current($o[0]), "|";
$m = new Magic; echo @next($m->h[0]), @next($m->h[0]), "|";
$a = []; try { next($a["nope"]); } catch (TypeError $e) { echo "TE|"; } echo json_encode($a), "|";
$b = ["k" => 5]; try { end($b["k"]); } catch (TypeError $e) { echo $e->getMessage(); }');
"#,
    );
    assert_eq!(
        out,
        "233|22|TE|{\"nope\":null}|end(): Argument #1 ($array) must be of type array, int given"
    );
}

/// An element under a computed property name is written back, and a call-result element
/// runs its call before its index.
#[test]
fn test_moving_computed_property_and_call_result_elements() {
    let out = compile_and_run(
        r#"<?php
function box() { $s = new stdClass; $s->a = [[1, 2, 3]]; return $s; }
$s = box(); $n = 'a'; next($s->$n[0]); echo current($s->a[0]), next($s->{'a'}[0]), "|";
function arr() { echo "arr "; return [[1, 2]]; }
function key_() { echo "key "; return 0; }
echo next(arr()[key_()]);
"#,
    );
    assert_eq!(out, "23|arr key 2");
}

/// In `eval()`, a string offset cannot be moved, a non-array local is a `TypeError`, and
/// moving attached storage gives back every cell it held.
#[test]
fn test_eval_refusing_pointer_moves_and_releasing_storage() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval('for ($i = 0; $i < 20; $i++) { $o = new ArrayObject([[1, 2, 3]]); next($o[0]); }
$s = "ab"; try { next($s[0]); } catch (Error $e) { echo $e->getMessage(), "|"; }
$a = 1; try { next($a); } catch (TypeError $e) { echo $e->getMessage(), "|", $a; }');
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "Cannot create references to/from string offsets|next(): Argument #1 ($array) must be of type array, int given|1"
    );
    assert!(out.stderr.contains("live_blocks=0"), "{}", out.stderr);
}

/// Refusing a non-array through a boxed by-reference receiver gives back nothing it did not
/// take, even when the `TypeError` unwinds the frame that holds it.
#[test]
fn test_refusing_a_non_array_receiver_does_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function move_it(mixed $x) { next($x); }
function push_it(mixed $x) { array_push($x, 1); }
for ($i = 0; $i < 20; $i++) {
    try { move_it(1); } catch (TypeError $e) { echo "m"; }
    try { push_it(1); } catch (TypeError $e) { echo "p"; }
}
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "mp".repeat(20));
    assert!(out.stderr.contains("live_blocks=0"), "{}", out.stderr);
}
