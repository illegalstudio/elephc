//! Purpose:
//! Regression coverage for initialization facts on switch dispatch edges.
//!
//! Called from:
//! - `tests/codegen/control_flow.rs` through the codegen test harness.
//!
//! Key details:
//! - Later case-label assignments must not appear in earlier case-body scopes.
//! - Runtime parameters preserve source-ordered dynamic dispatch through optimization.

use super::*;

/// A single dispatch edge restores its own initialized locals, not the final label's locals.
#[test]
fn test_switch_initialization_single_dispatch_edge() {
    let out = compile_and_run(
        r#"<?php
function inspect_single(int $n): void {
    switch (true) {
        case $n === 1:
            echo array_key_exists("x", get_defined_vars()) ? "bad|" : "clean|";
            break;
        case ($x = $n + 6) > 0 && $n === 2:
            echo array_key_exists("x", get_defined_vars()) ? "set|" : "bad|";
            break;
        default:
            echo array_key_exists("x", get_defined_vars()) ? "default-set|" : "bad|";
    }
}
inspect_single(1);
inspect_single(2);
inspect_single(3);
"#,
    );
    assert_eq!(out, "clean|set|default-set|");
}

/// Multiple dispatch edges and fallthrough join initialization facts before building a scope.
#[test]
fn test_switch_initialization_joined_dispatch_edges() {
    let out = compile_and_run(
        r#"<?php
function inspect_joined(int $n): void {
    switch ($n) {
        case 1:
        case 2:
            echo array_key_exists("x", get_defined_vars()) ? "bad|" : "clean|";
            break;
        case ($x = 7) - 4:
            echo array_key_exists("x", get_defined_vars()) ? "set|" : "bad|";
            break;
        default:
            echo array_key_exists("x", get_defined_vars()) ? "default-set|" : "bad|";
    }
}
inspect_joined(1);
inspect_joined(2);
inspect_joined(3);
inspect_joined(4);
"#,
    );
    assert_eq!(out, "clean|clean|set|default-set|");
}

/// A temporary `switch` subject is released however its body is left.
#[test]
fn test_switch_releases_a_temporary_subject_on_every_exit() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class K { public string $n = 'k'; }
function word(string $m): string {
    switch (strtolower($m)) { case 'int1': return 'I'; case 'x1': $r = 'X'; break; default: $r = 'D'; }
    return $r;
}
function none(string $m): bool { switch ($m . '!') { case 'a!': return true; } return false; }
function arr(int $n): string { switch (range(1, $n)) { case [1, 2]: return 'two'; case [1]: return 'one'; } return 'other'; }
function obj(?K $k): string { switch ($k ?? new K) { case null: return 'null'; default: return 'obj'; } }
function mix(mixed $v): string { switch (json_decode($v)) { case 5: return 'five'; case 'a': return 'a'; case null: return 'null'; } return 'else'; }
function thrower(string $m): string { switch (trim($m)) { case fail($m): return 'no'; } return 'end'; }
function fail(string $m): string { throw new Exception($m); }
function nested(string $m): string {
    foreach ([1, 2, 3] as $i) {
        switch (strtoupper($m) . $i) { case 'A1': continue 2; case 'A2': break 2; case 'B3': return 'b' . $i; }
    }
    return 'after';
}
for ($i = 0; $i < 3; $i++) {
    echo word('Int' . $argc), word('X' . $argc), word('z'), none('a') ? 1 : 0, none('b') ? 1 : 0, arr(2), arr(1), arr(3), obj(null), obj(new K);
    echo mix('5'), mix('"a"'), mix('nul'), mix('[1]'), nested('a'), nested('b'), nested('c');
    try { echo thrower(' t'); } catch (Exception $e) { echo $e->getMessage(); }
    echo "\n";
}
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"IXD10twooneotherobjobjfiveanullelseafterb3after t
IXD10twooneotherobjobjfiveanullelseafterb3after t
IXD10twooneotherobjobjfiveanullelseafterb3after t
"##
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
