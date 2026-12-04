//! Purpose:
//! Regressions for the static type of regex capture outputs and the frame storage behind it.
//!
//! Called from:
//! - The system codegen integration tests.
//!
//! Key details:
//! - `preg_match_all()` without `$flags` or `$offset` writes `array<array<string>>`, so a capture
//!   row is a typed string array that array builtins and `array` returns accept directly.
//! - An output variable the function has not used before starts as an empty array of the capture
//!   type. It used to be a boxed `Mixed` cell while the checker typed it as an array, which gave
//!   typed consumers the box instead of the array.
//! - Calls that pass `$flags` or `$offset` keep `array<mixed>` cells.
//! - Rebinding a typed output falls back to the `array<mixed>` contract it had before. A rebind
//!   on one path of a branch makes the local `mixed` for the checker and for lowering alike.

use crate::support::*;

/// Runs a fixture under heap debugging and returns its stdout once the run is leak free.
fn run_clean(source: &str) -> String {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    out.stdout
}

/// Capture rows of a first-use output reach `array_unique()`, `array_map()`, `in_array()`,
/// `array_slice()`, `foreach` and `sort()` as string arrays, with and without matches. The checker
/// used to reject `array_unique($m[1])` because the row was typed `mixed`.
#[test]
fn preg_match_all_capture_rows_feed_typed_array_consumers() {
    let out = run_clean(r#"<?php
declare(strict_types=1);
function consume(string $s): void {
    preg_match_all('/(\w)(\w*)/', $s, $m);
    $unique = array_unique($m[1]);
    echo count($unique), ':', implode(',', $unique), ':';
    echo implode('', array_map(fn(string $c): string => strtoupper($c), $m[1])), ':';
    echo in_array('beta', $m[0], true) ? 'y' : 'n', ':', implode(',', array_slice($m[0], 1)), ':';
    foreach ($m[2] as $i => $tail) { echo $i, strlen($tail); }
    $rows = $m;
    sort($rows[1]);
    echo ':', implode('', $rows[1]), ':', count($m), count($m[0]), "\n";
}
consume('alpha beta gamma beta');
consume('');
"#);
    assert_eq!(out, "3:a,b,g:ABGB:y:beta,gamma,beta:04132433:abbg:34\n0:::n::::30\n");
}

/// A first-use `preg_match()` output is the string array the checker says it is: `array_map()`
/// over it used to print garbage and `array_unique()` used to fail in the backend, because the
/// local was a boxed `Mixed` cell.
#[test]
fn preg_match_first_use_output_feeds_typed_array_consumers() {
    let out = run_clean(r#"<?php
declare(strict_types=1);
function consume(): void {
    preg_match('/(a)(b)(a)/', 'aba', $m);
    $unique = array_unique($m);
    echo count($unique), ':', implode(',', $unique), ':';
    echo implode('', array_map(fn(string $c): string => strtoupper($c), $m)), ':';
    foreach ($m as $i => $v) { echo $i, '=', strtoupper($v), ' '; }
    echo in_array('b', $m, true) ? 'y' : 'n', implode(',', array_slice($m, 1)), "\n";
}
consume();
"#);
    assert_eq!(out, "3:aba,a,b:ABAABA:0=ABA 1=A 2=B 3=A ya,b,a\n");
}

/// A capture row is returned from a function declared `array`, directly and through
/// `array_map()` and `array_unique()`, and the caller reads it as an array of strings.
#[test]
fn preg_match_all_capture_rows_return_through_array_declarations() {
    let out = run_clean(r#"<?php
declare(strict_types=1);
function lens(array $words): int { $n = 0; foreach ($words as $w) { $n += strlen($w); } return $n; }
function words(string $s): array { preg_match_all('/\w+/', $s, $matches); return $matches[0]; }
function initials(string $s): array {
    preg_match_all('/(\w)\w*/', $s, $matches);
    return array_map(fn(string $c): string => strtoupper($c), $matches[1]);
}
function archives(string $s): array {
    preg_match_all('/lib\w+\.a/', $s, $matches);
    return array_unique($matches[0]);
}
$w = words('alpha beta gamma');
echo lens($w), ':', in_array('beta', $w, true) ? 'y' : 'n', ':', $w[1], ':', implode('', initials('alpha beta gamma')), ':';
$a = archives('libexample.a libfoo.a libexample.a');
echo count($a), ':', $a[0], ':', implode(',', $a), "\n";
"#);
    assert_eq!(out, "14:y:beta:ABG:2:libexample.a:libexample.a,libfoo.a\n");
}

/// Typed captures keep PHP's shapes: one empty row per group without matches, empty strings
/// for unmatched groups, missing rows and cells for `isset()` and `??`, and an initialized output
/// left untouched by a pattern that fails to compile.
#[test]
fn preg_match_all_typed_captures_keep_no_match_rows_and_stale_output() {
    let out = run_clean(r#"<?php
function run(): void {
    $n = preg_match_all('/(x)(y)?/', 'abc', $m);
    echo $n, ':', count($m), ':', count($m[0]), ':', count($m[1]), ':', count($m[2]), "\n";
    $n = preg_match_all('/(a)(b)?(c)?/', 'a ab abc', $g);
    echo $n, ':', json_encode($g), "\n";
    foreach ($g as $i => $row) { foreach ($row as $j => $cell) { echo ' ', $i, $j, '=', $cell === '' ? '-' : $cell; } }
    echo "\n", strlen($g[2][0]), strtoupper($g[1][2]), ':', isset($g[2][1]) ? 'set' : 'unset', ':', isset($g[7]) ? 'set' : 'unset', ':', $g[9][0] ?? 'dflt', "\n";
    $keep = [['keep']];
    $r = @preg_match_all('/(/', 'a', $keep);
    echo var_export($r, true), ':', $keep[0][0], "\n";
}
run();
"#);
    assert_eq!(out, r#"0:3:0:0:0
3:[["a","ab","abc"],["a","a","a"],["","b","b"],["","","c"]]
 00=a 01=ab 02=abc 10=a 11=a 12=a 20=- 21=b 22=b 30=- 31=- 32=c
0A:set:unset:dflt
false:keep
"#);
}

/// One variable reused by a typed call, a `PREG_SET_ORDER` call and `preg_match()` holds each
/// result in turn, and a branch joins a typed and a flag-shaped output.
#[test]
fn preg_match_all_flag_calls_keep_mixed_capture_cells() {
    let out = run_clean(r#"<?php
function f(bool $set): void {
    preg_match_all('/(\d)(\w)/', '1a 2b', $m);
    echo implode(',', $m[2]), '|';
    preg_match_all('/(\d)(\w)/', '1a 2b', $m, PREG_SET_ORDER);
    echo $m[1][2], '|', count($m), '|';
    if ($set) { preg_match_all('/(\d)/', '7 8', $j); } else { preg_match_all('/(\d)/', '7 8', $j, PREG_SET_ORDER); }
    echo json_encode($j), "\n";
    preg_match('/(\d)/', '5', $m);
    echo $m[1], "\n";
}
f(true); f(false);
"#);
    assert_eq!(out, r#"a,b|b|2|[["7","8"],["7","8"]]
5
a,b|b|2|[["7","7"],["8","8"]]
5
"#);
}

/// Typed captures are written through a by-reference `array` parameter, a by-reference closure
/// capture, a top-level variable and a named `matches:` argument.
#[test]
fn preg_match_all_typed_captures_write_reference_destinations() {
    let out = run_clean(r#"<?php
function collect(array &$matches): int { return preg_match_all('/a|b/', 'abba', $matches); }
function viaClosure(): string {
    $m = [];
    $run = function () use (&$m): void { preg_match_all('/\d+/', '10 20 30', $m); };
    $run();
    return implode('+', $m[0]);
}
$out = [];
echo collect($out), ':', implode('', $out[0]), "\n";
echo viaClosure(), "\n";
preg_match_all('/\w+/', 'top level words', $top);
echo count($top[0]), $top[0][2], "\n";
echo preg_match_all(subject: 'named', pattern: '/[aeiou]/', matches: $named), implode('', $named[0]), "\n";
"#);
    assert_eq!(out, "4:abba\n10+20+30\n3words\n2ae\n");
}

/// A first-use output starts as an empty array of the capture type, so it stays a valid array
/// when the pattern fails to compile. This is the one place the typed storage differs from PHP,
/// which leaves such a variable unset (`null`), and keeps the previous iteration's captures in the
/// loop below. A branch that skips the call still leaves the variable unset.
#[test]
fn regex_first_use_output_is_an_empty_array_after_a_failed_compile() {
    let out = run_clean(r#"<?php
function failing(string $pattern): void {
    $r = @preg_match_all($pattern, 'a', $all);
    echo var_export($r, true), ':', json_encode($all), ':', count($all), "\n";
    $r = @preg_match($pattern, 'a', $one);
    echo var_export($r, true), ':', json_encode($one), ':', count($one), "\n";
}
function looped(): void {
    foreach (['/a/', '/(/', '/b(c)/'] as $pattern) {
        $r = @preg_match_all($pattern, 'abcbc', $m);
        echo var_export($r, true), ':', json_encode($m), "\n";
    }
}
function joined(bool $c): void {
    if ($c) { preg_match_all('/\d/', 'a1b2', $m); } else { $m = [['z']]; }
    echo implode(',', $m[0]), ':';
    if ($c) { preg_match_all('/\d/', '34', $late); }
    echo isset($late) ? count($late[0]) : 'unset', "\n";
}
failing('/(/');
looped();
joined(true); joined(false);
"#);
    assert_eq!(
        out,
        "false:[]:0\nfalse:[]:0\n1:[[\"a\"]]\nfalse:[]\n2:[[\"bc\",\"bc\"],[\"c\",\"c\"]]\n1,2:2\nz:unset\n",
    );
}

/// A typed capture output can still be rebound, as it could while it was `array<mixed>`: to one
/// of its own rows or cells, to an unrelated array, inside a branch and inside a loop, with and
/// without an assignment before the call. Each function used to be accepted and must stay so;
/// the narrower capture type alone would reject them with "cannot reassign $m".
#[test]
fn preg_match_all_typed_output_can_be_rebound() {
    let out = run_clean(r#"<?php
function row(): void { preg_match_all('/a/', 'aa', $m); $m = $m[0]; echo count($m), implode('', array_unique($m)), '|'; }
function cell(): void { preg_match_all('/(a)(b)/', 'ab', $m); $m = $m[2][0]; echo $m, '|'; }
function other(): void { preg_match_all('/a/', 'aa', $m); $m = ['after']; echo count($m), $m[0], '|'; $m = [[1, 2]]; echo $m[0][1], '|'; }
function branch(bool $c): void { preg_match_all('/a/', 'aa', $m); if ($c) { $m = $m[0]; } echo count($m), '|'; }
function loop(): void { foreach (['a1', 'b22'] as $s) { preg_match_all('/\d/', $s, $m); $m = $m[0]; echo implode('', $m), '|'; } echo count($m), '|'; }
function assigned(): void { $m = []; preg_match_all('/a/', 'aa', $m); $m = $m[0]; echo count($m), "\n"; }
row(); cell(); other(); branch(true); branch(false); loop(); assigned();
"#);
    assert_eq!(out, "2a|b|1after|2|2|1|1|22|2|2\n");
}

/// A typed output rebound on one path of a branch reads as `mixed` after the join: the row and
/// the capture, a cell and the capture, three different arms, a rebind in the arm the call
/// guards, a loop body that may not run, a keyed array, and a `continue` before the rebind.
/// With a concrete type on each path, code after the join was lowered for a string on the path
/// that still held the capture, which failed to compile ("count for PHP type Str").
#[test]
fn preg_match_all_output_rebound_in_a_branch_is_mixed_after_the_join() {
    let out = run_clean(r#"<?php
declare(strict_types=1);
function rows(bool $c): string {
    preg_match_all('/a/', 'aa', $m);
    if ($c) { $m = $m[0]; }
    return (is_array($m[0]) ? 'rows' : 'cells') . count($m);
}
function cell(bool $c): string {
    preg_match_all('/(a)(b)?/', 'ab a', $m);
    if ($c) { $m = $m[1][0]; }
    return is_array($m) ? 'arr' . count($m) : $m;
}
function arms(int $k): string {
    preg_match_all('/(a+)(b)?/', 'aab a', $m);
    if ($k === 0) { $m = $m[0]; } elseif ($k === 1) { $m = $m[1][0]; } else { $m = count($m[2]) . '/' . implode(',', $m[1]); }
    return is_array($m) ? implode('+', $m) : $m;
}
function condition(string $s): string {
    if (preg_match_all('/(a+)/', $s, $m)) { $m = $m[1]; } else { $m = []; }
    return implode(',', $m);
}
function looped(bool $c): string {
    preg_match_all('/a/', 'aa', $m);
    while ($c) { $m = count($m[0]); break; }
    return (string) (is_int($m) ? $m : count($m));
}
function keyed(bool $c): string {
    preg_match_all('/a/', 'aa', $m);
    if ($c) { $m = ['k' => 'v']; }
    $out = '';
    foreach ($m as $k => $v) { $out .= $k . (is_array($v) ? count($v) : $v); }
    return $out;
}
function skipped(array $subjects): string {
    $out = '';
    foreach ($subjects as $s) {
        if (!preg_match_all('/\d/', $s, $m)) { continue; }
        $m = $m[0];
        $out .= implode('', array_unique($m)) . ';';
    }
    return $out;
}
echo rows(true), ' ', rows(false), '|', cell(true), ' ', cell(false), '|';
echo arms(0), ' ', arms(1), ' ', arms(2), '|', condition('aa a'), ' ', condition('x'), '|';
echo looped(true), ' ', looped(false), '|', keyed(true), ' ', keyed(false), '|', skipped(['a1', 'x', 'b221']), "\n";
"#);
    assert_eq!(out, "cells2 rows1|a arr3|aab+a aa 2/aa,a|aa,a |2 1|kv 02|1;21;\n");
}

/// The capture a skipped rebind leaves behind is refused by a `string` parameter with PHP's
/// `TypeError`, for the typed output, the flag form and `preg_match()`. The array pointer was
/// passed as the string, so the callee measured the array header.
#[test]
fn regex_output_left_by_an_untaken_branch_is_refused_by_a_string_parameter() {
    let out = run_clean(r#"<?php
declare(strict_types=1);
function need_str(string $s): int { return strlen($s); }
function joined(bool $c, string $s): int {
    preg_match_all('/(a+)/', 'aba', $m);
    if ($c) { $m = $s; }
    return need_str($m);
}
function cell(bool $c): int {
    preg_match_all('/(a+)/', 'aaba', $m);
    if ($c) { $m = $m[1][0]; }
    return need_str($m);
}
function flags(bool $c, mixed $v): int {
    preg_match_all('/(a+)/', 'aba', $m, PREG_PATTERN_ORDER);
    if ($c) { $m = $v; }
    return need_str($m);
}
function first(bool $c, mixed $v): int {
    preg_match('/(a+)/', 'aba', $m);
    while ($c) { $m = $v; break; }
    return need_str($m);
}
function report(callable $run): void {
    try { echo $run(), ' '; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
}
report(fn() => joined(true, 'xyz')); report(fn() => joined(false, 'xyz'));
report(fn() => cell(true)); report(fn() => cell(false));
report(fn() => flags(true, 'q')); report(fn() => flags(false, 'q'));
report(fn() => first(true, 'loop')); report(fn() => first(false, 'loop'));
"#);
    assert_eq!(out, "3 need_str(): Argument #1 ($s) must be of type string, array given, called in F on line 7\n2 need_str(): Argument #1 ($s) must be of type string, array given, called in F on line 12\n1 need_str(): Argument #1 ($s) must be of type string, array given, called in F on line 17\n4 need_str(): Argument #1 ($s) must be of type string, array given, called in F on line 22\n");
}

/// The capture a skipped rebind leaves behind is refused at every scalar boundary after the
/// join, not only by a `string` parameter: a declared `string`, `bool`, `int` and `float`
/// return, a scalar union parameter, and a return after a short-circuit rebind. The code after
/// the branch used to be copied into the path that skips the store, where the capture array
/// was cast to the declared type ("Array" with a warning, or its truthiness) and was passed to
/// the union parameter as a boxed cell. `strlen()` and `strtoupper()` over the same local
/// aborted the compiler ("cannot lower checked operand type Array(Array(Str))"), so those two
/// functions are compiled with both paths and run on the rebound one.
#[test]
fn regex_output_left_by_an_untaken_branch_is_refused_at_scalar_boundaries() {
    let out = run_clean(r#"<?php
declare(strict_types=1);
function want(int|string $v): string { return gettype($v); }
function slen(bool $c): int { preg_match_all('/(a+)/', 'aba', $m); if ($c) { $m = 'xy'; } return strlen($m); }
function upper(bool $c): string { preg_match_all('/(a+)/', 'aba', $m); if ($c) { $m = 'xy'; } return strtoupper($m); }
function ret_string(bool $c): string { preg_match_all('/(a+)/', 'aba', $m); if ($c) { $m = 'x'; } return $m; }
function ret_bool(bool $c): bool { preg_match_all('/(a+)/', 'aba', $m); if ($c) { $m = true; } return $m; }
function ret_int(bool $c): int { preg_match_all('/(a+)/', 'aba', $m); if ($c) { $m = 5; } return $m; }
function ret_float(bool $c): float { preg_match_all('/(a+)/', 'aba', $m); if ($c) { $m = 1.5; } return $m; }
function union_param(bool $c): string { preg_match_all('/(a+)/', 'aba', $m); if ($c) { $m = 'x'; } return want($m); }
function short_circuit(bool $c): string { preg_match_all('/(a+)/', 'aba', $m); $c && ($m = 'xy'); return $m; }
function refused(callable $run): void {
    try { $run(); echo "no error\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
}
echo slen(true), upper(true), ret_string(true), ret_bool(true) ? 't' : 'f', ret_int(true), ret_float(true), union_param(true), short_circuit(true), "\n";
refused(fn() => ret_string(false));
refused(fn() => ret_bool(false));
refused(fn() => ret_int(false));
refused(fn() => ret_float(false));
refused(fn() => union_param(false));
refused(fn() => short_circuit(false));
"#);
    assert_eq!(out, "2XYxt51.5stringxy\nret_string(): Return value must be of type string, array returned\nret_bool(): Return value must be of type bool, array returned\nret_int(): Return value must be of type int, array returned\nret_float(): Return value must be of type float, array returned\nwant(): Argument #1 ($v) must be of type string|int, array given, called in F on line 10\nshort_circuit(): Return value must be of type string, array returned\n");
}

/// A rebind inside an expression makes a typed output `mixed`, because the expression may not
/// run: a `while`, `for` and `do`/`while` condition, an `if` condition, a ternary arm and a
/// `??` default. The loop conditions used to count as a store of the capture's own statement
/// list, so the path with no iteration read the boxed capture cells as integers. A `for`
/// update, a `switch` case and a `try` body are covered next to them, and a statement that
/// follows the call directly still keeps an array type (`sort()`, `array_unique()`). The three
/// loop functions read `$m[0]` themselves: passing `$m` to a `mixed` parameter boxes the array
/// and reads it dynamically, which hid the misread.
#[test]
fn preg_match_all_output_rebound_inside_an_expression_is_mixed() {
    let out = run_clean(r#"<?php
function shape(mixed $m): string {
    if (!is_array($m)) { return 's' . $m; }
    return is_int($m[0]) ? 'i' . $m[0] : (is_array($m[0]) ? 'a' . count($m[0]) : 's' . $m[0]);
}
function while_condition(int $n): string {
    preg_match_all('/(a+)/', 'aba', $m);
    $i = 0;
    while ($i < $n && ($m = [7])) { $i++; }
    return is_int($m[0]) ? 'i' . $m[0] : (is_array($m[0]) ? 'a' . count($m[0]) : 'o');
}
function for_condition(int $n): string {
    preg_match_all('/(a+)/', 'aba', $m);
    for ($i = 0; $i < $n && ($m = [7]); $i++) {}
    return is_int($m[0]) ? 'i' . $m[0] : (is_array($m[0]) ? 'a' . count($m[0]) : 'o');
}
function do_while_condition(int $n): string {
    preg_match_all('/(a+)/', 'aba', $m);
    $i = 0;
    do { $i++; } while ($i < $n && ($m = [7]));
    return is_int($m[0]) ? 'i' . $m[0] : (is_array($m[0]) ? 'a' . count($m[0]) : 'o');
}
function for_update(int $n): string {
    preg_match_all('/(a+)/', 'aba', $m);
    for ($i = 0; $i < $n; $i++, $m = [7]) {}
    return shape($m);
}
function if_condition(bool $c): string {
    preg_match_all('/(a+)/', 'aba', $m);
    if ($c && ($m = [7])) { return 't' . shape($m); }
    return 'f' . shape($m);
}
function ternary_arm(bool $c): string {
    preg_match_all('/(a+)/', 'aba', $m);
    $r = $c ? ($m = [7]) : [0];
    return shape($m) . count($r);
}
function coalesce_default(?int $x): string {
    preg_match_all('/(a+)/', 'aba', $m);
    $r = $x ?? ($m = [7]);
    return shape($m);
}
function switch_case(int $k): string {
    preg_match_all('/(a+)/', 'aba', $m);
    switch ($k) { case 1: $m = [7]; break; case 2: $m = 'x'; break; }
    return shape($m);
}
function try_body(bool $c): string {
    preg_match_all('/(a+)/', 'aba', $m);
    try { if ($c) { throw new Exception('x'); } $m = [7]; } catch (Exception $e) { }
    return shape($m);
}
function sorted_row(string $s): array {
    if (!preg_match_all('/\d/', $s, $m)) { return []; }
    $m = $m[0];
    sort($m);
    return array_unique($m);
}
echo while_condition(0), while_condition(1), '|', for_condition(0), for_condition(1), '|';
echo do_while_condition(1), do_while_condition(2), '|', for_update(0), for_update(1), '|';
echo if_condition(true), if_condition(false), '|', ternary_arm(true), ternary_arm(false), '|';
echo coalesce_default(null), coalesce_default(1), '|', switch_case(0), switch_case(1), switch_case(2), '|';
echo try_body(true), try_body(false), '|', implode(',', sorted_row('b3a1a3')), "\n";
"#);
    assert_eq!(out, "a2i7|a2i7|a2i7|a2i7|ti7fa2|i71a21|i7a2|a2i7sx|a2i7|1,3\n");
}
