//! Purpose:
//! Regression tests for unpacking a `Traversable` inside an array literal (`[...$generator]`).
//!
//! Called from:
//! - `cargo test --test codegen_tests_data` through Rust's test harness.
//!
//! Key details:
//! - Expected text is PHP 8.3's output for the same program.
//! - The program runs its body three times under the heap checker, including throwing sources,
//!   so the walked source and the collected hash must be released on every path.

use crate::support::*;

/// Generators, `IteratorAggregate`, `iterable` and boxed sources unpack with PHP's key rules,
/// invalid sources raise PHP's error, and nothing leaks.
#[test]
fn test_array_literal_spread_of_traversable_matches_php() {
    let source = r#"<?php
function g() { yield str_repeat('a', 2); yield 2; yield "k" => [3]; yield from [9]; }
function bad() { yield str_repeat('b', 3); throw new Exception("boom"); }
function many() { for ($i = 0; $i < 40; $i++) yield $i; }
class It implements IteratorAggregate { function getIterator(): Iterator { return new ArrayIterator(["x" => 1, 5 => 2]); } }
function m(mixed $v) { try { echo json_encode([0, ...$v]), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
function it(iterable $v) { return [...$v]; }
for ($r = 0; $r < 3; $r++) {
  echo json_encode([...g()]), "\n";
  $gen = g(); echo json_encode([0, ...$gen, 3]), "\n";
  echo json_encode(["z" => 1, ...new It(), ...g()]), "\n";
  m(g()); m([1]); m(new It()); m(5); m(null); m("s"); m(new stdClass());
  echo json_encode([it([4]), it(new It())]), "\n";
  echo count([...many()]), ",", array_sum([...many(), ...many()]), "\n";
  try { $x = [1, ...bad()]; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
  try { $x = [...g(), ...bad()]; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
}
"#;
    let expected = "\
{\"0\":\"aa\",\"1\":2,\"k\":[3],\"2\":9}\n\
{\"0\":0,\"1\":\"aa\",\"2\":2,\"k\":[3],\"3\":9,\"4\":3}\n\
{\"z\":1,\"x\":1,\"0\":2,\"1\":\"aa\",\"2\":2,\"k\":[3],\"3\":9}\n\
{\"0\":0,\"1\":\"aa\",\"2\":2,\"k\":[3],\"3\":9}\n\
[0,1]\n\
{\"0\":0,\"x\":1,\"1\":2}\n\
Error: Only arrays and Traversables can be unpacked\n\
Error: Only arrays and Traversables can be unpacked\n\
Error: Only arrays and Traversables can be unpacked\n\
TypeError: Only arrays and Traversables can be unpacked\n\
[[4],{\"x\":1,\"0\":2}]\n\
40,1560\n\
boom\n\
boom\n\
";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected.repeat(3), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Unpacked generator keys follow PHP: a key that is neither int nor string raises `Error`, a
/// numeric string is renumbered like an integer, and a throwing `key()` releases the value.
#[test]
fn test_array_literal_spread_generator_key_rules() {
    let source = r#"<?php
function keyed(mixed $key) { yield $key => str_repeat('x', 3); }
function strings() { yield "5" => 'a'; yield "5" => 'b'; yield "09" => 'z'; yield 9 => 'c'; yield "k" => 'd'; }
class ThrowingKey implements Iterator {
  private int $i = 0;
  function current(): mixed { return str_repeat('v', 10 + $this->i); }
  function key(): mixed { if ($this->i == 1) throw new Exception("key"); return $this->i; }
  function next(): void { $this->i++; }
  function rewind(): void { $this->i = 0; }
  function valid(): bool { return $this->i < 3; }
}
for ($r = 0; $r < 3; $r++) {
  foreach ([true, 1.5, null, 7] as $key) {
    try { echo json_encode([...keyed($key)]), "\n"; }
    catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
  }
  echo json_encode([...strings()]), "\n";
  try { $out = [...new ThrowingKey()]; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
}
"#;
    let round = "Error: Keys must be of type int|string during array unpacking\n\
                 Error: Keys must be of type int|string during array unpacking\n\
                 Error: Keys must be of type int|string during array unpacking\n\
                 [\"xxx\"]\n{\"0\":\"a\",\"1\":\"b\",\"09\":\"z\",\"2\":\"c\",\"k\":\"d\"}\nkey\n";
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, round.repeat(3));
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
