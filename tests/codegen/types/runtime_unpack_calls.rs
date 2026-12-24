//! Purpose:
//! End-to-end coverage for unpacking an array whose keys are known only at run time
//! (`$o->m(1, ...arr())` with `arr(): array`) into methods, constructors, closures and functions,
//! with and without a declared variadic.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` stdout.
//! - Methods used to receive the whole array as one argument, and calls with a default or too
//!   few written arguments failed to compile.
//! - Each fixture has to leave a clean `--heap-debug` summary.

use super::*;

/// Declarations shared by the fixtures: `mk()` returns its extra arguments as a plain `array`.
const DECLARATIONS: &str = r#"<?php
function mk(int $n, ...$v): array { return $n > 0 ? $v : ["zz"]; }
function kv(int $n): array { $r = ["b" => str_repeat("B", $n)]; if ($n > 0) { $r["a"] = "A"; } return $r; }
function say($v) { echo "<", json_encode($v), ">"; return $v; }
function f(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; }
function fd(mixed $a, mixed $b = "d", int $c = 7) { return json_encode([$a, $b, $c]) . " "; }
class P { public function p(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; } }
class K extends P {
    const D = "const";
    public $r;
    public function __construct(mixed $a = 0, mixed $b = self::D) { $this->r = json_encode([$a, $b]) . " "; }
    public function m(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; }
    public function u($a, $b) { return json_encode([$a, $b]) . " "; }
    public function t(string $a, int $b) { return json_encode([$a, $b]) . " "; }
    public function d(mixed $a, mixed $b = "d", int $c = 7) { return json_encode([$a, $b, $c]) . " "; }
    public static function s(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; }
    public static function sd(mixed $a, ?string $b = null, int $c = 7) { return json_encode([$a, $b, $c]) . " "; }
    public function p(mixed $a, mixed $b) { return "K" . parent::p(...mk(1, $a, $b)); }
    public function __invoke(mixed $a, mixed $b = "inv") { return json_encode([$a, $b]) . " "; }
}
class S {
    public function __construct(public string $x = "dx", public int $b = 1) {}
    public static function make(...$a) { return new static(...$a); }
    public static function fixed(int $n) { return new static(...mk($n, "q", "4")); }
    public static function tail(int $n) { return new static("w", ...mk($n, "4")); }
    public static function named(int $n) { return new static(...["b" => $n, "x" => str_repeat("k", $n)]); }
    public static function literal(int $n) { return new static(...["q", $n + 1]); }
    public static function written(int $n) { return new static(b: $n + 1, x: "n"); }
    public function show() { return static::class . json_encode([$this->x, $this->b]) . " "; }
}
class T extends S { public function __construct(string $x, int $b = 9) { parent::__construct($x . "T", $b + 10); } }
"#;

/// Runs `body` as `go(int $n)` over a `K` in `$o` and asserts its stdout and a leak-free exit.
/// The space each callee prints after its result is not compared at the end of a line.
fn assert_unpack_calls(body: &str, expected: &str) {
    let source = format!(
        "{DECLARATIONS}function go(int $n) {{ $o = new K;\n{body}\n}}\ngo($argc);\n"
    );
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout.replace(" \n", "\n"), expected.replace(" \n", "\n"));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Instance, nullsafe, inherited, `parent::` and invokable calls bind each element to its parameter.
#[test]
fn test_runtime_array_unpacks_into_methods() {
    assert_unpack_calls(
        r#"echo $o->m(1, ...mk($n, 2)), $o->m(...mk($n, 1, 2)), $o->u(1, ...mk($n, 2)), "\n";
echo $o->t("x", ...mk($n, "5")), $o?->m(1, ...mk($n, 2)), $o->p(1, ...mk($n, 2)), "\n";
echo $o(1, ...mk($n, 2)), $o(...mk($n, 1)), $o->m(1, ...mk($n), ...mk($n, 5)), "\n";
echo $o->m(say(1), ...say(mk($n, say(2)))), "\n";
$x = "old"; echo $o->m($x, ...mk($n, $x = str_repeat("n", $n)));"#,
        r#"[1,2] [1,2] [1,2] 
["x",5] [1,2] K[1,2] 
[1,2] [1,"inv"] [1,5] 
<1><2><[2]>[1,2] 
["old","n"] "#,
    );
}

/// Static calls and `new`, with a named or run-time class, bind the same way.
#[test]
fn test_runtime_array_unpacks_into_static_methods_and_constructors() {
    assert_unpack_calls(
        r#"echo K::s(1, ...mk($n, 2)), K::s(...mk($n, 1, 2)), "\n";
$k = new K(1, ...mk($n, 2)); echo $k->r; $k = new K(...mk($n, 3)); echo $k->r; $k = new K(...mk($n)); echo $k->r, "\n";
$c = "K"; $k = new $c(1, ...mk($n, 2)); echo $k->r;
$k = new class(...mk($n, 1)) { public $v; public function __construct(mixed $a, mixed $b = 3) { $this->v = [$a, $b]; } };
echo json_encode($k->v);"#,
        r#"[1,2] [1,2] 
[1,2] [3,"const"] [0,"const"] 
[1,2] [1,3]"#,
    );
}

/// `new static(...)` binds unpacked and named arguments to the constructor of the class selected at run time.
#[test]
fn test_runtime_array_unpacks_into_late_static_new() {
    assert_unpack_calls(
        r#"echo S::make(...mk($n, "v"))->show(), S::make("v", 3)->show(), T::make("v", 3)->show(), T::fixed($n)->show(), "\n";
echo S::tail($n)->show(), T::tail($n)->show(), S::named($n)->show(), T::named($n)->show(), "\n";
echo S::literal($n)->show(), T::literal($n)->show(), S::written($n)->show(), T::written($n)->show();
try { S::make($n, [1]); } catch (TypeError $e) { echo substr($e->getMessage(), 0, 65); }"#,
        r#"S["v",1] S["v",3] T["vT",13] T["qT",14] 
S["w",4] T["wT",14] S["k",1] T["kT",11] 
S["q",2] T["qT",12] S["n",2] T["nT",12] S::__construct(): Argument #2 ($b) must be of type int, array giv"#,
    );
}

/// Closures, arrow functions, first-class callables and callable values bind the same way.
#[test]
fn test_runtime_array_unpacks_into_closures_and_callables() {
    assert_unpack_calls(
        r#"$c = function (mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; }; echo $c(1, ...mk($n, 2)), $c(...mk($n, 1, 2));
$c = function (mixed $a, mixed $b) use ($n) { return json_encode([$a, $b, $n]) . " "; }; echo $c(1, ...mk($n, 2)), "\n";
$c = fn($a, $b = 4) => json_encode([$a, $b]) . " "; echo $c(1, ...mk($n, 2)), $c(...mk($n, 1));
echo (function (mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; })(1, ...mk($n, 2)), "\n";
$c = $o->m(...); echo $c(1, ...mk($n, 2)); $c = K::sd(...); echo $c(...mk($n, 1)); $c = f(...); echo $c(1, ...mk($n, 2)), "\n";
$c = "f"; echo $c(1, ...mk($n, 2)); $c = [$o, "m"]; echo $c(1, ...mk($n, 2)); echo call_user_func([$o, "m"], 1, ...mk($n, 2));"#,
        r#"[1,2] [1,2] [1,2,1] 
[1,2] [1,4] [1,2] 
[1,2] [1,null,7] [1,2] 
[1,2] [1,2] [1,2] "#,
    );
}

/// Omitted parameters take their defaults, surplus values are ignored and string keys bind by name.
#[test]
fn test_runtime_unpack_fills_defaults_ignores_surplus_and_binds_names() {
    assert_unpack_calls(
        r#"echo $o->d(1, ...mk($n, 2)), $o->d(...mk($n, 2)), K::sd(...mk($n, 1)), fd(1, ...mk($n, 2)), fd(...mk($n, 2)), "\n";
echo $o->m(...mk($n, 1, 2, 3)), K::s(1, ...mk($n, 2, 3)), f(...mk($n, 1, 2, 3)), $o->d(...mk($n, 2, 3, 4, 5)), "\n";
echo $o->m(...kv($n)), $o->d(...mk($n, 1), c: 5), K::sd(...kv($n)), fd(...kv($n));"#,
        r#"[1,2,7] [2,"d",7] [1,null,7] [1,2,7] [2,"d",7] 
[1,2] [1,2] [1,2] [2,3,4] 
["A","B"] [1,"d",5] ["A","B",7] ["A","B",7] "#,
    );
}

/// Missing, mistyped, unknown and repeated arguments throw PHP's errors, naming the method.
#[test]
fn test_runtime_unpack_errors_match_php() {
    assert_unpack_calls(
        r#"$cut = function (Throwable $e) { $m = $e->getMessage(); $from = strpos($m, " in /"); $to = strpos($m, " and ");
 return get_class($e) . ": " . ($from === false ? $m : substr($m, 0, $from) . ($to === false ? "" : substr($m, $to))) . "\n"; };
try { $o->m(...mk($n, 1)); } catch (Error $e) { echo $cut($e); }
try { $o->d(...mk($n)); } catch (Error $e) { echo $cut($e); }
try { $o->t("x", ...mk($n, "abc")); } catch (Error $e) { echo $cut($e); }
try { K::sd(1, ...mk($n, "ok", [1])); } catch (Error $e) { echo $cut($e); }
try { new K(1, ...kv($n)); } catch (Error $e) { echo $cut($e); }
$u = mk($n) + ["zork" => $n]; try { $o->d(1, ...$u); } catch (Error $e) { echo $cut($e); }"#,
        r#"ArgumentCountError: Too few arguments to function K::m(), 1 passed and exactly 2 expected
ArgumentCountError: Too few arguments to function K::d(), 0 passed and at least 1 expected
TypeError: K::t(): Argument #2 ($b) must be of type int, string given, called
TypeError: K::sd(): Argument #3 ($c) must be of type int, array given, called
Error: Named parameter $a overwrites previous argument
Error: Unknown named parameter $zork
"#,
    );
}

/// Callees that declare a variadic, shared by the fixtures below.
const VARIADICS: &str = r#"
function kx(int $n): array { $r = ["x" => str_repeat("X", $n)]; if ($n > 0) { $r["y"] = 2; } return $r; }
function msg(Throwable $e) { return get_class($e) . ": " . explode(" in /", explode(", called", $e->getMessage())[0])[0] . "\n"; }
class St { public function __toString(): string { echo "[S]"; return "s"; } }
function fv(mixed $a, mixed ...$r) { return json_encode([$a, $r]) . count($r) . " "; }
function fdv(mixed $a, mixed $b = "d", ...$r) { return json_encode([$a, $b, $r]) . " "; }
function fi(string $a, int ...$r) { return json_encode([$a, $r, array_sum($r)]) . " "; }
function fs(string $a, string ...$r) { return json_encode([$a, $r]) . " "; }
function fga($a, ...$r) { return func_num_args() . json_encode(func_get_args()) . " "; }
function get(...$r) { return json_encode([$r[0] ?? "none", $r["x"] ?? "none", count($r)]) . " "; }
function srt(...$r) { $r["k"] = 1; ksort($r); $s = $r; sort($s); return json_encode([$r, $s]) . " "; }
function map(...$r) { return json_encode([array_map(fn($x) => $x . "!", $r), array_slice($r, 1), array_merge($r, [9]), array_reverse($r), array_shift($r), $r]) . " "; }
function pass(...$r) { return fv("p", ...$r) . json_encode([count($r), ...$r]) . " "; }
class V {
    public $r;
    public function get(...$r) { return json_encode([$r[0] ?? "none", $r["x"] ?? "none", count($r)]) . " "; }
    public function __construct(string $a = "z", int ...$r) { $this->r = json_encode([$a, $r]) . " "; }
    public function v(mixed $a, string ...$r) { return json_encode([$a, $r]) . " "; }
    public static function s(mixed $a, int ...$r) { return json_encode([$a, $r]) . " "; }
    public static function of(array $a) { return new static(...$a); }
}
interface I { public function m(int ...$r); }
class A1 implements I { public function m(int ...$r) { return "A" . json_encode($r); } }
class A2 implements I { public function m(int|string ...$r) { return "B" . json_encode($r); } }
function im(I $i, array $a) { return $i->m(...$a); }
"#;

/// Runs `body` as [`assert_unpack_calls`] does, with a `V` in `$v` and the variadic callees.
/// `go()` is closed here and only calls `run()`, whose closing brace is the shared helper's.
fn assert_variadic_unpack_calls(body: &str, expected: &str) {
    assert_unpack_calls(
        &format!("$v = new V; run($n, $o, $v); }}\n{VARIADICS}\nfunction run(int $n, K $o, V $v) {{\n{body}"),
        expected,
    );
}

/// An unpacked array fills the regular parameters first and the variadic collects the rest.
#[test]
fn test_runtime_array_unpacks_into_variadic_functions() {
    assert_variadic_unpack_calls(
        r#"echo fv(...mk($n, 1)), fv(...mk($n, 1, 2, "x")), fv(1, ...mk($n, 2)), fv(...mk($n, 1), ...mk($n, 2, 3), ...mk($n)), "\n";
echo fdv(...mk($n, 1)), fdv(...mk($n, 1, 2, 3)), fga(...mk($n, 1, 2, 3)), "\n";
echo fi(...mk($n, 5, "6", 7.0)), fs(...mk($n, "a", 5, true, new St)), "\n";
$x = "old"; echo fv($x, ...mk($n, $x = str_repeat("n", $n)));"#,
        r#"[1,[]]0 [1,[2,"x"]]2 [1,[2]]1 [1,[2,3]]2
[1,"d",[]] [1,2,[3]] 3[1,2,3]
["5",[6,7],13] [S]["a",["5","1","s"]]
["old",["n"]]1 "#,
    );
}

/// Names that match no parameter are collected under their key, from the array or written after it.
#[test]
fn test_runtime_unpack_collects_extra_names_into_a_variadic() {
    assert_variadic_unpack_calls(
        r#"echo fv(1, ...kx($n)), fv(...mk($n, 1), z: 3), fdv(...kv($n)), fv(...["a" => $n, "k$n" => 2]), "\n";
$h = ["a" => $n, "q" => "5"]; echo fi(...$h), $v->v(...mk($n, 1), z: "3"), V::s(...$h);
foreach ([["x" => 1, "a" => 2], ["a" => 1, "z" => "bad"], ["x" => 1]] as $u) {
    try { echo fi(...$u); } catch (Error $e) { echo msg($e); }
}"#,
        r#"[1,{"x":"X","y":2}]2 [1,{"z":3}]1 ["A","B",[]] [1,{"k1":2}]1
["1",{"q":5},5] [1,{"z":"3"}] [1,{"q":5}] ["2",{"x":1},1] TypeError: fi(): Argument #2 must be of type int, string given
ArgumentCountError: Too few arguments to function fi(), 0 passed
"#,
    );
}

/// The body reads, writes, sorts, maps and forwards a variadic that holds names like any array.
#[test]
fn test_variadic_body_uses_collected_names_like_any_array() {
    assert_variadic_unpack_calls(
        r#"echo get(x: $n, y: 2), get(3, $n), $v->get(3, x: $n), "\n", srt(u: 3, v: 2), srt(3, $n), "\n";
echo map(x: "X", y: $n), map(3, $n), "\n", pass(z: $n), pass(3, $n), pass(...kx($n)), "\n";
$pass = function (int|string ...$r) { return fv("p", ...$r) . V::s("q", ...array_filter($r, 'is_int')); };
echo $pass(...kx($n)), $pass(...mk($n, 3, 1));"#,
        r#"["none",1,2] [3,"none",2] [3,1,2]
[{"k":1,"u":3,"v":2},[1,2,3]] [{"0":3,"1":1,"k":1},[1,1,3]]
[{"x":"X!","y":"1!"},{"y":1},{"x":"X","y":1,"0":9},{"y":1,"x":"X"},"X",{"y":1}] [["3!","1!"],[1],[3,1,9],[1,3],3,[1]]
["p",{"z":1}]1 {"0":1,"z":1} ["p",[3,1]]2 [2,3,1] ["p",{"x":"X","y":2}]2 {"0":2,"x":"X","y":2}
["p",{"x":"X","y":2}]2 ["q",{"y":2}] ["p",[3,1]]2 ["q",[3,1]] "#,
    );
}

/// Methods, static methods and constructors, `new static` included, bind the same way.
#[test]
fn test_runtime_array_unpacks_into_variadic_methods() {
    assert_variadic_unpack_calls(
        r#"echo $v->v(...mk($n, 1)), $v->v(...mk($n, 1, 2, "x")), $v?->v(...mk($n, 1, 2)), V::s(...mk($n, 1, "2")), "\n";
$k = new V(...mk($n, 5, "6")); echo $k->r; echo V::of(mk($n, 5, "6"))->r, V::of(mk($n))->r;
$c = "V"; $k = new $c(...mk($n, 5, "6")); echo $k->r, "\n";
echo im(new A1, mk($n, "1", 2)), im(new A2, mk($n, "1", 2));
try { im(new A1, mk($n, 1, "x")); } catch (TypeError $e) { echo " ", msg($e); }"#,
        r#"[1,[]] [1,["2","x"]] [1,["2"]] [1,[2]]
["5",[6]] ["5",[6]] ["z",[]] ["5",[6]]
A[1,2]B["1",2] TypeError: A1::m(): Argument #2 must be of type int, string given
"#,
    );
}

/// Closures and callables of every spelling bind the same way.
#[test]
fn test_runtime_array_unpacks_into_variadic_callables() {
    assert_variadic_unpack_calls(
        r#"$f = function ($a, int ...$r) use ($n) { return json_encode([$a, $r, $n]) . " "; }; echo $f(...mk($n, 1, "2"));
$f = fn(int ...$r) => json_encode($r) . " "; echo $f(...mk($n, "1", 2)), "\n";
$f = $v->v(...); echo $f(...mk($n, 1, 2)); $f = V::s(...); echo $f(...mk($n, 1, "2")); $f = fi(...); echo $f(...mk($n, 1, "2")), "\n";
$f = "fv"; echo $f(...mk($n, 1, 2)); $f = "V::s"; echo $f(...mk($n, 1, 2)); $f = [$v, "v"]; echo $f(...mk($n, 1, "2"));"#,
        r#"[1,[2],1] [1,2]
[1,["2"]] [1,[2]] ["1",[2],2]
[1,[2]]1 [1,[2]] [1,["2"]] "#,
    );
}

/// Too few, mistyped and repeated arguments throw PHP's errors for a variadic callee.
#[test]
fn test_runtime_unpack_errors_match_php_for_variadics() {
    assert_variadic_unpack_calls(
        r#"foreach ([fn() => fv(...mk($n)), fn() => fs("a", ...mk($n, "b", [1])), fn() => fv(1, ...kv($n)), fn() => V::s(...mk($n, 1, 2, "x"))] as $call) {
    try { echo $call(); } catch (Error $e) { echo msg($e); }
}"#,
        r#"ArgumentCountError: Too few arguments to function fv(), 0 passed
TypeError: fs(): Argument #3 must be of type string, array given
Error: Named parameter $a overwrites previous argument
TypeError: V::s(): Argument #3 must be of type int, string given
"#,
    );
}

/// An interface call binds a run-time unpack for implementations that store the same variadic
/// differently: one counts its arguments, one accepts a wider type. Reading an enum case keeps
/// its singleton allocated at exit, so only the class implementations assert a clean heap.
#[test]
fn test_runtime_unpack_reaches_variadic_interface_implementations() {
    let declarations = r#"<?php
interface T { public function f(int $x, int ...$rest): int; }
enum Counting implements T {
    case A;
    public function f(int $x = 1, int ...$rest): int {
        echo func_num_args(), json_encode($rest);
        foreach ($rest as $item) { $x += $item; }
        return $x;
    }
}
class Plain implements T { public function f(int $x, int ...$rest): int { echo json_encode($rest), count($rest); return $x; } }
class Wide implements T { public function f(int $x, int|string ...$rest): int { echo json_encode($rest), func_num_args(); return $x; } }
function unpack_into(T $value, array $args): int { return $value->f(...$args); }
function direct(T $value, int $n): int { return $value->f(4, $n, 6); }
function all(T $o, int $n) { echo unpack_into($o, [1, 2, 'extra' => 3]), "|", unpack_into($o, [1]), "|", unpack_into($o, [1, 2, 3]), "|", direct($o, $n), "\n"; }
"#;
    let counted = compile_and_run(&format!("{declarations}all(Counting::A, $argc);"));
    assert_eq!(counted, r#"2{"0":2,"extra":3}6|1[]1|3[2,3]6|3[1,6]11
"#);
    let out = compile_and_run_with_heap_debug(&format!(
        "{declarations}all(new Plain, $argc); all(new Wide, $argc);"
    ));
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"{"0":2,"extra":3}21|[]01|[2,3]21|[1,6]24
{"0":2,"extra":3}21|[]11|[2,3]31|[1,6]34
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An invalid `callable` in the unpacked array is refused at its own turn, before a later
/// `Stringable` is converted, with and without a variadic.
#[test]
fn test_runtime_unpack_checks_callable_parameters_in_order() {
    let source = r#"<?php
class S { public function __toString(): string { echo "[ts]"; return "s"; } }
function f(callable $cb, ?string ...$r) { return json_encode($r); }
function h(callable $cb, string $s) { return $s . $cb("abc"); }
function o(?callable $cb, int ...$r) { return ($cb ? $cb("abc") : "nil") . json_encode($r); }
class M { public function m(callable $cb, string ...$r) { return $cb("ab") . json_encode($r); } }
function t(callable $go) { try { echo $go(), "\n"; } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; } }
function len(string $s) { return strlen($s); }
function a(int $n, ...$v): array { return $n > 0 ? $v : ["zz"]; }
$n = $argc; $o = new M;
t(fn() => f(...a($n, "nope", new S))); t(fn() => f(...a($n, "len", new S)));
t(fn() => h(...a($n, "nope", new S))); t(fn() => h(...a($n, "len", new S)));
t(fn() => o(...a($n, null, 1, "2"))); t(fn() => o(...a($n, "len", 3)));
t(fn() => $o->m(...a($n, "nope", new S))); t(fn() => $o->m(...a($n, "len", 5)));
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"f(): Argument #1 ($cb) must be of type callable, string given
[ts]["s"]
h(): Argument #1 ($cb) must be of type callable, string given
[ts]s3
nil[1,2]
3[3]
M::m(): Argument #1 ($cb) must be of type callable, string given
2["5"]
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Each unpacked array is bound before the next argument is evaluated, so a duplicate or unknown
/// name throws without running it.
#[test]
fn test_runtime_unpack_binds_each_argument_before_the_next_is_evaluated() {
    let source = r#"<?php
function mk(string $m, int $n, array $v): array { echo $m; return $n > 0 ? $v : []; }
function L($v = 9) { echo "L"; return $v; }
function f($a, ...$r) { return json_encode([$a, $r]); }
function g($a, $b = 1, $c = 2) { return json_encode([$a, $b, $c]); }
class K { function __construct(...$r) { echo json_encode($r); } function m($a, ...$r) { return json_encode([$a, $r]); } }
$n = $argc; $k = "K"; $o = new K;
try { echo f(...mk("a", $n, ["a" => 1]), ...mk("b", $n, ["a" => 2]), z: L()); } catch (Error $e) { echo "|", $e->getMessage(), "\n"; }
try { echo g(...mk("a", $n, ["a" => 1]), ...mk("b", $n, ["a" => 2]), c: L()); } catch (Error $e) { echo "|", $e->getMessage(), "\n"; }
try { echo g(...mk("a", $n, ["q" => 1]), c: L()); } catch (Error $e) { echo "|", $e->getMessage(), "\n"; }
try { new $k(...mk("a", $n, ["s" => 1]), ...mk("b", $n, ["s" => 2]), z: L()); } catch (Error $e) { echo "|", $e->getMessage(), "\n"; }
echo f(...mk("a", $n, [1, 2]), ...mk("b", $n, [3]), z: L()), g(...mk("a", $n, [1]), c: L(str_repeat("x", $n))), f(L(4), ...mk("a", $n, ["q" => str_repeat("y", $n)]), z: L()), "\n";
$x = "old"; echo f($x, ...mk("a", $n, [$x = str_repeat("n", $n)]), z: $x), "\n";
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"[]ab|Named parameter $a overwrites previous argument
ab|Named parameter $a overwrites previous argument
a|Unknown named parameter $q
ab|Named parameter $s overwrites previous argument
abL[1,{"0":2,"1":3,"z":9}]aL[1,1,"x"]LaL[4,{"q":"y","z":9}]
a["old",{"0":"n","z":"n"}]
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A throw while a later unpack is evaluated releases the arguments bound before it from the
/// first one on, as PHP does, in functions, builtins and static methods.
#[test]
fn test_throw_during_unpack_releases_bound_arguments_in_order() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class D { function __construct(public string $n) {} function __destruct() { echo $this->n, " "; } }
class M { static function s($a, $b = 1, $c = 2) {} }
function boom(): array { throw new RuntimeException("x"); }
function two(string $p): array { return [new D($p . "1"), new D($p . "2")]; }
function u($a, $b, ...$rest) {}
$calls = [
    fn() => mb_strlen(...two("a"), ...boom()),
    fn() => u(...two("b"), ...boom()),
    fn() => u(new D("c"), ...two("d"), ...boom()),
    fn() => M::s(...two("e"), ...boom()),
];
foreach ($calls as $call) {
    try { $call(); } catch (RuntimeException $e) { unset($e); echo "caught\n"; }
}
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "a1 a2 caught\nb1 b2 caught\nc d1 d2 caught\ne1 e2 caught\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
