//! Purpose:
//! Verifies objects of eval-declared classes that outlive the activation that created them.
//!
//! Called from:
//! - `codegen_tests` through the codegen module tree.
//!
//! Key details:
//! - The class, its members and its destructor must survive the return of the declaring function.
//! - Heap debug proves that the retained eval context releases everything with its last instance.

use crate::support::{compile_and_run, compile_and_run_with_heap_debug};

/// An object returned by the function whose `eval()` created it keeps its class, and its
/// destructor runs when the last owner drops it.
#[test]
fn test_eval_object_keeps_its_class_after_the_declaring_function_returns() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function make(string $code): mixed { return eval($code); }
function run(): void {
    $o = make('class Escaped { public $p = 1; public function m() { return "m" . $this->p; }
        public function __destruct() { echo "bye;"; } } return new Escaped();');
    $o->p = 2;
    echo get_class($o), ';', $o->m(), ';', $o->p, ';';
}
run();
echo 'end';
"#);
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "Escaped;m2;2;bye;end");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// `var_dump()` lists a typed property that holds no value as `uninitialized(T)` without counting
/// it, while the other views omit it. Ordinary array keys that look like view markers are kept.
#[test]
fn test_compiled_var_dump_lists_uninitialized_eval_properties() {
    let output = compile_and_run_with_heap_debug(r#"<?php
eval('class T { public ?int $d; protected string $b = "x"; private bool $c; public $plain; public int $gone = 1; public T $self; }
function mk() { $t = new T; unset($t->gone); return $t; }');
$o = mk();
var_dump($o); var_dump(count((array) $o), json_encode($o));
var_dump(["\0\x02x" => 2]);
"#);
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(without_object_ids(&output.stdout), "object(T) (2) {\n  [\"d\"]=>\n  uninitialized(?int)\n  [\"b\":protected]=>\n  string(1) \"x\"\n  [\"c\":\"T\":private]=>\n  uninitialized(bool)\n  [\"plain\"]=>\n  NULL\n  [\"gone\"]=>\n  uninitialized(int)\n  [\"self\"]=>\n  uninitialized(T)\n}\nint(2)\nstring(14) \"{\"plain\":null}\"\narray(1) {\n  [\"\0\x02x\"]=>\n  int(2)\n}\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Compiled printers, casts, iteration and encoders show an eval-declared object or enum case as
/// PHP does: its class, its property visibility and its `__debugInfo()`, `__serialize()`,
/// `__sleep()` and `jsonSerialize()` hooks, including one that throws.
#[test]
fn test_compiled_code_displays_eval_objects_like_php() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function make(string $code): mixed { return eval($code); }
$o = make('class Dyn { public $a = 1; protected $b = 2; private $c = 3; } return new Dyn;');
var_dump($o); print_r($o); var_export($o); echo "\n";
echo json_encode([$o]), "\n", str_replace("\0", "~", serialize($o)), "\n";
echo count((array) $o), count(get_object_vars($o)), "\n";
foreach ($o as $k => $v) { echo "$k=$v;\n"; }
$j = make('class Dj implements JsonSerializable { public $a = 1; public function jsonSerialize(): mixed { return ["x" => 5]; } } return new Dj;');
echo json_encode(["k" => $j]), "\n";
$m = make('class Dm { private $a = 1; public function __serialize(): array { return ["z" => 2]; } public function __debugInfo(): array { return ["shown" => true]; } } return new Dm;');
echo serialize($m), "\n"; var_dump($m);
$s = make('class Ds { public $a = 1; public $b = 2; public function __sleep() { return ["b"]; } } return new Ds;');
echo serialize($s), "\n";
$t = make('class Dt implements JsonSerializable { public function jsonSerialize(): mixed { throw new RuntimeException("boom"); } } return new Dt;');
try { echo json_encode(["a" => 1, "b" => $t]); } catch (RuntimeException $x) { echo $x->getMessage(), "\n"; }
$e = make('enum Suit: string { case H = "h"; } return [Suit::H];');
var_dump($e); print_r($e); var_export($e[0]); echo "\n", json_encode($e), serialize($e), "\n";
"#);
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(without_object_ids(&output.stdout), r#"object(Dyn) (3) {
  ["a"]=>
  int(1)
  ["b":protected]=>
  int(2)
  ["c":"Dyn":private]=>
  int(3)
}
Dyn Object
(
    [a] => 1
    [b:protected] => 2
    [c:Dyn:private] => 3
)
\Dyn::__set_state(array(
   'a' => 1,
   'b' => 2,
   'c' => 3,
))
[{"a":1}]
O:3:"Dyn":3:{s:1:"a";i:1;s:4:"~*~b";i:2;s:6:"~Dyn~c";i:3;}
31
a=1;
{"k":{"x":5}}
O:2:"Dm":1:{s:1:"z";i:2;}
object(Dm) (1) {
  ["shown"]=>
  bool(true)
}
O:2:"Ds":1:{s:1:"b";i:2;}
boom
array(1) {
  [0]=>
  enum(Suit::H)
}
Array
(
    [0] => Suit Enum:string
        (
            [name] => H
            [value] => h
        )

)
\Suit::H
["h"]a:1:{i:0;E:6:"Suit:H";}
"#);
}

/// Drops the `#N` handles `var_dump()` prints, which depend on allocation order.
fn without_object_ids(output: &str) -> String {
    let mut parts = output.split('#');
    let mut result = parts.next().unwrap_or_default().to_string();
    for part in parts {
        result.push_str(part.trim_start_matches(|c: char| c.is_ascii_digit()));
    }
    result
}

/// Verifies that a property removed by compiled `unset()` is gone for eval() code and for every
/// view of the object, and comes back when written again.
#[test]
fn test_compiled_unset_reaches_eval_objects() {
    let out = compile_and_run(
        r#"<?php
eval('class T { public $p = 1; public int $q = 2; public $r = 3;
  public function has() { return isset($this->p) ? "y" : "n"; } }
function mk() { return new T; }');
function zap(mixed $o) { unset($o->p); unset($o->q); }
$o = mk();
zap($o);
var_dump($o, isset($o->p), $o->has(), count((array) $o));
$o->p = 9;
echo json_encode($o), $o->has(), "\n";
"#,
    );
    assert_eq!(
        without_object_ids(&out),
        "object(T) (1) {\n  [\"q\"]=>\n  uninitialized(int)\n  [\"r\"]=>\n  int(3)\n}\nbool(false)\nstring(1) \"n\"\nint(1)\n{\"p\":9,\"r\":3}y\n"
    );
}

/// Verifies that `__sleep()` names resolve against the object's own class, never a private
/// property of its parent, and that a unit enum of eval() code has no JSON value.
#[test]
fn test_compiled_serialize_and_json_encode_eval_sleep_and_unit_enums() {
    let out = compile_and_run(
        r#"<?php
eval('class P { private $secret = "parent"; protected $prot = 1; }
class C extends P { public $secret = "child"; public function __sleep() { return ["secret", "prot"]; } }
class D extends P { public function __sleep() { return ["secret"]; } }
enum U { case Ready; } function mk($c) { return new $c; } function u() { return U::Ready; }');
echo str_replace("\0", "~", serialize(mk("C"))), "\n";
echo str_replace("\0", "~", serialize(mk("D"))), "\n";
var_dump(json_encode(u()), json_last_error(), json_encode([u(), 1]));
echo json_encode([u(), 1], JSON_PARTIAL_OUTPUT_ON_ERROR), "\n";
try { json_encode(u(), JSON_THROW_ON_ERROR); } catch (JsonException $e) { echo $e->getCode(), "\n"; }
"#,
    );
    assert!(out.contains("O:1:\"C\":2:{s:6:\"secret\";s:5:\"child\";s:7:\"~*~prot\";i:1;}\n"), "{out}");
    assert!(out.ends_with("O:1:\"D\":0:{}\nbool(false)\nint(11)\nbool(false)\n[0,1]\n11\n"), "{out}");
}

/// Verifies that an array literal keeps the value a function declared by eval() returns, instead
/// of converting it to an integer.
#[test]
fn test_array_literals_keep_eval_function_results() {
    let out = compile_and_run(
        r#"<?php
eval('function u() { return "abc"; } function f() { return 1.5; }');
echo json_encode([[u(), 1], ["k" => u(), "n" => 1], [u(), f()], [...[u()], 3]]);
"#,
    );
    assert_eq!(out, "[[\"abc\",1],{\"k\":\"abc\",\"n\":1},[\"abc\",1.5],[\"abc\",3]]");
}

/// Statics of an eval-declared class outlive the declaring function with its escaped instance,
/// and a value only a static property holds is destructed when the script ends, as PHP does.
#[test]
fn test_escaped_eval_objects_keep_statics_until_the_script_ends() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function mk() {
    return eval('class K { public static int $n = 7;
          public function get() { static $c = 40; $c++; return self::$n + $c; }
          public function __destruct() { echo "K;"; } }
        class R { public static $i; public function __destruct() { echo "R;"; } }
        R::$i = new R;
        return new K;');
}
$k = mk();
echo $k->get(), ';', $k->get(), ';';
unset($k);
echo 'end;';
"#);
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "48;49;K;end;R;");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A serializer hook of an eval-declared class that returns no array fails as in PHP: a
/// `TypeError` for `__serialize()`, a warning and `N;` for `__sleep()`, with nothing leaked.
#[test]
fn test_compiled_serialize_rejects_non_array_eval_hook_results() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function mk(string $code): mixed { return eval($code); }
$t = mk('class T { public function __serialize() { return 1; } } return new T;');
$s = mk('class S { public function __sleep() { return 1; } } return new S;');
for ($i = 0; $i < 3; $i++) {
    try { serialize($t); } catch (TypeError $e) { echo $e->getMessage(), ';'; }
}
echo serialize([$s, 1]);
"#);
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    let refused = "T::__serialize() must return an array;".repeat(3);
    assert!(output.stdout.starts_with(&refused), "{}", output.stdout);
    assert!(output.stderr.contains("S::__sleep() should return an array only containing"), "{}", output.stderr);
    assert!(output.stdout.ends_with("a:2:{i:0;N;i:1;i:1;}"), "{}", output.stdout);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// `JSON_THROW_ON_ERROR` unwinding through an eval object's JSON view releases that view.
#[test]
fn test_compiled_json_errors_release_eval_object_views() {
    let output = compile_and_run_with_heap_debug(r#"<?php
function mk(string $code): mixed { return eval($code); }
$j = mk('class J implements JsonSerializable {
    public function jsonSerialize(): mixed { return [str_repeat("a", 50), NAN]; } } return new J;');
for ($i = 0; $i < 3; $i++) {
    try { json_encode($j, JSON_THROW_ON_ERROR); } catch (JsonException $e) { echo $e->getCode(), ';'; }
}
"#);
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "7;7;7;");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
