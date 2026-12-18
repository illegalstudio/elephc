//! Purpose:
//! Checks `??` and silent subscript chains over `ArrayAccess` receivers.
//!
//! Called from:
//! - The Core class codegen integration tests.
//!
//! Key details:
//! - A silent dimension read asks `offsetExists` first and calls `offsetGet` only when it
//!   answers true, as PHP's `BP_VAR_IS` fetch does.
//! - The receiver and the offset are evaluated once, in source order.

use crate::support::*;

/// A missing WeakMap key answers the `??` default instead of throwing from `offsetGet`.
#[test]
fn test_core_weak_map_coalesce_missing_key() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class CoalesceWeakHolder {
    private WeakMap $map;
    public function __construct() { $this->map = new WeakMap(); }
    public function read(object $key): string { return $this->map[$key] ?? 'held-missing'; }
}
$map = new \WeakMap();
$key = new stdClass();
$v = $map[$key] ?? 'missing';
echo $v, "\n";
var_dump(isset($map[$key]));
$map[$key] = 'stored';
echo $map[$key] ?? 'missing', "\n";
$holder = new CoalesceWeakHolder();
echo $holder->read($key), "\n";
unset($map, $key, $holder);
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "missing\nbool(false)\nstored\nheld-missing\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A user `ArrayAccess` sees `offsetExists` before `offsetGet` on `??` and on the inner
/// subscript of an `isset()`, `empty()` or `??` chain; receiver and offset run once.
#[test]
fn test_core_array_access_coalesce_checks_offset_exists_first() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class CoalesceProbe implements ArrayAccess {
    private array $data = ['a' => ['b' => 7], 'n' => null];
    public function offsetExists(mixed $o): bool { echo "exists($o) "; return array_key_exists($o, $this->data); }
    public function offsetGet(mixed $o): mixed { echo "get($o) "; return $this->data[$o]; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
function makeProbe(): CoalesceProbe { echo "make "; return new CoalesceProbe(); }
function probeKey(): string { echo "key "; return 'a'; }
$p = new CoalesceProbe();
echo $p['x'] ?? 'def', "\n";
var_dump($p['n'] ?? 'null-default');
echo json_encode(makeProbe()[probeKey()] ?? 'd'), "\n";
echo $p['a']['b'] ?? 'x', "\n";
echo $p['q']['b'] ?? 'x', "\n";
var_dump(isset($p['q']['b']));
var_dump(empty($p['q']['b']));
unset($p);
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "exists(x) def\nexists(n) get(n) string(12) \"null-default\"\nmake key exists(a) get(a) {\"b\":7}\nexists(a) get(a) 7\nexists(q) x\nexists(q) bool(false)\nexists(q) bool(true)\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
