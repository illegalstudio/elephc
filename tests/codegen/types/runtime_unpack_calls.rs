//! Purpose:
//! End-to-end coverage for unpacking an array whose keys are known only at run time
//! (`$o->m(1, ...arr())` with `arr(): array`) into methods, constructors, closures and functions.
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
fn assert_unpack_calls(body: &str, expected: &str) {
    let source = format!(
        "{DECLARATIONS}function go(int $n) {{ $o = new K;\n{body}\n}}\ngo($argc);\n"
    );
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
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
