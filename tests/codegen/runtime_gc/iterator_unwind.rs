//! Purpose:
//! Ownership tests for `iterator_to_array()`, `iterator_count()` and `iterator_apply()` walks,
//! including sources and callbacks that throw.
//!
//! Called from:
//! - `cargo test --test codegen_tests_runtime` through Rust's test harness.
//!
//! Key details:
//! - Expected text is PHP 8.3's output for the same program.
//! - Each program repeats its body under the heap checker, so a value left on the walk's
//!   temporary stack by an exception shows up as a leak.

use crate::support::compile_and_run_with_heap_debug;

/// Asserts the program printed `expected` and left a clean heap.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Throwing sources, `getIterator()` and callbacks leave nothing behind, and the values
/// match PHP when nothing throws.
#[test]
fn test_throwing_iterators_release_walk_state() {
    assert_clean(
        r#"<?php
function g() { yield str_repeat('a', 3) => str_repeat('b', 3); yield 2 => [1]; throw new Exception("boom"); }
function ok() { yield 'x' => str_repeat('c', 2); yield 'y' => 2; }
class It implements IteratorAggregate { function getIterator(): Iterator { return g(); } }
class Good implements IteratorAggregate { function getIterator(): Iterator { return ok(); } }
class Bad implements IteratorAggregate { function getIterator(): Iterator { throw new Exception("no iterator"); } }
function run(callable $f) { try { echo json_encode($f()), "\n"; } catch (Exception $e) { echo $e->getMessage(), "\n"; } }
for ($i = 0; $i < 3; $i++) {
  $argc = $i + 1;
  run(fn() => iterator_to_array(g(), true));
  run(fn() => iterator_to_array(g(), false));
  run(fn() => iterator_to_array(new It(), true));
  run(fn() => iterator_to_array(new It(), false));
  run(fn() => iterator_to_array(g(), $argc > 0));
  try { iterator_to_array(g()); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
  try { iterator_to_array(new It(), false); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
  try { iterator_to_array(new Bad()); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
  try { iterator_count(new It()); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
  try { iterator_count(g()); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
  try { iterator_apply(new It(), fn() => true); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
  echo json_encode([iterator_to_array(ok()), iterator_to_array(new Good()), iterator_to_array(new Good(), false), iterator_count(new Good()), iterator_apply(new Good(), fn() => true)]), "\n";
}
"#,
        "\
boom\n\
boom\n\
boom\n\
boom\n\
boom\n\
boom\n\
boom\n\
no iterator\n\
boom\n\
boom\n\
boom\n\
[{\"x\":\"cc\",\"y\":2},{\"x\":\"cc\",\"y\":2},[\"cc\",2],2,2]\n\
boom\n\
boom\n\
boom\n\
boom\n\
boom\n\
boom\n\
boom\n\
no iterator\n\
boom\n\
boom\n\
boom\n\
[{\"x\":\"cc\",\"y\":2},{\"x\":\"cc\",\"y\":2},[\"cc\",2],2,2]\n\
boom\n\
boom\n\
boom\n\
boom\n\
boom\n\
boom\n\
boom\n\
no iterator\n\
boom\n\
boom\n\
boom\n\
[{\"x\":\"cc\",\"y\":2},{\"x\":\"cc\",\"y\":2},[\"cc\",2],2,2]\n\
",
    );
}

/// `current()` runs before `key()` as in PHP, and boxed keys and values are released, also
/// when `key()` throws.
#[test]
fn test_iterator_keys_are_released_after_insertion() {
    assert_clean(
        r#"<?php
class S implements Iterator { private int $i = 0;
  function current(): mixed { echo "c"; return str_repeat('v', 2); }
  function key(): string { echo "k"; return str_repeat('k', $this->i + 1); }
  function next(): void { $this->i++; } function rewind(): void { $this->i = 0; }
  function valid(): bool { return $this->i < 2; } }
class M implements Iterator { private int $i = 0;
  function current(): string { return str_repeat('v', 2); }
  function key(): mixed { if ($this->i == 1) throw new Exception("key"); return str_repeat('k', 3); }
  function next(): void { $this->i++; } function rewind(): void { $this->i = 0; }
  function valid(): bool { return $this->i < 2; } }
for ($r = 0; $r < 3; $r++) { echo json_encode(iterator_to_array(new S())), "\n"; try { iterator_to_array(new M()); } catch (Exception $e) { echo $e->getMessage(), "\n"; } }
"#,
        "\
ckck{\"k\":\"vv\",\"kk\":\"vv\"}\n\
key\n\
ckck{\"k\":\"vv\",\"kk\":\"vv\"}\n\
key\n\
ckck{\"k\":\"vv\",\"kk\":\"vv\"}\n\
key\n\
",
    );
}

/// Boxed callback results and callback descriptors of `iterator_apply()` are released.
#[test]
fn test_iterator_apply_releases_callback_results() {
    assert_clean(
        r#"<?php
function ok() { yield 1; yield 2; }
function m(): mixed { return str_repeat('y', 1); }
class K { public mixed $v = "s"; function get(): mixed { return $this->v; } }
for ($i = 0; $i < 3; $i++) { $k = new K(); echo iterator_apply(ok(), fn() => str_repeat('x', 2)), iterator_apply(ok(), 'm'), iterator_apply(ok(), [$k, 'get']), $k->v; }
"#,
        "\
222s222s222s",
    );
}
