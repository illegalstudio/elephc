//! Purpose:
//! Regression tests for programs elephc refused while php compiles and runs them, found by rooting
//! every class of the Symfony Demo's `vendor/` in a build without the interpreter.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Each expected output is what local php prints.

use crate::support::*;

/// A class declaring a method itself owes no `insteadof` for the traits that also bring it:
/// symfony's `DnsResolvingHttpClient` gets `withOptions()` from two of its traits.
#[test]
fn test_a_method_the_class_declares_settles_a_trait_conflict() {
    let out = compile_and_run(
        r#"<?php
trait A { public function m(): string { return 'a'; } }
trait B { public function m(): string { return 'b'; } }
final class Own { use A; use B; public function m(): string { return 'own'; } }
trait Both { use A; use B; public function m(): string { return 'trait'; } }
final class ViaTrait { use Both; }
echo (new Own)->m(), ' ', (new ViaTrait)->m(), "\n";
"#,
    );
    assert_eq!(out, "own trait\n");
}

/// The object behind an interface may declare `__toString()`: php converts it where a `string` is
/// declared, which symfony's `CommandTester` does with an `InputInterface`, and league/uri with a
/// `Stringable|string` parameter.
#[test]
fn test_an_interface_argument_may_convert_to_a_string_parameter() {
    let out = compile_and_run(
        r#"<?php
interface I {}
class S implements I { public function __toString(): string { return 'stringable'; } }
class P { public function __construct(public readonly string $v) {} }
function plain(I $i): string { return (new P($i))->v; }
function either(\Stringable|string $s): string { return (string) $s; }
function viaUnion(I $i): string { return either($i); }
echo plain(new S), ' ', viaUnion(new S), "\n";
"#,
    );
    assert_eq!(out, "stringable stringable\n");
}

/// `RecursiveIteratorIterator` hands a method it lacks to the iterator of the current level, and
/// answers php's own `Error` when that one lacks it too.
#[test]
fn test_recursive_iterator_iterator_forwards_to_the_inner_iterator() {
    let out = compile_and_run(
        r#"<?php
$dir = sys_get_temp_dir() . '/elephc_forward_' . getmypid();
mkdir($dir . '/sub', 0777, true);
touch($dir . '/sub/f.txt');
$names = [];
foreach ($it = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($dir, RecursiveDirectoryIterator::SKIP_DOTS), RecursiveIteratorIterator::SELF_FIRST) as $item) {
    $names[] = $it->getSubPathname();
}
sort($names);
echo implode(',', $names), "\n";
try { $it->nope(); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
unlink($dir . '/sub/f.txt'); rmdir($dir . '/sub'); rmdir($dir);
"#,
    );
    assert_eq!(out, "sub,sub/f.txt\nError: Call to undefined method RecursiveIteratorIterator::nope()\n");
}

/// In LEAVES_ONLY an element with children is no leaf, also at the maximum depth.
#[test]
fn test_recursive_iterator_iterator_max_depth_skips_what_it_cannot_enter() {
    let out = compile_and_run(
        r#"<?php
$tree = new RecursiveIteratorIterator(new RecursiveArrayIterator([1, [2, [3]], 4]));
$tree->setMaxDepth(1);
echo $tree->getMaxDepth(), ':', implode(',', iterator_to_array($tree, false)), "\n";
$self = new RecursiveIteratorIterator(new RecursiveArrayIterator([1, [2, [3]]]), RecursiveIteratorIterator::CHILD_FIRST);
$self->setMaxDepth(1);
echo count(iterator_to_array($self, false)), "\n";
"#,
    );
    assert_eq!(out, "1:1,2,4\n4\n");
}

/// `match (true)` narrows an `instanceof` arm like a ternary: nette's `Iterables::toIterator()` calls
/// a method on an `iterable` parameter there.
#[test]
fn test_match_true_arm_narrows_an_iterable_to_its_instanceof() {
    let out = compile_and_run(
        r#"<?php
class Pack implements IteratorAggregate {
    public function getIterator(): Iterator { return new ArrayIterator([1, 2]); }
}
class Plain implements Iterator {
    private int $i = 0;
    public function current(): mixed { return 'p' . $this->i; }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i++; }
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < 1; }
}
function toIterator(iterable $iterable): Iterator {
    return match (true) {
        $iterable instanceof Iterator => $iterable,
        $iterable instanceof IteratorAggregate => toIterator($iterable->getIterator()),
        is_array($iterable) => new ArrayIterator($iterable),
        default => throw new LogicException('no'),
    };
}
echo implode(',', iterator_to_array(toIterator(new Pack))), "\n";
echo implode(',', iterator_to_array(toIterator(new Plain))), "\n";
echo implode(',', iterator_to_array(toIterator([7, 8]))), "\n";
"#,
    );
    assert_eq!(out, "1,2\np0\n7,8\n");
}

/// A closure is lowered once per scope it may be bound to. `self::` in the copy for a class without
/// the method is php's run-time `Error`, not a reason to refuse the program.
#[test]
fn test_a_closure_copy_for_a_scope_without_the_method_still_compiles() {
    let out = compile_and_run(
        r#"<?php
class Host {
    private static function only(): string { return 'only'; }
    public function make(): Closure { return function (): string { return self::only() . get_class($this); }; }
}
class Other {}
function rebind(callable $closure): callable { return Closure::bind($closure, new Other, Other::class); }
$f = (new Host)->make();
echo ($argc > 5 ? rebind($f) : $f)(), "\n";
"#,
    );
    assert_eq!(out, "onlyHost\n");
}

/// A class declaring `bindTo()` (symfony's `HttpOptions`) must not turn `$closure->bindTo()` into a
/// call on null: php decides on the object the `mixed` receiver holds.
#[test]
fn test_bind_to_on_a_mixed_receiver_splits_closures_from_objects() {
    let out = compile_and_run(
        r#"<?php
class Options {
    public string $to = '';
    public function bindTo(string $bindto, ?string $unused = null): static { $this->to = $bindto; return $this; }
}
class Target { private int $secret = 5; }
function make($class) {
    static $base = null;
    $base ??= static function ($o) { return $o->secret; };
    return $base->bindTo(null, $class);
}
function bindEither($value, $first, $second) { return $value->bindTo($first, $second); }
echo make('Target')(new Target), "\n";
echo bindEither(new Options, 'addr', 'x')->to, "\n";
echo bindEither(make('Target'), null, 'Target')(new Target), "\n";
"#,
    );
    assert_eq!(out, "5\naddr\n5\n");
}

/// `stream_socket_server()` writes its two outputs, as symfony's `DumpServer` reads them.
#[test]
fn test_stream_socket_server_writes_its_error_outputs() {
    let out = compile_and_run(
        r#"<?php
$errno = 99;
$errstr = 'unset';
$server = stream_socket_server('tcp://127.0.0.1:0', $errno, $errstr);
echo get_debug_type($server), ' ', $errno, ' [', $errstr, "]\n";
"#,
    );
    assert_eq!(out, "resource (stream) 0 []\n");
}

/// Each clause of a `for` can define what the other reads.
#[test]
fn test_for_update_and_body_may_define_each_others_variables() {
    let out = compile_and_run(
        r#"<?php
for ($written = 0, $i = 0; $written < 6; $written += $bytes) { $bytes = 2; $i++; }
echo $written, ' ', $i, "\n";
for ($i = 0; $i < 2; $i++, $last = $i) { echo isset($last) ? 'set' : 'unset', "\n"; }
"#,
    );
    assert_eq!(out, "6 3\nunset\nset\n");
}

/// A nullable argument the caller tested is php's run-time check, not a refusal: symfony's
/// `HttplugWaitLoop` hands its `?SplObjectStorage` to an `iterable` parameter.
#[test]
fn test_a_nullable_argument_reaches_a_wider_parameter() {
    let out = compile_and_run(
        r#"<?php
class Client { public function stream(Countable|iterable $r): int { return count($r); } }
class Loop {
    public function __construct(private Client $client, private ?SplObjectStorage $pool) {}
    public function wait(): int {
        if (!$this->pool) { return -1; }
        $sum = 0;
        do { $sum += $this->client->stream($this->pool); } while ($sum < 0);
        return $sum;
    }
}
$pool = new SplObjectStorage;
$pool->attach(new stdClass);
echo (new Loop(new Client, $pool))->wait(), (new Loop(new Client, null))->wait(), "\n";
"#,
    );
    assert_eq!(out, "1-1\n");
}

/// `array_column()` over a list only a closure fills, as flex's `Downloader` fills `$retries`.
#[test]
fn test_array_column_over_a_list_a_closure_fills() {
    let out = compile_and_run(
        r#"<?php
function collect(bool $add): array {
    $retries = [];
    $note = function (string $url) use (&$retries) { $retries[] = [$url, 1]; };
    if ($add) { $note('a'); $note('b'); }
    foreach ($retries as [$url, $n]) { echo $url, $n, ' '; }
    return array_column($retries, 0);
}
echo implode(',', collect(true)), '|', implode(',', collect(false)), "\n";
"#,
    );
    assert_eq!(out, "a1 b1 a,b|\n");
}

/// A container pointer has no null, so a by-reference array parameter that stores one takes a
/// boxed cell on both sides of the call: `AmpResponse::generateResponse()` does `$options = null`.
#[test]
fn test_a_by_reference_array_parameter_can_store_null() {
    let out = compile_and_run(
        r#"<?php
function generate(array &$options, array &$info): int {
    $n = count($options);
    $options = null;
    $info['n'] = $n;
    return $n;
}
$o = ['a' => 1];
$i = [];
echo generate($o, $i), ' ', var_export($o, true), ' ', $i['n'], "\n";
function outer(array &$options) {
    $f = static function () use (&$options): void { $options = null; };
    $f();
}
$p = [1];
outer($p);
var_dump($p);
"#,
    );
    assert_eq!(out, "1 NULL 1\nNULL\n");
}

/// A subclass of `CachingIterator` with `__set()` sends the built-in constructor's write through
/// the run-time ladder, which needs the inner iterator's slot to be visible there.
#[test]
fn test_caching_iterator_subclass_with_magic_set() {
    let out = compile_and_run(
        r#"<?php
class Caching extends \CachingIterator {
    public function __set(string $name, mixed $value): void { throw new LogicException("no $name"); }
    public function __construct(iterable $items) { parent::__construct(new \ArrayIterator($items), 0); }
}
foreach ($c = new Caching([1, 2]) as $v) { echo $v, ':', var_export($c->hasNext(), true), "\n"; }
"#,
    );
    assert_eq!(out, "1:true\n2:false\n");
}

/// With frame readers the unwinder writes the uncaught report, so no raise site may store its own
/// rendering of it: that was 54 MB of the Symfony Demo's data, read by nothing.
#[test]
fn test_a_raise_site_stores_no_uncaught_report_when_frames_write_it() {
    let source = r#"<?php
function ratio(int $a, int $b): int { return intdiv($a, $b); }
try { throw new RuntimeException('x'); } catch (RuntimeException $e) { echo ratio(4, 2), "\n"; }
"#;
    let dir = make_cli_test_dir("elephc_no_prerendered_report");
    let (asm, _runtime, _libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(asm.contains("Division by zero"), "the message itself stays");
    assert!(!asm.contains("Uncaught DivisionByZeroError"), "the rendered report is gone");
}

/// `&__get()` hands the magic read its value (nette's `SmartObject`).
#[test]
fn test_by_reference_magic_get_reads_the_value() {
    let out = compile_and_run(
        r#"<?php
trait Smart {
    public function &__get(string $name) {
        $m = 'get' . ucfirst($name);
        if (method_exists($this, $m)) { return $this->$m(); }
        throw new LogicException("Cannot read $name");
    }
}
class Page { use Smart; public function getTitle(): string { return 'computed'; } }
echo (new Page)->title, "\n";
"#,
    );
    assert_eq!(out, "computed\n");
}

/// A generator declared by reference still returns its generator object.
#[test]
fn test_a_by_reference_generator_compiles() {
    let out = compile_and_run(
        r#"<?php
class Bag implements IteratorAggregate {
    public array $items = [1, 2];
    public function &getIterator(): Iterator { foreach ($this->items as $k => $v) { yield $k => $v; } }
}
foreach (new Bag as $k => $v) { echo $k, $v, ' '; }
echo "\n";
"#,
    );
    assert_eq!(out, "01 12 \n");
}

/// A closure bound to no scope reaches `self::` only as php's run-time `Error`.
#[test]
fn test_a_closure_copy_without_a_scope_still_compiles() {
    let out = compile_and_run(
        r#"<?php
class Host {
    private static function only(): string { return 'only'; }
    public function make(): Closure { return function (): string { return self::only() . get_class($this); }; }
}
function rebind(callable $closure): callable { return Closure::bind($closure, null, null); }
$f = (new Host)->make();
echo ($argc > 5 ? rebind($f) : $f)(), "\n";
"#,
    );
    assert_eq!(out, "onlyHost\n");
}

/// `cmp` takes a 12-bit immediate, and vendor/ alone has more classes than that.
#[test]
fn test_dynamic_new_compares_class_ids_past_the_cmp_immediate() {
    let classes: String = (0..4_200)
        .map(|index| format!("class C{index} extends Base {{ public function name(): string {{ return 'C{index}'; }} }}\n"))
        .collect();
    let source = format!(
        r#"<?php
class Base {{ public function __construct(public int $v = 0) {{}} }}
{classes}
function make(string $name, int $v): Base {{
    if (!is_subclass_of($name, Base::class)) {{ throw new LogicException($name); }}
    return new $name($v);
}}
foreach (['C5', 'C4199'] as $name) {{ $o = make($name, 3); echo get_class($o), ' ', $o->v, "\n"; }}
"#
    );
    assert_eq!(compile_and_run(&source), "C5 3\nC4199 3\n");
}

/// Strings occupy 16-byte slots: `array_unshift()` keeps source order, copy-on-write and the count,
/// on an empty array too. `DumpDataCollector::__destruct()` prepends to `headers_list()`.
#[test]
fn test_array_unshift_prepends_strings() {
    let out = compile_and_run(
        r#"<?php
function prefixed(array $h): array { array_unshift($h, 'x' . count($h)); return $h; }
$a = ['b', 'c'];
$copy = $a;
echo array_unshift($a, 'a'), ' ', implode(',', $a), ' ', implode(',', $copy), "\n";
echo array_unshift($a, 'y', 'z'), ' ', implode(',', $a), "\n";
$grown = [];
for ($i = 0; $i < 40; $i++) { $grown[] = "s$i"; }
for ($i = 0; $i < 40; $i++) { array_unshift($grown, "p$i"); }
echo count($grown), ' ', $grown[0], ' ', $grown[39], ' ', $grown[40], ' ', $grown[79], "\n";
$empty = headers_list();
array_unshift($empty, 'only');
echo implode(',', $empty), ' ', implode(',', prefixed(['k'])), "\n";
"#,
    );
    assert_eq!(out, "3 a,b,c b,c\n5 y,z,a,b,c\n80 p39 p0 s0 s39\nonly x1,k\n");
}

/// A trait method calling `method_exists` compiles, links and runs: the reflection invokers'
/// owner visitors stay defined when their bodies are shared under content names.
#[test]
fn test_method_exists_inside_a_trait_links_and_runs() {
    let out = compile_and_run(
        r#"<?php
trait T { public function has(string $m): string { return method_exists($this, $m) ? "y" : "n"; } }
class A { use T; public function f(): void {} }
$a = new A;
echo $a->has("f"), $a->has("g"), $a->has("has"), "\n";
"#,
    );
    assert_eq!(out, "yny\n");
}
