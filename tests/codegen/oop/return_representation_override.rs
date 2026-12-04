//! Purpose:
//! End-to-end codegen tests for overrides whose return type travels in a different shape than
//! the method they replace (`mixed` parent, `int` or `string` child), called through the parent.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the OOP test module.
//!
//! Key details:
//! - A call through the parent type reads the parent's return representation, so the override is
//!   reached through a retired vtable slot whose EIR adapter boxes its result.
//! - Covers foreach over a typed `Iterator` source and direct calls, user `Iterator`s and
//!   `ArrayIterator` subclasses (also as `ArrayObject` iterator classes), and calls from eval().
//! - Expected output is copied from PHP 8.5.

use super::*;

/// Verifies `current(): int`, `current(): string` and `key(): int` overrides keep their values
/// when foreach or a direct call reaches them through the `mixed`-returning parent.
#[test]
fn test_scalar_return_override_through_mixed_parent() {
    let out = compile_and_run(
        r#"<?php
class Walk implements Iterator {
    protected int $i = 0;
    public function current(): mixed { return "w" . $this->i; }
    public function key(): mixed { return "k" . $this->i; }
    public function next(): void { $this->i++; }
    public function valid(): bool { return $this->i < 2; }
    public function rewind(): void { $this->i = 0; }
}
class IntWalk extends Walk {
    public function current(): int { return $this->i * 10; }
    public function key(): int { return $this->i + 100; }
}
class StrWalk extends Walk { public function current(): string { return "s" . $this->i; } }
class LastWalk extends IntWalk { public function current(): int { return 5; } }
function loop(Walk $w) { foreach ($w as $k => $v) { echo $k, "=>", gettype($v), ":", $v, "\n"; } }
function peek(Walk $w) { $w->rewind(); var_dump($w->current(), $w->key()); }
loop(new IntWalk()); loop(new StrWalk()); loop(new LastWalk());
peek(new IntWalk()); peek(new StrWalk()); peek(new LastWalk());
class KeyIt extends ArrayIterator { public function key(): int { return 7; } }
class StrIt extends ArrayIterator { public function current(): string { return "s" . parent::current(); } }
class IntIt extends ArrayIterator { public function current(): int { return parent::current() * 2; } }
function each_it(ArrayIterator $a) { foreach ($a as $k => $v) { echo $k, "=", $v, "\n"; } }
function first(ArrayIterator $a) { var_dump($a->key(), $a->current()); }
each_it(new KeyIt([1, 2])); each_it(new StrIt([1, 2])); each_it(new IntIt([1, 2]));
first(new KeyIt([1])); first(new StrIt([1])); first(new IntIt([3]));
foreach (new ArrayObject([1, 2], 0, StrIt::class) as $k => $v) { echo "ao ", $k, "=", $v, "\n"; }
foreach (new ArrayObject([1, 2], 0, KeyIt::class) as $k => $v) { echo "ao ", $k, "=", $v, "\n"; }
echo eval('each_it(new KeyIt([4])); first(new StrIt([5])); return "eval";'), "\n";
"#,
    );
    assert_eq!(
        out,
        "100=>integer:0\n\
         101=>integer:10\n\
         k0=>string:s0\n\
         k1=>string:s1\n\
         100=>integer:5\n\
         101=>integer:5\n\
         int(0)\n\
         int(100)\n\
         string(2) \"s0\"\n\
         string(2) \"k0\"\n\
         int(5)\n\
         int(100)\n\
         7=1\n\
         7=2\n\
         0=s1\n\
         1=s2\n\
         0=2\n\
         1=4\n\
         int(7)\n\
         int(1)\n\
         int(0)\n\
         string(2) \"s1\"\n\
         int(0)\n\
         int(6)\n\
         ao 0=s1\n\
         ao 1=s2\n\
         ao 7=1\n\
         ao 7=2\n\
         7=4\n\
         int(0)\n\
         string(2) \"s5\"\n\
         eval\n"
    );
}

/// Verifies the boxed return adapter releases every value it boxes.
#[test]
fn test_scalar_return_override_through_mixed_parent_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Cell { public function get(): mixed { return 0; } }
class IntCell extends Cell { public function get(): int { return 3; } }
class StrCell extends Cell { public function get(): string { return str_repeat("x", 3); } }
class StrIt extends ArrayIterator { public function current(): string { return "s" . parent::current(); } }
function take(Cell $c): int { $v = $c->get(); return is_int($v) ? $v : strlen($v); }
function walk(ArrayIterator $it): int { $n = 0; foreach ($it as $v) { $n += strlen($v); } return $n; }
$n = 0;
for ($i = 0; $i < 200; $i++) {
    $n += take(new IntCell()) + take(new StrCell());
    $n += walk(new StrIt([$i, "ab"]));
}
echo $n, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2490\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
