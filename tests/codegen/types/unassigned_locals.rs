//! Purpose:
//! Regression tests for locals read on a path that never assigned them.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - PHP reads such a local as `null`; `isset()`, `??`, null tests and boxing must all see it,
//!   whatever storage the assigned value would use.
//! - A genuine `""`, `[]`, `0.0` or `false` must stay set. `str_repeat("x", 0)` matters because
//!   its empty string is a null pointer at run time.
//! - A by-reference callee writes through the local's slot, so the slot must keep the type the
//!   parameter was checked against.
//! - Heap-debug runs cover the owners the null-aware reads add.

use super::*;

/// Values of every storage class, with the `gettype()` name each one reports once assigned.
const VALUES: [(&str, &str); 12] = [
    ("s($a)", "string"),
    ("''", "string"),
    ("str_repeat('x', 0)", "string"),
    ("substr('abc', 1, 0)", "string"),
    ("[$a]", "array"),
    ("[]", "array"),
    ("['k' => $a]", "array"),
    ("0.0", "double"),
    ("false", "boolean"),
    ("0", "integer"),
    ("new O", "object"),
    ("fn() => 1", "object"),
];

/// Builds one program holding `form` once per value, called with 0 (skipped) and 1 (assigned).
///
/// `VALUE` in `form` is replaced by the assigned expression. Returns the source and its output.
fn program(form: &str) -> (String, String) {
    let mut source = String::from(
        "<?php function s(int $a): string { return 's' . $a; } class O { public int $p = 1; }\n",
    );
    let mut expected = String::new();
    for (index, (value, ty)) in VALUES.iter().enumerate() {
        let body = form.replace("VALUE", value);
        source.push_str(&format!(
            "function t{index}(int $a): string {{ {body} \
             return (isset($t) ? 'set' : 'unset') . '/' . gettype($t ?? null) \
             . '/' . (($t ?? null) === null ? 'null' : 'value'); }}\n\
             echo t{index}(0), ' ', t{index}(1), PHP_EOL;\n",
        ));
        expected.push_str(&format!("unset/NULL/null set/{ty}/value\n"));
    }
    (source, expected)
}

/// A plain `if` that did not run leaves its local null for every storage class.
#[test]
fn test_unassigned_local_after_if_reads_null() {
    let (source, expected) = program("if ($a > 0) { $t = VALUE; }");
    assert_eq!(compile_and_run(&source), expected);
}

/// A skipped `&&` operand leaves the local it assigns null, on the false path of the condition.
#[test]
fn test_unassigned_local_after_skipped_and_operand_reads_null() {
    let (source, expected) = program("if ($a > 0 && (($t = VALUE) || true) && $a > 1) { return 'no'; }");
    assert_eq!(compile_and_run(&source), expected);
}

/// A loop that never iterates and a `switch` no label matches leave their locals null.
#[test]
fn test_unassigned_local_after_loop_and_switch_reads_null() {
    for form in [
        "for ($i = 0; $i < $a; $i++) { $t = VALUE; }",
        "switch ($a) { case 1: $t = VALUE; break; case 2: $t = VALUE; }",
    ] {
        let (source, expected) = program(form);
        assert_eq!(compile_and_run(&source), expected, "form: {form}");
    }
}

/// A handler sees a local null when the throw came before the assignment.
#[test]
fn test_unassigned_local_after_caught_throw_reads_null() {
    let (source, expected) = program(
        "try { if ($a < 1) { throw new Exception('e'); } $t = VALUE; } catch (Exception $e) { }",
    );
    assert_eq!(compile_and_run(&source), expected);
}

/// `unset()` followed by a conditional assignment restores the unassigned state.
#[test]
fn test_unassigned_local_after_unset_and_conditional_assignment_reads_null() {
    let (source, expected) = program("$t = VALUE; unset($t); if ($a > 0) { $t = VALUE; }");
    assert_eq!(compile_and_run(&source), expected);
}

/// The short-circuit programs that a published operand binding makes compile print PHP's answer.
#[test]
fn test_unassigned_operand_binding_forms_match_php() {
    let out = compile_and_run(
        r#"<?php
function s(int $a): string { return "s" . $a; }
function statement(int $a): string { $a > 0 && $t = s($a); return isset($t) ? $t : 'unset'; }
function fallback(int $a): string { $a > 0 && $t = s($a); return $t ?? 'dflt'; }
function guard(int $a): string { if ($a > 0 && $t = s($a)) { return $t; } return isset($t) ? 'set' : 'unset'; }
function listed(int $a): string { if ($a > 0 && $t = [$a]) { return 'y'; } return isset($t) ? 'set' . count($t) : 'unset'; }
function negated(int $a): string { if (!($a > 0 && $t = s($a))) { return isset($t) ? 'set' : 'unset'; } return $t; }
function either(int $a): string { if ($a > 0 || $t = s($a)) { return isset($t) ? $t : 'unset'; } return 'no'; }
function nested(int $a, int $b): string { if (($a > 0 && $t = s($a)) || $b > 0) { return gettype($t ?? null); } return 'n'; }
function rebound(int $a): string {
    if ($a > 0 && ($t = s($a)) && $a > 1) { $t = strlen($t); return gettype($t); }
    return gettype($t ?? null);
}
function looped(int $a): string {
    for ($i = 0; $i < 3; $i++) { if ($i >= $a && $t = s($i)) { } $r[] = isset($t) ? $t : '-'; }
    return implode(',', $r);
}
echo statement(0), statement(1), "|", fallback(0), fallback(1), "|", guard(0), guard(1), "|";
echo listed(0), listed(1), "|", negated(0), negated(1), "|", either(0), either(1), "|";
echo nested(0, 0), nested(0, 1), nested(1, 0), "|", rebound(0), rebound(1), rebound(2), "|";
echo looped(0), " ", looped(1), " ", looped(5);
"#,
    );
    assert_eq!(
        out,
        "unsets1|dflts1|unsets1|unsety|unsets1|s0unset|nNULLstring|NULLstringinteger|\
         s0,s1,s2 -,s1,s2 -,-,-",
    );
}

/// Captures, generators and top-level code read an unassigned local as null too.
#[test]
fn test_unassigned_local_in_captures_generators_and_main() {
    let out = compile_and_run(
        r#"<?php
function byRef(int $a): string {
    if ($a > 0) { $t = str_repeat("x", 0); }
    $f = function () use (&$t) { return isset($t) ? "set" : "unset"; };
    return $f();
}
function byValue(int $a): string {
    if ($a > 0) { $t = "v"; }
    $f = function () use ($t) { return isset($t) ? "set" . $t : "unset"; };
    return $f();
}
function gen(int $a) { if ($a > 0) { $t = "g"; } yield isset($t) ? $t : "none"; }
echo byRef(0), byRef(1), "|", byValue(1), "|";
foreach (gen(0) as $v) { echo $v; }
foreach (gen(1) as $v) { echo $v; }
if ($argc > 5) { $top = "x"; }
echo "|", isset($top) ? "set" : "unset", gettype($top ?? null);
if ($argc > 0) { $top = ""; }
echo "|", isset($top) ? "set" : "unset", gettype($top);
"#,
    );
    assert_eq!(out, "unsetset|setv|noneg|unsetNULL|setstring");
}

/// Null-aware reads must not disturb containers created by a first write inside a loop.
#[test]
fn test_loop_created_containers_read_after_the_loop() {
    let out = compile_and_run(
        r#"<?php
for ($i = 0; $i < 3; $i++) { $line = "l" . $i; $list[] = $line; $map["k" . $i] = $i; }
echo $line, count($list), implode(",", $list), json_encode($map), "|";
function built(int $n): string {
    for ($i = 0; $i < $n; $i++) { $list[] = $i; $map["k" . $i] = [$i]; }
    return isset($list, $map) ? json_encode([$list, $map]) : "none";
}
function edited(int $n): int {
    if ($n > 1) { $a = [1, 2]; }
    if ($n > 1) { $a[] = 5; $a[0]++; [$x, $y] = $a; return $x + $y + count($a); }
    return 0;
}
echo built(2), built(0), "|", edited(2), edited(1);
"#,
    );
    assert_eq!(
        out,
        r#"l23l0,l1,l2{"k0":0,"k1":1,"k2":2}|[[0,1],{"k0":[0],"k1":[1]}]none|70"#
    );
}

/// Reading a conditionally assigned local neither leaks nor over-releases its value.
#[test]
fn test_unassigned_local_storage_is_heap_balanced() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class O { public array $x = []; }
function text(int $a): string { if ($a > 0) { $t = "s" . $a; $t .= "!"; } return $t ?? "none"; }
function items(int $a): int { for ($i = 0; $i < $a; $i++) { $t = [$i, "v" . $i]; $t[] = $a; } return isset($t) ? count($t) : -1; }
function object(int $a): int { if ($a > 1) { $o = new O; $o->x[] = "p" . $a; } return isset($o) ? count($o->x) : -1; }
function caught(int $a): string {
    try { if ($a > 1) { throw new Exception("e" . $a); } $t = "t" . $a; } catch (Exception $e) { }
    return isset($t) ? $t : $e->getMessage();
}
for ($i = 0; $i < 4; $i++) { echo text($i), items($i), object($i), caught($i), ","; }
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "none-1-1t0,s1!3-1t1,s2!31e2,s3!31e3,");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Null-aware reads release what they box, for every consumer, including a top-level local whose
/// slot `unset()` widens and whose later read must see `null` again.
#[test]
fn test_unassigned_local_reads_release_their_boxes() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function b(int $a): string { return str_repeat("AB", 16 + $a); }
function each(int $a): string {
    for ($i = 0; $i < $a; $i++) { $t = b($a); }
    if ($a > 0) { print $t; echo $t[2], strlen($t), ord($t[3]), $t . "x", $t === null ? "n" : "v"; return $t[1]; }
    return isset($t) ? "set" : "unset";
}
echo each(0), "|", each(1), "|";
for ($i = 0; $i < $argc; $i++) { $t = b($i); }
echo $t[1], strlen($t), isset($t[500]) ? "yes" : "no", "|";
print $t;
unset($t, $i);
if ($argc > 5) { $t = "again"; }
echo "|", isset($t) ? "set" : "unset", gettype($t ?? null);
unset($t);
"#,
    );
    let (long, short) = ("AB".repeat(17), "AB".repeat(16));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        format!("unset|{long}A3466{long}xvB|B32no|{short}|unsetNULL"),
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Consumers that rely on the checked type keep it: a closure body, `yield from`, `::class` and
/// an alias of a local bound by a condition operand.
#[test]
fn test_unassigned_local_keeps_checked_type_for_typed_consumers() {
    let out = compile_and_run(
        r#"<?php
class O { }
function add(string &$s): void { $s .= "!"; }
function captured(int $a): string {
    for ($i = 0; $i < $a; $i++) { $t = "c" . $i; }
    if ($a > 0) { $f = function () use ($t) { return $t . strlen($t); }; return $f() . $t; }
    return "none";
}
function delegated(int $a): string {
    for ($i = 0; $i < $a; $i++) { $t = [$i, 7]; }
    $o = "";
    if ($a > 0) { foreach ((function () use ($t) { yield from $t; })() as $v) { $o .= $v; } }
    return $o;
}
function named(int $a): string {
    for ($i = 0; $i < $a; $i++) { $t = new O; }
    return $a > 0 ? $t::class : "none";
}
function aliased(int $a): int {
    if ($a > 0 && ($t = $a & 7)) { $x = &$t; $x++; return $t; }
    return -1;
}
foreach ([0, 2] as $a) { echo captured($a), "|", delegated($a), "|", named($a), "|", aliased($a), ","; }
"#,
    );
    assert_eq!(out, "none||none|-1,c12c1|17|O|3,");
}

/// An inferred return or property type keeps the `null` of a skipped operand instead of
/// converting it to the assigned type (a null array or object crashed the caller).
#[test]
fn test_skipped_operand_binding_escapes_as_null() {
    let mut source = String::from(
        "<?php function s(int $a): string { return 's' . $a; } class O { public int $p = 1; }\n\
         class P { public $q; }\n",
    );
    let mut expected = String::new();
    for (index, (value, ty)) in [
        ("s($a)", "string"), ("[$a]", "array"), ("$a * 2", "integer"),
        ("$a * 1.5", "double"), ("new O", "object"), ("$a > 0", "boolean"),
    ].iter().enumerate() {
        source.push_str(&format!(
            "function r{index}(int $a) {{ if ($a > 0 && ($t = {value})) {{ }} return @$t; }}\n\
             function p{index}(int $a) {{ $a > 0 && $t = {value}; $p = new P; $p->q = @$t; return $p; }}\n\
             echo gettype(r{index}(0)), gettype(r{index}(1)), gettype(p{index}(0)->q), gettype(p{index}(1)->q), '|';\n",
        ));
        expected.push_str(&format!("NULL{ty}NULL{ty}|"));
    }
    assert_eq!(compile_and_run(&source), expected);
}

/// By-reference callees write to a conditionally assigned local of every type, which still reads
/// as null on the path that skipped both the assignment and the call.
#[test]
fn test_unassigned_local_passed_by_reference_keeps_callee_writes() {
    let mut source = String::from("<?php class O { public int $p = 1; }\n");
    let mut expected = String::new();
    for (index, (ty, value, write, shown)) in [
        ("string", "'x' . $a", "$v .= '!'", "\"x1!\""),
        ("int", "$a & 7", "$v++", "2"),
        ("float", "$a * 1.5", "$v *= 2", "3"),
        ("bool", "$a > 0", "$v = !$v", "false"),
        ("array", "[$a]", "$v[] = 9", "[1,9]"),
        ("O", "new O", "$v->p = 7", "{\"p\":7}"),
    ].iter().enumerate() {
        source.push_str(&format!(
            "function g{index}({ty} &$v): void {{ {write}; }}\n\
             class C{index} {{ public function __construct({ty} &$v) {{ {write}; }}\n\
               public static function st({ty} &$v): void {{ {write}; }} }}\n\
             class M{index} {{ public function m({ty} &$v): void {{ {write}; }} }}\n",
        ));
        for (form, call) in [
            format!("g{index}($t);"),
            format!("(new M{index})->m($t);"),
            format!("C{index}::st($t);"),
            format!("new C{index}($t);"),
            format!("g{index}(v: $t);"),
            format!("$v = &$t; {write}; unset($v);"),
        ].iter().enumerate() {
            source.push_str(&format!(
                "function f{index}_{form}(int $a): string {{ if ($a > 0) {{ $t = {value}; {call} }} \
                 return isset($t) ? json_encode($t) : 'unset'; }}\n\
                 echo f{index}_{form}(0), ' ', f{index}_{form}(1), PHP_EOL;\n",
            ));
            expected.push_str(&format!("unset {shown}\n"));
        }
    }
    let output = compile_and_run_with_heap_debug(&source);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, expected);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Closures, callables, builtins, `foreach` and copies reach a conditionally assigned local by
/// reference without losing a write.
#[test]
fn test_unassigned_local_reached_by_other_references_keeps_writes() {
    let out = compile_and_run(
        r#"<?php
function add(string &$s): void { $s .= "!"; }
function captured(int $a): string {
    if ($a > 0) { $t = "c"; $f = function () use (&$t): void { $t .= "+"; }; $f(); $f(); }
    return $t ?? "none";
}
function called(int $a): string {
    if ($a > 0) { $t = "d"; $n = "add"; $n($t); $h = add(...); $h($t); }
    return $t ?? "none";
}
function sorted(int $a): string {
    if ($a > 0) { $t = [3, 1, 2]; sort($t); foreach ($t as &$v) { $v *= 2; } unset($v); }
    return isset($t) ? implode(",", $t) : "none";
}
function copied(int $a): string {
    if ($a > 0) { $t = "k"; $u = $t; add($u); $w = $u; add($w); return $t . $w; }
    return isset($t) ? "set" : "none";
}
function element(int $a): string {
    if ($a < 1) { return "none"; }
    if ($a > 0) { $t = "e"; }
    $l = [$t ?? "z"];
    add($l[0]);
    return $l[0];
}
function appended(int $a): string {
    if ($a > 1) { $s = "a"; }
    $s = ($s ?? "") . "b"; $s .= "c"; add($s);
    return $s;
}
foreach ([0, 1, 2] as $a) {
    echo captured($a), "|", called($a), "|", sorted($a), "|", copied($a), "|";
    echo element($a), "|", appended($a), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "none|none|none|none|none|bc!\n\
         c++|d!!|2,4,6|kk!!|e!|bc!\n\
         c++|d!!|2,4,6|kk!!|e!|abc!\n",
    );
}

/// A scalar assigned in a loop stays unboxed when nothing after the loop can observe `null`.
#[test]
fn test_loop_scalar_without_null_test_keeps_scalar_storage() {
    let output = compile_and_run_with_heap_debug(
        "<?php function last(int $n): int { for ($i = 0; $i < $n; $i++) { $x = $i & 7; } return $x + 1; } \
         echo last($argc + 99), isset($argc) ? 'set' : 'unset';",
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "4set");
    // The one block belongs to the entry point; a boxed `$x` would add one per iteration.
    assert!(output.stderr.contains("HEAP DEBUG: allocs=1 "), "{}", output.stderr);
}

/// A guarded read stored in an array literal agrees with the storage predicted for the literal,
/// for every element type and in keyed, nested, spread and returned literals.
#[test]
fn test_unassigned_local_in_array_literals() {
    let out = compile_and_run(
        r#"<?php
class Q { public int $n = 4; }
function keyed(int $a): array { if ($a > 0) { $t = [1]; } return ['k' => $t]; }
function text(int $a): array { if ($a > 0) { $t = "x"; } return ['k' => $t, 'j' => [$t, 's']]; }
function number(int $a): array { if ($a > 0) { $t = 5; } return [1, $t, ...[$t]]; }
function real(int $a): array { if ($a > 0) { $t = 1.5; } return ['a' => ['b' => $t]]; }
function flag(int $a): array { if ($a > 0) { $t = true; } $r = [3 => $t, 'k' => $t]; return $r; }
function object(int $a): array { if ($a > 0) { $t = new Q; } return ['k' => $t, 'l' => [$t]]; }
function closure(int $a): int { if ($a > 0) { $t = fn(int $x) => $x + 1; } $r = ['k' => $t]; return $a > 0 ? $r['k'](1) : count($r); }
function access(int $a): array { if ($a > 0) { $t = [7, 8]; } return ['k' => $t[1] ?? null]; }
foreach ([1, 0] as $a) {
    foreach ([keyed($a), text($a), number($a), real($a), flag($a), object($a), closure($a), access($a)] as $r) { echo json_encode($r); }
    echo "\n";
}
"#,
    );
    assert_eq!(
        out,
        "{\"k\":[1]}{\"k\":\"x\",\"j\":[\"x\",\"s\"]}[1,5,5]{\"a\":{\"b\":1.5}}{\"3\":true,\"k\":true}{\"k\":{\"n\":4},\"l\":[{\"n\":4}]}2{\"k\":8}\n\
         {\"k\":null}{\"k\":null,\"j\":[null,\"s\"]}[1,null,null]{\"a\":{\"b\":null}}{\"3\":null,\"k\":null}{\"k\":null,\"l\":[null]}1{\"k\":null}\n",
    );
}

/// Consumers whose result or storage was typed from the assigned value alone still compile and
/// still see that value: container builtins, untyped property slots, and `empty()` on a boxed
/// closure.
#[test]
fn test_unassigned_local_in_consumers_typed_from_the_assigned_value() {
    let out = compile_and_run(
        r#"<?php
class Slots { public $v; public static $s; }
function filled(int $a): string { for ($i = 0; $i < $a; $i++) { $t = 5; } return json_encode(array_fill(0, 2, $t)); }
function mapped(int $a): string { if ($a > 0) { $t = fn(int $q) => $q + 3; } return $a > 0 ? json_encode(array_map($t, [1, 2])) : 'none'; }
function stored(int $a): string { for ($i = 0; $i < $a; $i++) { $t = [1, 2]; } $p = new Slots; $p->v = $t; Slots::$s = $t; return json_encode([$p->v, Slots::$s]); }
function closure(int $a): string { if ($a > 0) { $t = fn(int $q) => $q; } return is_null($t) . '/' . (empty($t) ? 'empty' : 'full'); }
echo filled($argc), mapped($argc), stored($argc), closure($argc), "\n";
echo closure($argc - 1), mapped($argc - 1);
"#,
    );
    assert_eq!(out, "[5,5][4,5][[1,2],[1,2]]/full\n1/emptynone");
}

/// A skipped `int`, `float` or `bool` local reads as falsy after earlier calls used the stack,
/// not as what they left in its slot. The surrounding calls matter: they leave those words.
#[test]
fn test_unassigned_scalar_slot_is_cleared() {
    let out = compile_and_run(
        r#"<?php
class A { public int $n = 1; }
function out(mixed $v): void { echo is_object($v) ? get_class($v) : json_encode($v), ","; }
function show($v): void { echo is_object($v) ? get_class($v) : json_encode($v), ","; }
function whole(int $a): int { if ($a > 0 && $t = 5) { out(1); } if ($t) { out($t); } return 0; }
function real(int $a): int { if ($a > 0 && $t = 1.5) { out(1); } if ($t) { out($t); } return 0; }
function flag(int $a): int { if ($a > 0 && $t = true) { out(1); } if ($t) { out($t); } return 0; }
for ($i = 1; $i >= 0; $i--) {
    foreach ([1, 2, 3] as $which) {
        try { $r = $which === 1 ? whole($i) : ($which === 2 ? real($i) : flag($i)); if (is_array($r)) { foreach ($r as $k => $q) { out($k); show($q); } } else { show($r); } } catch (Throwable $e) { echo get_class($e); }
        echo "|";
    }
}
"#,
    );
    assert_eq!(out, "1,5,0,|1,1.5,0,|1,true,0,|0,|0,|0,|");
}

/// A callee that stores another type in its untyped parameter accepts a local an `&&` operand
/// bound, for every storage class.
#[test]
fn test_operand_binding_passed_to_a_parameter_that_changes_type() {
    for (value, shown) in [
        ("[1, 2]", "[1,2]"), ("['k' => 1]", "{\"k\":1}"), ("new O", "{\"n\":1}"),
        ("5", "5"), ("1.5", "1.5"), ("true", "true"), ("'xy'", "\"xy\""),
    ] {
        let source = format!(
            "<?php class O {{ public int $n = 1; }}
function un($x) {{ if ($x === 'zz') {{ $x = false; }} return $x; }}
function f(int $a): string {{ if ($a > 0 && $t = {value}) {{ echo 'in '; }} return json_encode(un($t)); }}
echo f($argc), ' ', f($argc - 1);"
        );
        assert_eq!(compile_and_run(&source), format!("in {shown} null"), "{value}");
    }
}

/// `array_values()` of an operand-bound list yields boxed elements, as its checked type says.
#[test]
fn test_operand_bound_list_through_array_values_and_spread() {
    let out = compile_and_run(
        r#"<?php
function out(mixed $v): void { echo json_encode($v), ","; }
function f(int $a) { if ($a > 0 && $t = [1, 2]) { out(1); } if ($a) { out(max(...array_values($t))); out($t); } return 0; }
for ($i = 1; $i >= 0; $i--) { out(f($i)); echo "|"; }
"#,
    );
    assert_eq!(out, "1,2,[1,2],0,|0,|");
}

/// A conditionally assigned closure returned in a list can be called by the caller.
#[test]
fn test_conditional_closure_returned_in_a_list() {
    let out = compile_and_run(
        r#"<?php
function branch(int $a) { if ($a > 0) { $t = fn($q) => $q + 1; } return [$t]; }
function loop(int $a) { for ($i = 0; $i < $a; $i++) { $t = fn($q) => $q + 2; } return [$t]; }
function pick(int $a) { switch ($a) { case 1: $t = fn($q) => $q + 3; } return [$t]; }
foreach ([branch($argc), loop($argc), pick($argc)] as $r) { foreach ($r as $c) { echo $c(1), ","; } }
foreach ([branch($argc - 1), loop($argc - 1), pick($argc - 1)] as $r) { echo json_encode($r[0]); }
"#,
    );
    assert_eq!(out, "2,3,4,nullnullnull");
}

/// Iterating a list that was returned unassigned does not crash when the return type was inferred
/// from the assignment. The storage has no `null`, so only the iteration is checked.
#[test]
fn test_unassigned_list_returned_by_an_undeclared_function_can_be_iterated() {
    let out = compile_and_run(
        r#"<?php
function listed(int $a) { for ($i = 0; $i < $a; $i++) { $t = [1, 2]; } return $t; }
foreach ([1, 0] as $a) {
    $list = listed($a);
    if (is_array($list)) { foreach ($list as $item) { echo $item; } }
    echo "|";
}
"#,
    );
    assert_eq!(out, "12||");
}

/// `empty($b["k"])` on a conditionally assigned `ArrayAccess` object asks `offsetExists()` first,
/// and is true without a call when the object was never assigned.
#[test]
fn test_empty_offset_of_a_conditionally_assigned_array_access_object() {
    let out = compile_and_run(
        r#"<?php
class Box implements ArrayAccess {
    public function offsetExists(mixed $o): bool { echo "E", $o; return $o === "p"; }
    public function offsetGet(mixed $o): mixed { echo "G", $o; return $o === "p" ? 0 : 7; }
    public function offsetSet(mixed $o, mixed $v): void { echo "S"; }
    public function offsetUnset(mixed $o): void { echo "U"; }
}
function branch(int $a): void { if ($a > 0) { $b = new Box; } echo empty($b["q"]) ? "empty" : "set", " ", empty($b["p"]) ? "empty" : "set", "\n"; }
function guarded(int $a): void { try { if ($a < 1) { throw new Exception; } $b = new Box; } catch (Exception $e) { } echo empty($b["q"]) ? "empty" : "set", "\n"; }
branch($argc); branch($argc - 1); guarded($argc); guarded($argc - 1);
"#,
    );
    assert_eq!(out, "Eqempty EpGpempty\nempty empty\nEqempty\nempty\n");
}

/// A local that a skipped operand would have bound is checked against a `string` parameter when
/// the call runs: the assigned text passes, and `null` is the `TypeError` PHP throws.
#[test]
fn test_operand_binding_passed_to_a_string_parameter_is_checked_at_run_time() {
    let mut source = String::from(
        "<?php function text(int $a): ?string { return $a ? 'a' : null; } function need(string $s): string { return $s; }\n",
    );
    for (index, body) in [
        "if ($a || $t = text($a)) { return need($t); } return 'x';",
        "if ($a && $t = text($a)) { echo 'y'; } return need($t);",
        "if ($a && $t = text($a)) { $t = text(0); return need($t); } return 'x';",
        "while ($a && $t = text($a)) { $a--; } return need($t);",
    ].iter().enumerate() {
        source.push_str(&format!(
            "function f{index}(int $a): string {{ {body} }}\n\
             foreach ([$argc, $argc - 1] as $a) {{ try {{ echo f{index}($a); }} catch (TypeError $e) {{ echo 'TypeError'; }} echo '|'; }}\n",
        ));
    }
    assert_eq!(compile_and_run(&source), "TypeError|x|ya|TypeError|TypeError|x|a|TypeError|");
}

/// Stores of other types after an operand bound the local follow PHP when nothing shares it.
#[test]
fn test_operand_bound_local_takes_later_stores_of_other_types() {
    let out = compile_and_run(
        r#"<?php
function twice(int $a, int $b): int { if ($a && $t = strrev("ab")) { echo $t; } if ($b) { $t = "x"; $t = [1]; return count($t); } return 0; }
function branch(int $a) { if ($a && $t = strrev("ab")) { echo $t; } $t = "x"; if ($a) { $t = [1]; } return $t; }
echo twice($argc, $argc - 1), twice($argc - 1, $argc), json_encode(branch($argc)), json_encode(branch($argc - 1));
"#,
    );
    assert_eq!(out, "ba01ba[1]\"x\"");
}

/// `array_map()` over a literal holding a local that a skipped operand would have bound passes
/// the callback `null`, not the zero of the local's type, for every scalar class.
#[test]
fn test_array_map_over_an_unassigned_operand_binding_sees_null() {
    for (value, shown) in [("true", "true"), ("5", "5"), ("1.5", "1.5"), ("'xy'", "\"xy\"")] {
        let source = format!(
            "<?php function f(int $a): string {{ if ($a > 0 && $t = {value}) {{ }} \
             $r = array_map(fn($q) => $q, [$t]); return json_encode($r[0]) . (is_null($r[0]) ? ' null' : ' set'); }} \
             echo f($argc), '|', f($argc - 1);"
        );
        assert_eq!(compile_and_run(&source), format!("{shown} set|null null"), "{value}");
    }
}

/// A by-reference argument that only a condition operand bound can take a value of another type
/// from every kind of callee, and stays a reference to the same local afterwards.
#[test]
fn test_operand_bound_local_takes_another_type_by_reference() {
    let out = compile_and_run(
        r##"<?php
class Obj { public int $p = 1; }
class Sink {
    public function __construct(mixed &$x) { $x = 'ctor'; }
    public function put(mixed &$x): void { $x = 1.5; }
    public static function fix(mixed &$x): void { $x = [7]; }
}
function set(mixed &$x): void { $x = 5; }
function any(&$x): void { $x = 'any'; }
function tail(int $n, mixed &...$rest): void { foreach ($rest as &$r) { $r = $n; } }
function off(Obj &$x): void { $x = 'off'; }
function text(int $a) { if ($a && $t = strrev('ab')) { set($t); return $t; } return 0; }
function many(int $a) { if ($a && $t = [$a, 2]) { set($t); echo $t, any($t), $t; set(x: $t); return $t; } return 0; }
function method(int $a) { if ($a && $t = strrev('ab')) { $n = 0; (new Sink($n))->put($t); return $t; } return 0; }
function fixed(int $a) { if ($a && $t = $a + 4) { Sink::fix($t); return $t; } return 0; }
function built(int $a) { if ($a && $t = [$a]) { new Sink($t); return $t; } return 0; }
function closed(int $a) { if ($a && $t = $a * 1.5) { $c = function(mixed &$x): void { $x = 'closure'; }; $c($t); return $t; } return 0; }
function called(int $a) { if ($a && $t = strrev('ab')) { $c = set(...); $c($t); return $t; } return 0; }
function spread(int $a) { if ($a && $t = [$a]) { tail(9, $t); return $t; } return 0; }
function object(int $a) { if ($a && $t = new Obj) { off($t); return $t; } return 0; }
function typed(int $a) { if ($a && $t = $a + 4) { settype($t, 'string'); return $t; } return 0; }
function matched(int $a) { if ($a && $t = strrev('ab')) { similar_text('World', 'Word', $t); return (int) $t; } return 0; }
function looped(int $a) { $s = ''; while ($a-- > 0 && $t = strrev('ab')) { set($t); $s .= $t; } return $s; }
function aliased(int $a) { if ($a && $t = strrev('ab')) { set($t); $r = &$t; $r = 'al'; return $t; } return 0; }
foreach (['text', 'many', 'method', 'fixed', 'built', 'closed', 'called', 'spread', 'object', 'typed', 'matched', 'looped', 'aliased'] as $case) {
    echo $case, ' ', match ($case) {
        'text' => json_encode([text(1), text(0)]), 'many' => json_encode([many(1), many(0)]),
        'method' => json_encode([method(1), method(0)]), 'fixed' => json_encode([fixed(1), fixed(0)]),
        'built' => json_encode([built(1), built(0)]), 'closed' => json_encode([closed(1), closed(0)]),
        'called' => json_encode([called(1), called(0)]), 'spread' => json_encode([spread(1), spread(0)]),
        'object' => json_encode([object(1), object(0)]), 'typed' => json_encode([typed(1), typed(0)]),
        'matched' => json_encode([matched(1), matched(0)]), 'looped' => json_encode([looped(3), looped(0)]),
        'aliased' => json_encode([aliased(1), aliased(0)]),
    }, "\n";
}
"##,
    );
    assert_eq!(
        out,
        r##"text [5,0]
many 5any[5,0]
method [1.5,0]
fixed [[7],0]
built ["ctor",0]
closed ["closure",0]
called [5,0]
spread [9,0]
object ["off",0]
typed ["5",0]
matched [88,0]
looped ["555",""]
aliased ["al",0]
"##
    );
}

/// A resource is never empty, open or closed, also when a skipped branch makes its local boxed.
#[test]
fn test_conditionally_assigned_resource_is_not_empty() {
    let out = compile_and_run(
        r##"<?php
function context(int $a): string { if ($a > 0) { $h = stream_context_create(); } return empty($h) ? 'empty' : 'full'; }
function open(int $a): string { if ($a > 0) { $h = fopen('php://memory', 'r'); } return empty($h) ? 'empty' : 'full'; }
function closed(int $a): string { if ($a > 0) { $h = fopen('php://memory', 'r'); fclose($h); } return empty($h) ? 'empty' : 'full'; }
function boxed(mixed $h): string { return (empty($h) ? 'empty' : 'full') . ($h ? ' true' : ' false'); }
$h = fopen('php://memory', 'r');
$list = [$h, 0];
echo context(1), ' ', context(0), ' ', open(1), ' ', open(0), ' ', closed(1), ' ', closed(0), "\n";
echo boxed($h), ' ', empty($list[0]) ? 'empty' : 'full', "\n";
fclose($h);
echo boxed($h), ' ', empty($list[0]) ? 'empty' : 'full', ' ', boxed(null), ' ', boxed(0), "\n";
"##,
    );
    assert_eq!(out, r##"full empty full empty full empty
full true full
full true full empty false empty false
"##);
}

/// Verifies a raw pointer local that some path skips is not boxed: its zeroed slot is falsy there,
/// and on the other path it stays the address a typed pointer parameter reads through.
#[test]
fn test_skipped_pointer_assignment_stays_a_raw_address() {
    let out = compile_and_run(
        r#"<?php
packed class Cell { public int $v; }
function value(ptr<Cell> $cell): int { return $cell->v; }
function pick(int $n, ptr<Cell> $source): string {
    if ($n > 1) { $cell = $source; }
    return $cell ? "v" . value($cell) : "none";
}
$cells = buffer_new<Cell>(1);
$cells[0]->v = 5;
$first = $cells[0];
echo pick($argc, $first), " ", pick($argc + 1, $first);
"#,
    );
    assert_eq!(out, "none v5");
}
