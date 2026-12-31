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

/// The silent read keeps an uninitialized typed property silent, probes receivers typed `mixed`
/// or nullable at run time, and probes the subscript steps of a `?->` chain.
#[test]
fn test_core_array_access_coalesce_guarded_runtime_and_nullsafe_receivers() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ProbeBox implements ArrayAccess {
    public function offsetExists(mixed $o): bool { echo "exists($o) "; return $o === 'a'; }
    public function offsetGet(mixed $o): mixed { echo "get($o) "; return $o === 'a' ? ['b' => 'B'] : throw new Exception($o); }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
class UnsetWeakHolder { public WeakMap $map; }
class BoxHolder { public ProbeBox $box; public function __construct() { $this->box = new ProbeBox(); } }
function readMixed(mixed $o, mixed $k): mixed { return $o[$k] ?? 'default'; }
function holder(): ?BoxHolder { return new BoxHolder(); }
$key = new stdClass();
echo (new UnsetWeakHolder())->map[$key] ?? 'unset', "\n";
$h = new UnsetWeakHolder();
echo $h->map[$key]['x'] ?? 'unset-chain', "\n";
$map = new WeakMap();
$map[$key] = 'w';
echo readMixed(new ProbeBox(), 'x'), "|", json_encode(readMixed(new ProbeBox(), 'a')), "\n";
echo readMixed(['x' => 1], 'x'), readMixed('abc', 1), readMixed(null, 'x'), "\n";
echo readMixed($map, $key), readMixed($map, new stdClass()), "\n";
$b = holder();
echo $b?->box['x'] ?? 'chain-missing', "\n";
echo $b?->box['a']['b'] ?? 'chain-missing', "\n";
echo $b?->box['x']['b'] ?? 'chain-missing', "\n";
unset($key, $map, $h, $b);
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "unset\nunset-chain\nexists(x) default|exists(a) get(a) {\"b\":\"B\"}\n1bdefault\nwdefault\nexists(x) chain-missing\nexists(a) get(a) B\nexists(x) chain-missing\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
