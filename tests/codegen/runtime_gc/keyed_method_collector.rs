//! Purpose:
//! Runtime regressions for methods whose variadic collector receives unknown named arguments.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - A method with a declared variadic type kept `array<T>` storage while the call passed a hash,
//!   so its body read the hash header as a list: a crash, or a wrong key and value.
//! - Every fixture also calls the same methods by position, because one compiled body serves
//!   both layouts.
//! - Every fixture runs under heap debug: the body owns a boxed copy of the caller's collector.
//! - Expected output was produced by the PHP interpreter.

use crate::support::*;

/// Compiles `source` under heap debug and checks its output and a leak-free exit.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Instance, static, constructor, nullsafe and generator calls keep the names, with typed
/// and untyped collectors and with a body that only asks for `func_num_args()`.
#[test]
fn test_keyed_method_collector_through_every_call_form() {
    assert_clean_output(
        r#"<?php
class Calls {
    public function __construct(string ...$r) { echo 'new ', json_encode($r), "\n"; }
    public function typed(string ...$r): void { foreach ($r as $k => $v) { echo $k, '=', $v, ' '; } echo count($r), "\n"; }
    public function ints(int ...$r): void { foreach ($r as $k => $v) { echo $k, '=', $v + 1, ' '; } echo array_sum($r), "\n"; }
    public function plain(...$r): void { echo count($r), json_encode($r), "\n"; }
    public function counted(string ...$r): void { echo func_num_args(), json_encode($r), "\n"; }
    public static function fixed(string $a, string ...$r): string { return $a . implode(',', $r) . implode(',', array_keys($r)); }
    public function gen(int ...$r): Generator { foreach ($r as $k => $v) { yield $k => $v; } }
}
$x = 'ab' . $argc;
$o = new Calls($x, x: $x . '!');
new Calls($x);
$o->typed($x, x: $x . '!'); $o->typed(x: 'literal'); $o->typed($x, $x); $o->typed();
$o->ints(x: 5, y: $argc); $o->ints(7, 8);
$o->plain($x, k: 1); $o->plain(1);
$o->counted(x: $x); $o->counted($x);
echo Calls::fixed($x, k: $x), ' ', Calls::fixed(k: $x, a: 'first'), ' ', Calls::fixed($x, 'z'), "\n";
foreach ($o->gen(1, x: 2) as $k => $v) { echo $k, '=', $v, ' '; }
foreach ($o->gen(3, 4) as $k => $v) { echo $k, '=', $v, ' '; }
echo "\n";
$o?->typed(n: $x);
"#,
        "new {\"0\":\"ab1\",\"x\":\"ab1!\"}\nnew [\"ab1\"]\n\
         0=ab1 x=ab1! 2\nx=literal 1\n0=ab1 1=ab1 2\n0\n\
         x=6 y=2 6\n0=8 1=9 15\n\
         2{\"0\":\"ab1\",\"k\":1}\n1[1]\n\
         0{\"x\":\"ab1\"}\n1[\"ab1\"]\n\
         ab1ab1k firstab1k ab1z0\n\
         0=1 x=2 0=3 1=4 \n\
         n=ab1 1\n",
    );
}

/// An enum method keeps the names too. An enum case is a singleton that lives until exit, so this
/// fixture does not ask for a leak-free heap.
#[test]
fn test_keyed_enum_method_collector() {
    let out = compile_and_run(
        r#"<?php
enum Suit { case Hearts; public function label(string ...$r): string { return $this->name . json_encode($r); } }
$x = 'ab' . $argc;
echo Suit::Hearts->label($x, k: $x), Suit::Hearts->label($x);
"#,
    );
    assert_eq!(out, "Hearts{\"0\":\"ab1\",\"k\":\"ab1\"}Hearts[\"ab1\"]");
}

/// The caller and the selected implementation agree on the collector through an interface, an
/// abstract class, an override, a trait, `parent::`, `static::` and a `mixed` receiver.
#[test]
fn test_keyed_method_collector_through_dispatch() {
    assert_clean_output(
        r#"<?php
interface Sink { public function put(string $a, string ...$r): string; }
abstract class Base implements Sink {
    abstract public function put(string $a, string ...$r): string;
    public static function run(string ...$r): string { return static::name(...$r); }
    public static function name(string ...$r): string { return 'base' . json_encode($r); }
}
class First extends Base {
    public function put(string $a, string ...$r): string { return 'first' . json_encode($r); }
    public static function name(string ...$r): string { return 'first' . json_encode(array_map('strtoupper', $r)); }
}
class Second extends First {
    public function put(string $a = 'none', string ...$r): string { return 'second ' . $a . ' ' . parent::put($a, ...$r) . self::name(...$r); }
}
class Inherits extends First {}
trait Keys { public function put(string $a, string ...$r): string { return 'trait' . implode(',', array_keys($r)); } }
class Third implements Sink { use Keys; }
function send(Sink $s, string $x): string { return $s->put($x, z: $x . 'z'); }
function dynamic(mixed $s, string $x): string { return $s->put($x, z: $x); }
$x = 'q' . $argc;
foreach ([new First(), new Second(), new Inherits(), new Third()] as $s) {
    echo send($s, $x), ' | ', dynamic($s, $x), ' | ', $s->put($x, $x), "\n";
}
echo (new Second())->put(k: $x), "\n", First::run($x, k: $x), Base::name(k: $x), Second::name($x), "\n";
"#,
        "first{\"z\":\"q1z\"} | first{\"z\":\"q1\"} | first[\"q1\"]\n\
         second q1 first{\"z\":\"q1z\"}first{\"z\":\"Q1Z\"} | second q1 first{\"z\":\"q1\"}first{\"z\":\"Q1\"} | second q1 first[\"q1\"]first[\"Q1\"]\n\
         first{\"z\":\"q1z\"} | first{\"z\":\"q1\"} | first[\"q1\"]\n\
         traitz | traitz | trait0\n\
         second none first{\"k\":\"q1\"}first{\"k\":\"Q1\"}\n\
         first{\"0\":\"Q1\",\"k\":\"Q1\"}base{\"k\":\"q1\"}first[\"Q1\"]\n",
    );
}

/// Array builtins and writes read either layout, and a stored copy survives later changes.
#[test]
fn test_keyed_method_collector_body_uses_array_builtins() {
    assert_clean_output(
        r#"<?php
class Body {
    private array $kept = [];
    public function all(string ...$r): array {
        $this->kept[] = $r;
        $t = $r;
        $t['n'] = 'm';
        $mapped = array_map(fn ($v) => $v . '!', $r);
        $has = [isset($r['x']), $r['x'] ?? '-', $r[0] ?? '-', in_array('ab1', $r), array_values($r)];
        unset($r['x']);
        ksort($r);
        return [$mapped, $has, $r, $t, array_slice($t, 1), array_pop($t), array_reverse($r, true), array_merge($r, ['e' => 1]), $this->kept];
    }
}
$b = new Body();
$x = 'ab' . $argc;
echo json_encode($b->all($x, x: $x . 'x', y: 'k')), "\n", json_encode($b->all($x, $x)), "\n", json_encode($b->all()), "\n";
"#,
        concat!(
            r#"[{"0":"ab1!","x":"ab1x!","y":"k!"},[true,"ab1x","ab1",true,["ab1","ab1x","k"]],{"0":"ab1","y":"k"},{"0":"ab1","x":"ab1x","y":"k","n":"m"},{"x":"ab1x","y":"k","n":"m"},"m",{"y":"k","0":"ab1"},{"0":"ab1","y":"k","e":1},[{"0":"ab1","x":"ab1x","y":"k"}]]"#, "\n",
            r#"[["ab1!","ab1!"],[false,"-","ab1",true,["ab1","ab1"]],["ab1","ab1"],{"0":"ab1","1":"ab1","n":"m"},{"0":"ab1","n":"m"},"m",{"1":"ab1","0":"ab1"},{"0":"ab1","1":"ab1","e":1},[{"0":"ab1","x":"ab1x","y":"k"},["ab1","ab1"]]]"#, "\n",
            r#"[[],[false,"-","-",false,[]],[],{"n":"m"},[],"m",[],{"e":1},[{"0":"ab1","x":"ab1x","y":"k"},["ab1","ab1"],[]]]"#, "\n",
        ),
    );
}

/// Unpacked keys reach the collector, including through a second method and a callable array.
#[test]
fn test_keyed_method_collector_receives_unpacked_and_forwarded_keys() {
    assert_clean_output(
        r#"<?php
class Chain {
    public function outer(mixed ...$r): string { return count($r) . $this->inner(...$r); }
    public function inner(string ...$q): string { return json_encode(array_map(fn ($v) => $v . '!', $q)); }
    public function direct(string ...$q): string { return implode(',', array_keys($q)); }
}
function unpack_mixed(Chain $c, mixed $a): string { return $c->direct(...$a); }
function unpack_array(Chain $c, array &$a): string { return $c->outer(...$a); }
$c = new Chain();
$x = 'u' . $argc;
$list = [$x, 'v'];
$hash = ['a' => $x, 'b' => 'w'];
echo $c->outer(...$list), $c->outer(...$hash), $c->outer($x, k: $x), "\n";
echo unpack_mixed($c, $list), ' ', unpack_mixed($c, $hash), ' ', unpack_array($c, $list), unpack_array($c, $hash), "\n";
$callable = [$c, 'direct'];
echo $callable(k: $x), ' ', $callable($x), ' ', call_user_func_array([$c, 'inner'], $hash), call_user_func_array([$c, 'inner'], $list), "\n";
"#,
        "2[\"u1!\",\"v!\"]2{\"a\":\"u1!\",\"b\":\"w!\"}2{\"0\":\"u1!\",\"k\":\"u1!\"}\n\
         0,1 a,b 2[\"u1!\",\"v!\"]2{\"a\":\"u1!\",\"b\":\"w!\"}\n\
         k 0 {\"a\":\"u1!\",\"b\":\"w!\"}[\"u1!\",\"v!\"]\n",
    );
}

/// The declared element type still applies: an `int` becomes the declared `float`, a numeric
/// string becomes the declared `int`, and a value PHP cannot convert is refused.
#[test]
fn test_keyed_method_collector_converts_declared_elements() {
    assert_clean_output(
        r#"<?php
class Typed {
    public static function floats(float ...$r): void { var_dump($r); }
    public function ints(int ...$r): void { var_dump($r); }
}
function probe(mixed $v): void {
    try { (new Typed())->ints($v, x: $v); } catch (TypeError $e) { echo substr($e->getMessage(), 0, 60), "\n"; }
}
Typed::floats(1, a: 2); Typed::floats(3);
probe(5); probe('6'); probe('z' . $argc);
"#,
        "array(2) {\n  [0]=>\n  float(1)\n  [\"a\"]=>\n  float(2)\n}\n\
         array(1) {\n  [0]=>\n  float(3)\n}\n\
         array(2) {\n  [0]=>\n  int(5)\n  [\"x\"]=>\n  int(5)\n}\n\
         array(2) {\n  [0]=>\n  int(6)\n  [\"x\"]=>\n  int(6)\n}\n\
         Typed::ints(): Argument #1 must be of type int, string given\n",
    );
}
