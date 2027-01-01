//! Purpose:
//! End-to-end tests for argument unpacking of a source known only at run time: builtin
//! variadics, builtin defaults and arity messages, typed user variadics (values and unpacked
//! names) and `Traversable`s.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_runtime_spread_binding_`.
//!
//! Key details:
//! - Every source is built from `$argc` or a declared `array` parameter, so no unpack is
//!   expanded at compile time; the cases only compare stdout, so they run as one bundle.
//! - Expected output is PHP 8.5's; `TypeError` messages are cut before their `called in` path.

use crate::support::*;

/// Run-time unpacks bind as PHP does: each value reaches a builtin variadic on its own (#2806),
/// a boxed `array` fills a typed variadic with checked values (#2571), a builtin binds its
/// defaults and reports php-src's arity wording (#2892), a `Traversable` unpacks in argument
/// order (#2827), and a user function ignores surplus positional values.
#[test]
fn test_runtime_spread_binding_bundle() {
    assert_bundle(&[
        BundleCase {
            name: "builtin_variadic_unpack",
            source: r#"<?php
$rsb_mixed = $argc > 0 ? [1, "x"] : [];
$rsb_fmt = $argc > 0 ? ["%s-%s|", "a", 2] : [];
var_dump(...$rsb_mixed);
var_dump(0, ...$rsb_mixed);
printf("%s %s\n", ...$rsb_mixed);
printf(...$rsb_fmt);
echo sprintf(...$rsb_fmt), "\n";
echo sprintf("[%s]", ...$rsb_mixed), "\n";
function rsb_dump_boxed(array $values) { var_dump(...$values); printf("%d/%d\n", ...$values); }
rsb_dump_boxed([3, 4]);
"#,
            expected: "int(1)\nstring(1) \"x\"\nint(0)\nint(1)\nstring(1) \"x\"\n1 x\na-2|a-2|\n[1]\nint(3)\nint(4)\n3/4\n",
        },
        BundleCase {
            name: "boxed_array_into_typed_variadic",
            source: r#"<?php
function rsb_listed(int ...$values) { echo count($values), ":", implode(",", $values), "\n"; }
function rsb_floats(float ...$values) { var_dump($values); }
function rsb_strings(string $head, string ...$tail) { echo $head, "|", implode("+", $tail), "\n"; }
function rsb_forward(array $a) { rsb_listed(...$a); rsb_floats(...$a); rsb_strings(...$a); }
rsb_forward([2, 4]);
rsb_forward(["7", 8, "9"]);
function rsb_typed_refusal(array $a) {
    try { rsb_listed(...$a); } catch (\TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
}
rsb_typed_refusal([1, 2, "abc"]);
rsb_typed_refusal([null]);
"#,
            expected: "2:2,4\narray(2) {\n  [0]=>\n  float(2)\n  [1]=>\n  float(4)\n}\n2|4\n3:7,8,9\narray(3) {\n  [0]=>\n  float(7)\n  [1]=>\n  float(8)\n  [2]=>\n  float(9)\n}\n7|8+9\nrsb_listed(): Argument #3 must be of type int, string given\nrsb_listed(): Argument #1 must be of type int, null given\n",
        },
        BundleCase {
            name: "builtin_defaults_and_arity",
            source: r#"<?php
function rsb_pad(mixed $args) { var_dump(str_pad(...$args)); }
rsb_pad(["a", 3]);
rsb_pad(["b", 4, "-", STR_PAD_LEFT]);
$rsb_none = $argc > 5 ? ["x"] : [];
$rsb_four = $argc > 0 ? ["a", "b", "c", "d"] : [];
$rsb_five = $argc > 0 ? ["a", 3, " ", 0, 9] : [];
$rsb_keyed_args = $argc > 0 ? ["k" => 1] : [];
$rsb_named = $argc > 0 ? ["length" => 3] : [];
foreach ([
    fn () => str_pad(...$rsb_none),
    fn () => strlen(...$rsb_four),
    fn () => str_pad(...$rsb_five),
    fn () => str_pad(...$rsb_named),
    fn () => var_dump(...$rsb_none),
    fn () => sprintf("%s", ...$rsb_keyed_args),
] as $rsb_call) {
    try { $rsb_call(); } catch (\ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
}
"#,
            expected: "string(3) \"a  \"\nstring(4) \"---b\"\nstr_pad() expects at least 2 arguments, 0 given\nstrlen() expects exactly 1 argument, 4 given\nstr_pad() expects at most 4 arguments, 5 given\nstr_pad(): Argument #1 ($string) not passed\nvar_dump() expects at least 1 argument, 0 given\nsprintf() does not accept unknown named parameters\n",
        },
        BundleCase {
            name: "traversable_unpack",
            source: r#"<?php
function rsb_gen() { echo "gen body\n"; yield 1; yield 2; }
function rsb_side() { echo "side\n"; return [9]; }
function rsb_all(int ...$a) { echo "all ", implode(",", $a), "\n"; }
function rsb_pair($x, $y = 5) { echo "pair $x $y\n"; }
function rsb_ints(int ...$n) { echo "ints ", array_sum($n), "\n"; }
function rsb_keyed() { yield 'y' => 2; yield 'x' => 1; }
rsb_all(...rsb_gen());
rsb_all(...new ArrayIterator([3, 4]));
rsb_all(...rsb_gen(), ...rsb_side());
rsb_pair(...rsb_gen());
rsb_ints(...new ArrayIterator(["7", 8]));
rsb_pair(...rsb_keyed());
class RsbBase {}
class RsbIter extends RsbBase implements IteratorAggregate {
    public function getIterator(): Iterator { return new ArrayIterator([5, 6]); }
}
function rsb_pick(int $n): RsbBase { return $n > 5 ? new RsbBase() : new RsbIter(); }
function rsb_none() { return; yield; }
try { rsb_pair(...rsb_none()); } catch (\ArgumentCountError $e) {
    $m = $e->getMessage(); echo explode(" passed", $m)[0], "|", substr($m, -20), "\n";
}
rsb_all(...rsb_pick($argc));
try { rsb_all(...rsb_pick($argc + 9)); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
            expected: "gen body\nall 1,2\nall 3,4\ngen body\nside\nall 1,2,9\ngen body\npair 1 2\nints 15\npair 1 2\nToo few arguments to function rsb_pair(), 0| at least 1 expected\nall 5,6\nOnly arrays and Traversables can be unpacked, RsbBase given\n",
        },
        BundleCase {
            name: "user_function_ignores_surplus",
            source: r#"<?php
function rsb_one($a) { echo "one $a\n"; }
function rsb_surplus(array $a) { rsb_one(...$a); }
rsb_surplus([1, 2, 3]);
"#,
            expected: "one 1\n",
        },
        BundleCase {
            name: "scalar_variadic_conversions",
            source: r#"<?php
class RsbName { public function __toString(): string { return "named"; } }
function rsb_bools(bool ...$v) { var_dump($v); }
function rsb_texts(string ...$v) { echo implode("/", $v), "\n"; }
function rsb_scalar_fw(array $a) { rsb_bools(...$a); rsb_texts(...$a); }
rsb_scalar_fw([1, 0, "x"]);
function rsb_text_fw(array $a) { rsb_texts(...$a); }
rsb_text_fw([new RsbName(), 2.5]);
"#,
            expected: "array(3) {\n  [0]=>\n  bool(true)\n  [1]=>\n  bool(false)\n  [2]=>\n  bool(true)\n}\n1/0/x\nnamed/2.5\n",
        },
        BundleCase {
            name: "skipped_parameters_take_defaults",
            source: r#"<?php
$rr_pad = $argc > 0 ? ['string' => 'a', 'length' => 5, 'pad_type' => STR_PAD_LEFT] : [];
var_dump(str_pad(...$rr_pad));
function rr_defaults($a = 1, $b = 2) { echo "defaults $a $b\n"; }
function rr_keyed_b() { yield 'b' => 5; }
rr_defaults(...rr_keyed_b());
"#,
            expected: "string(5) \"    a\"\ndefaults 1 5\n",
        },
        BundleCase {
            name: "builtin_variadic_named_keys",
            source: r#"<?php
$rr_v = $argc > 0 ? ['value' => 1] : [];
var_dump(...$rr_v);
$rr_vf = $argc > 0 ? ['value' => 1] : [];
$rr_two = $argc > 0 ? [2] : [];
var_dump(...$rr_vf, ...$rr_two);
$rr_f = $argc > 0 ? ['format' => "<%s>\n"] : [];
$rr_seven = $argc > 0 ? [7] : [];
printf(...$rr_f, ...$rr_seven);
echo sprintf(...$rr_f, ...$rr_seven);
$rr_cases = [
    fn () => var_dump(...($argc > 0 ? ['x' => 1, 0 => 2] : [])),
    fn () => var_dump(1, ...($argc > 0 ? ['value' => 2] : [])),
    fn () => var_dump(...($argc > 0 ? ['value' => 1] : []), ...($argc > 0 ? ['value' => 2] : [])),
    fn () => var_dump(...($argc > 0 ? ['x' => 1] : []), ...($argc > 0 ? ['x' => 2] : [])),
    fn () => var_dump(...($argc > 0 ? ['x' => 1] : []), ...($argc > 0 ? [2] : [])),
    fn () => var_dump(...($argc > 0 ? ['x' => 1] : [])),
    fn () => sprintf("%s", ...($argc > 0 ? ['format' => 1] : [])),
    fn () => sprintf(...($argc > 0 ? [[1]] : [])),
];
foreach ($rr_cases as $rr_case) {
    try { $rr_case(); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
"#,
            expected: "int(1)\nint(1)\nint(2)\n<7>\n<7>\nError: Cannot use positional argument after named argument during unpacking\nError: Named parameter $value overwrites previous argument\nError: Named parameter $value overwrites previous argument\nError: Named parameter $x overwrites previous argument\nArgumentCountError: var_dump() does not accept unknown named parameters\nArgumentCountError: var_dump() expects at least 1 argument, 0 given\nError: Named parameter $format overwrites previous argument\nTypeError: sprintf(): Argument #1 ($format) must be of type string, array given\n",
        },
        BundleCase {
            name: "untyped_variadic_keeps_runtime_keys",
            source: r#"<?php
function rr_untyped(...$xs) { var_dump($xs); }
function rr_fw(array $a) { rr_untyped(...$a); }
rr_fw(['k' => 1, 'j' => 2]);
rr_fw([3, 4]);
"#,
            expected: "array(2) {\n  [\"k\"]=>\n  int(1)\n  [\"j\"]=>\n  int(2)\n}\narray(2) {\n  [0]=>\n  int(3)\n  [1]=>\n  int(4)\n}\n",
        },
        BundleCase {
            name: "overridden_and_bound_variadics_keep_their_path",
            source: r#"<?php
class RrA { public function m(int ...$x) { echo "A ", implode(",", $x), "\n"; } }
class RrB extends RrA { public function m(mixed ...$x) { echo "B ", implode(",", $x), "\n"; } }
function rr_call(RrA $o, array $a) { $o->m(...$a); }
rr_call($argc > 0 ? new RrB() : new RrA(), ["z", 1]);
class RrC { public function n(int ...$x) { echo "C ", implode(",", $x), "\n"; } }
$rr_bound = (new RrC())->n(...);
function rr_bound_fw(callable $f, array $a) { $f(...$a); }
rr_bound_fw($rr_bound, [1, "2"]);
"#,
            expected: "B z,1\nC 1,2\n",
        },
        BundleCase {
            name: "traversable_on_other_call_surfaces",
            source: r#"<?php
class RrPoint { public function __construct(public $x = 0, public $y = 0) {} }
function rr_pts() { yield 3; yield 4; }
$rr_class = "RrPoint";
$rr_p = new $rr_class(...rr_pts());
echo $rr_p->x, $rr_p->y, "\n";
$rr_sum = fn($x, $y) => $x + $y;
echo $rr_sum(...rr_pts()), "\n";
function rr_apply(callable $f) { echo $f(...rr_pts()), "\n"; }
rr_apply(fn($x, $y) => $x * $y);
$rr_list = [0];
array_push($rr_list, ...rr_pts());
echo implode(",", $rr_list), "\n";
"#,
            expected: "34\n7\n12\n0,3,4\n",
        },
        BundleCase {
            name: "non_array_sources_are_refused",
            source: r#"<?php
class RsPlain {}
function rs_take($a, $b) { echo $a + $b, "\n"; }
function rs_union(array|RsPlain $s) { rs_take(...$s); }
function rs_pair($x, $y) { echo "$x $y\n"; }
function rs_mixed(mixed $s) { rs_pair(...$s); }
rs_union([1, 2]);
function rs_untyped(array|RsPlain $s) { rs_any(...$s); }
function rs_any(...$a) { echo count($a), "\n"; }
try { rs_union(new RsPlain()); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
rs_mixed([3, 4]);
foreach ([new RsPlain(), 5, null, true, "s", 1.5] as $rs_bad) {
    try { rs_mixed($rs_bad); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
    try { var_dump(...$rs_bad); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
            expected: "3\nOnly arrays and Traversables can be unpacked, RsPlain given\n3 4\nOnly arrays and Traversables can be unpacked, RsPlain given\nOnly arrays and Traversables can be unpacked, RsPlain given\nOnly arrays and Traversables can be unpacked, int given\nOnly arrays and Traversables can be unpacked, int given\nOnly arrays and Traversables can be unpacked, null given\nOnly arrays and Traversables can be unpacked, null given\nOnly arrays and Traversables can be unpacked, true given\nOnly arrays and Traversables can be unpacked, true given\nOnly arrays and Traversables can be unpacked, string given\nOnly arrays and Traversables can be unpacked, string given\nOnly arrays and Traversables can be unpacked, float given\nOnly arrays and Traversables can be unpacked, float given\n",
        },
        BundleCase {
            name: "list_of_another_type_into_typed_variadic",
            source: r#"<?php
function rl_ints(int ...$x) { echo json_encode($x), "\n"; }
function rl_texts(string $p, string ...$x) { echo json_encode([$p, $x]), "\n"; }
$rl_digits = $argc > 0 ? ["1", "2"] : [];
$rl_mixed = $argc > 0 ? [1, "2", 3.0] : [];
rl_ints(...$rl_digits);
rl_ints(0, ...$rl_mixed);
rl_texts("p", ...$rl_mixed);
"#,
            expected: "[1,2]\n[0,1,2,3]\n[\"p\",[\"1\",\"2\",\"3\"]]\n",
        },
        BundleCase {
            name: "builtin_errors_inside_a_user_call",
            source: r#"<?php
function rn_outer($v) { return $v; }
function rn_call(array $a) {
    try { echo rn_outer(str_pad(...$a)), "|\n"; } catch (\ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
}
rn_call(["a", 3]);
rn_call(["a"]);
rn_call(["length" => 3]);
"#,
            expected: "a  |\nstr_pad() expects at least 2 arguments, 1 given\nstr_pad(): Argument #1 ($string) not passed\n",
        },
        BundleCase {
            name: "throw_releases_arguments_in_order",
            source: r#"<?php
class RoDrop { public function __construct(public string $n) {} public function __destruct() { echo "drop ", $this->n, "\n"; } }
function ro_take($a, $b) { echo "never\n"; }
function ro_fail(): mixed { throw new Exception("stop"); }
try { ro_take(...[new RoDrop("a"), new RoDrop("b"), new RoDrop("c")], ...ro_fail()); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; }
function ro_mixed(mixed $m) { try { ro_take(...$m, ...ro_fail()); } catch (Exception $e) { echo "caught\n"; } }
ro_mixed([new RoDrop("x"), new RoDrop("y")]);
echo "end\n";
"#,
            expected: "drop a\ndrop b\ndrop c\ncaught stop\ncaught\ndrop x\ndrop y\nend\n",
        },
    ]);
}

/// A `Traversable` unpacked into a builtin whose lowering cannot iterate it (`str_replace()` takes
/// typed array operands) is refused at compile time instead of reaching the backend as one operand.
#[test]
fn test_runtime_spread_binding_builtin_traversable_is_refused() {
    let error = compile_cli_file_with_flags_expect_failure(
        r#"<?php function rsb_values() { yield "a"; yield "b"; yield "cab"; } echo str_replace(...rsb_values());"#,
        &[],
    );
    assert!(
        error.contains("Unpacking a Traversable into this call is not supported yet"),
        "unexpected diagnostic: {error}",
    );
}

/// Under `strict_types=1` a run-time unpack into a typed variadic accepts only the declared
/// type, and the refusal names the value's argument number (#2571's binder path).
#[test]
fn test_runtime_spread_binding_strict_typed_variadic() {
    let out = compile_and_run(r#"<?php
declare(strict_types=1);
function rsb_strict(int ...$v) { echo implode(",", $v), "\n"; }
function rsb_strict_fw(array $a) {
    try { rsb_strict(...$a); } catch (\TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
}
rsb_strict_fw([1, 2]);
rsb_strict_fw([1, "2"]);
rsb_strict_fw([3, 4.0]);
"#);
    assert_eq!(out, "1,2\nrsb_strict(): Argument #2 must be of type int, string given\nrsb_strict(): Argument #2 must be of type int, float given\n");
}

/// A `Traversable` and a keyed run-time array fill the variadic of every callee kind: PHP puts
/// the positional values first, then the names, and refuses a repeated name.
#[test]
fn test_runtime_spread_binding_variadic_callees() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function rv_pairs(array $a) { foreach ($a as $k => $v) { yield $k => $v; } }
function rv_any($p, ...$x) { echo json_encode([$p, $x]), "\n"; }
class RvBox {
    public function __construct(string $p, int ...$x) { echo json_encode([$p, $x]), "\n"; }
    public function any(...$x) { echo json_encode($x), "\n"; }
    public function ints(int ...$x) { echo json_encode($x), "\n"; }
    public static function texts(string $p, string ...$x) { echo json_encode([$p, $x]), "\n"; }
}
function rv_all(array $a) {
    foreach ([
        fn () => rv_any(...$a),
        fn () => rv_any(...rv_pairs($a)),
        fn () => (function ($p, ...$x) { echo json_encode([$p, $x]), "\n"; })(...$a),
        fn () => (function ($p, ...$x) { echo json_encode([$p, $x]), "\n"; })(...rv_pairs($a)),
        fn () => new RvBox(...$a),
        fn () => (new RvBox("m"))->any(...rv_pairs($a)),
        fn () => (new RvBox("m"))->ints(...$a),
        fn () => RvBox::texts(...rv_pairs($a)),
        fn () => rv_any(...$a, ...rv_pairs([8])),
        fn () => rv_any(...$a, ...$a),
    ] as $call) {
        try { $call(); } catch (\Throwable $e) {
            echo get_class($e), ": ", explode(" in ", $e->getMessage())[0], "\n";
        }
    }
}
rv_all([1, "2"]);
rv_all(["a", "k" => 3]);
rv_all([]);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[1,[\"2\"]]\n\
         [1,[\"2\"]]\n\
         [1,[\"2\"]]\n\
         [1,[\"2\"]]\n\
         [\"1\",[2]]\n\
         [\"m\",[]]\n\
         [1,\"2\"]\n\
         [\"m\",[]]\n\
         [1,2]\n\
         [\"1\",[\"2\"]]\n\
         [1,[\"2\",8]]\n\
         [1,[\"2\",1,\"2\"]]\n\
         [\"a\",{\"k\":3}]\n\
         [\"a\",{\"k\":3}]\n\
         [\"a\",{\"k\":3}]\n\
         [\"a\",{\"k\":3}]\n\
         [\"a\",{\"k\":3}]\n\
         [\"m\",[]]\n\
         {\"0\":\"a\",\"k\":3}\n\
         [\"m\",[]]\n\
         TypeError: RvBox::ints(): Argument #1 must be of type int, string given, called\n\
         [\"a\",{\"k\":\"3\"}]\n\
         [\"a\",{\"0\":8,\"k\":3}]\n\
         Error: Named parameter $k overwrites previous argument\n\
         ArgumentCountError: Too few arguments to function rv_any(), 0 passed\n\
         ArgumentCountError: Too few arguments to function rv_any(), 0 passed\n\
         ArgumentCountError: Too few arguments to function {closure:{closure:rv_all():14}:14}(), 0 passed\n\
         ArgumentCountError: Too few arguments to function {closure:{closure:rv_all():15}:15}(), 0 passed\n\
         ArgumentCountError: Too few arguments to function RvBox::__construct(), 0 passed\n\
         [\"m\",[]]\n\
         []\n\
         [\"m\",[]]\n\
         []\n\
         ArgumentCountError: Too few arguments to function RvBox::texts(), 0 passed\n\
         [8,[]]\n\
         ArgumentCountError: Too few arguments to function rv_any(), 0 passed\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// PHP checks a declared scalar tail after every argument was evaluated and after the fixed
/// parameters, positional values before names, and reports a refused name under the first
/// argument number after the positional values.
#[test]
fn test_runtime_spread_binding_checks_the_tail_last() {
    let out = compile_and_run(r#"<?php
function rt_say(string $s): array { echo "<$s>"; return [9]; }
function rt_tail(int $p, int ...$x) { echo array_sum($x), "\n"; }
function rt_call(array $a) {
    try { rt_tail(...$a, ...rt_say("later")); }
    catch (\TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
}
rt_call([1, 2]);
rt_call([1, "x"]);
rt_call(["y", "x"]);
rt_call([1, 2, "k" => "z"]);
rt_call([1, "k" => 5]);
"#);
    assert_eq!(out, "<later>11\n\
         <later>rt_tail(): Argument #2 must be of type int, string given\n\
         <later>rt_tail(): Argument #1 ($p) must be of type int, string given\n\
         <later>rt_tail(): Argument #4 must be of type int, string given\n\
         <later>14\n");
}

/// A binding error thrown by the run-time binder into a variadic builtin (an unknown name, a positional value
/// after a named one) releases every argument it already holds, including a positional one.
#[test]
fn test_runtime_spread_binding_builtin_errors_release_arguments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class RsbHeld { public $v = [1, 2]; }
$rsb_keyed = $argc > 0 ? ['x' => new RsbHeld()] : [];
$rsb_list = $argc > 0 ? [new RsbHeld(), 'k' => new RsbHeld(), 3] : [];
for ($i = 0; $i < 50; $i++) {
    try { var_dump(...$rsb_keyed); } catch (\Throwable $e) {}
    try { var_dump(new RsbHeld(), ...$rsb_keyed); } catch (\Throwable $e) {}
    try { printf(...$rsb_list); } catch (\Throwable $e) {}
    try { echo sprintf("%s", ...$rsb_keyed); } catch (\Throwable $e) {}
}
echo "done\n";
"#,
    );
    assert!(out.stdout.contains("done"), "stdout: {}", out.stdout);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Under `strict_types=1` an unpacked `$format` must be a string: the `TypeError` names
/// `printf`/`sprintf`, not the `vprintf`/`vsprintf` the call becomes.
#[test]
fn test_runtime_spread_binding_strict_format_is_checked() {
    let out = compile_and_run(r#"<?php
declare(strict_types=1);
$rs_args = $argc > 0 ? [5, 1] : [];
try { printf(...$rs_args); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
$rs_null = $argc > 0 ? [null] : [];
try { echo sprintf(...$rs_null); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
$rs_ok = $argc > 0 ? ["<%s>\n", 1] : [];
printf(...$rs_ok);
"#);
    assert_eq!(out, "printf(): Argument #1 ($format) must be of type string, int given\nsprintf(): Argument #1 ($format) must be of type string, null given\n<1>\n");
}

/// In coercive mode an unpacked `$format` binds as an internal `string` parameter: `null` is
/// deprecated under the called function's name, a `Stringable` and an int convert, and a
/// non-`Stringable` object is refused.
#[test]
fn test_runtime_spread_binding_coercive_format_is_checked() {
    let out = compile_and_run(r#"<?php
set_error_handler(function (int $no, string $str) { echo "Caught ($no): $str
"; return true; });
class RsName { public function __toString(): string { return "<%s>"; } }
$rs_null = $argc > 0 ? [null, 1] : [];
printf(...$rs_null);
echo "|\n";
$rs_obj = $argc > 0 ? [new RsName(), 2] : [];
echo sprintf(...$rs_obj), "\n";
$rs_int = $argc > 0 ? [42] : [];
echo sprintf(...$rs_int), "\n";
$rs_bad = $argc > 0 ? [new ArrayObject([])] : [];
try { printf(...$rs_bad); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
"#);
    assert_eq!(out, "Caught (8192): printf(): Passing null to parameter #1 ($format) of type string is deprecated\n|\n<2>\n42\nprintf(): Argument #1 ($format) must be of type string, ArrayObject given\n");
}

/// A refused value of a checked int variadic does not publish the converted int as a call
/// operand owner, so unwinding never releases a raw int that falls in the heap window.
#[test]
fn test_runtime_spread_binding_checked_scalar_tail_unwinds_cleanly() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function rs_ints(int ...$v) { echo array_sum($v), "\n"; }
function rs_fw(array $a) { rs_ints(...$a); }
for ($i = 0; $i < 20; $i++) {
    try { rs_fw([5000000, "abc"]); } catch (\TypeError $e) { if ($i === 0) echo explode(", called", $e->getMessage())[0], "\n"; }
}
rs_fw([5000000, "7"]);
"#);
    assert_eq!(out.stdout, "rs_ints(): Argument #2 must be of type int, string given\n5000007\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A string key known only at run time reaches the variadic of every kind of callee: the body
/// iterates, indexes, counts, copies, returns and passes on the collector as PHP does, and each
/// value is converted to the declared scalar.
#[test]
fn test_runtime_spread_binding_unpacked_names_bundle() {
    assert_bundle(&[
        BundleCase {
            name: "names_in_function_bodies",
            source: r#"<?php
function rsn_int(int ...$x) {
    foreach ($x as $k => $v) echo $k, "=", $v, ",";
    echo count($x), "|", $x["a"] ?? "none", "|", isset($x["b"]) ? "b" : "-", "\n";
    $copy = $x;
    $copy["n"] = 9;
    unset($copy["a"]);
    echo json_encode([$x, $copy, array_slice($x, 0, 1), array_map(fn($v) => $v + 1, $x)]), "\n";
}
function rsn_ret(int ...$x): array { return $x; }
function rsn_float(float ...$x) { foreach ($x as $k => $v) { echo $k, ":"; var_dump($v); } }
function rsn_string(string ...$x) { foreach ($x as $k => $v) { echo $k, ":"; var_dump($v); } }
function rsn_bool(bool ...$x) { foreach ($x as $k => $v) { echo $k, ":"; var_dump($v); } }
function rsn_array(array ...$x) { foreach ($x as $k => $v) echo $k, "=", count($v), ","; echo "\n"; }
function rsn_functions(array $a) {
    rsn_int(...$a);
    rsn_int(7, ...$a);
    foreach (rsn_ret(...$a) as $k => $v) echo $k, "=", $v, ",";
    echo count(rsn_ret(...$a)), "\n";
    rsn_float(...$a);
    rsn_float(1, 2.5);
    rsn_string(...$a);
    rsn_bool(...$a);
    rsn_array(...["p" => $a], ...["q" => []]);
}
rsn_functions(["a" => 12, "b" => "13"]);
rsn_functions([4, 5]);
rsn_functions([1, "a" => 2]);
rsn_functions([]);
"#,
            expected: "a=12,b=13,2|12|b\n\
[{\"a\":12,\"b\":13},{\"b\":13,\"n\":9},{\"a\":12},{\"a\":13,\"b\":14}]\n\
0=7,a=12,b=13,3|12|b\n\
[{\"0\":7,\"a\":12,\"b\":13},{\"0\":7,\"b\":13,\"n\":9},[7],{\"0\":8,\"a\":13,\"b\":14}]\n\
a=12,b=13,2\n\
a:float(12)\n\
b:float(13)\n\
0:float(1)\n\
1:float(2.5)\n\
a:string(2) \"12\"\n\
b:string(2) \"13\"\n\
a:bool(true)\n\
b:bool(true)\n\
p=2,q=0,\n\
0=4,1=5,2|none|-\n\
[[4,5],{\"0\":4,\"1\":5,\"n\":9},[4],[5,6]]\n\
0=7,1=4,2=5,3|none|-\n\
[[7,4,5],{\"0\":7,\"1\":4,\"2\":5,\"n\":9},[7],[8,5,6]]\n\
0=4,1=5,2\n\
0:float(4)\n\
1:float(5)\n\
0:float(1)\n\
1:float(2.5)\n\
0:string(1) \"4\"\n\
1:string(1) \"5\"\n\
0:bool(true)\n\
1:bool(true)\n\
p=2,q=0,\n\
0=1,a=2,2|2|-\n\
[{\"0\":1,\"a\":2},{\"0\":1,\"n\":9},[1],{\"0\":2,\"a\":3}]\n\
0=7,1=1,a=2,3|2|-\n\
[{\"0\":7,\"1\":1,\"a\":2},{\"0\":7,\"1\":1,\"n\":9},[7],{\"0\":8,\"1\":2,\"a\":3}]\n\
0=1,a=2,2\n\
0:float(1)\n\
a:float(2)\n\
0:float(1)\n\
1:float(2.5)\n\
0:string(1) \"1\"\n\
a:string(1) \"2\"\n\
0:bool(true)\n\
a:bool(true)\n\
p=2,q=0,\n\
0|none|-\n\
[[],{\"n\":9},[],[]]\n\
0=7,1|none|-\n\
[[7],{\"0\":7,\"n\":9},[7],[8]]\n\
0\n\
0:float(1)\n\
1:float(2.5)\n\
p=0,q=0,\n",
        },
        BundleCase {
            name: "names_in_methods",
            source: r#"<?php
function rsn_show(array $x) { foreach ($x as $k => $v) echo $k, "=", $v, ","; echo count($x), "\n"; }
interface RsnShape { public function m(int ...$x); }
class RsnBase implements RsnShape {
    public array $kept;
    public function __construct(int ...$x) { $this->kept = $x; }
    public function m(int ...$x) { echo "base "; rsn_show($x); }
    public static function s(string ...$x) { echo "static "; rsn_show($x); }
    public function inherited(int ...$x) { echo "inherited "; rsn_show($x); }
}
class RsnChild extends RsnBase {
    public function m(int ...$x) { echo "child "; rsn_show($x); parent::m(...$x); }
}
function rsn_pick(int $i): RsnShape { return $i > 1 ? new RsnChild() : new RsnBase(); }
function rsn_methods(array $a) {
    rsn_show((new RsnChild(...$a))->kept);
    rsn_pick(1)->m(...$a);
    rsn_pick(2)->m(...$a);
    RsnBase::s(...$a);
    RsnChild::s(...$a);
    (new RsnChild())->inherited(...$a);
}
rsn_methods(["a" => 12, "b" => 13]);
rsn_methods([4, 5]);
"#,
            expected: "a=12,b=13,2\n\
base a=12,b=13,2\n\
child a=12,b=13,2\n\
base a=12,b=13,2\n\
static a=12,b=13,2\n\
static a=12,b=13,2\n\
inherited a=12,b=13,2\n\
0=4,1=5,2\n\
base 0=4,1=5,2\n\
child 0=4,1=5,2\n\
base 0=4,1=5,2\n\
static 0=4,1=5,2\n\
static 0=4,1=5,2\n\
inherited 0=4,1=5,2\n",
        },
        BundleCase {
            name: "names_in_overridable_methods",
            source: r#"<?php
class RsnFixed { public function g(int $n, int ...$x) { echo "f", $n; foreach ($x as $k => $v) echo " ", $k, "=", $v; echo "\n"; } }
class RsnOverride extends RsnFixed { public function g(int $n, int ...$x) { echo "o", $n, json_encode($x), "\n"; } }
function rsn_fixed(int $i): RsnFixed { return $i > 1 ? new RsnOverride() : new RsnFixed(); }
function rsn_override(array $a) {
    foreach ([1, 2] as $i) {
        try { rsn_fixed($i)->g(3, ...$a); } catch (Error $e) { echo get_class($e), " ", explode(", called", explode("(): ", $e->getMessage())[1] ?? $e->getMessage())[0], "\n"; }
    }
}
rsn_override(["a" => 4, "b" => "5"]);
rsn_override(["n" => 4]);
rsn_override([1, "bad"]);
rsn_override(["a" => "bad"]);
"#,
            expected: "f3 a=4 b=5\n\
o3{\"a\":4,\"b\":5}\n\
Error Named parameter $n overwrites previous argument\n\
Error Named parameter $n overwrites previous argument\n\
TypeError Argument #3 must be of type int, string given\n\
TypeError Argument #3 must be of type int, string given\n\
TypeError Argument #2 must be of type int, string given\n\
TypeError Argument #2 must be of type int, string given\n",
        },
        BundleCase {
            name: "names_through_other_calls",
            source: r#"<?php
function rsn_print(array $x) { foreach ($x as $k => $v) echo $k, "=", $v, ","; echo count($x), "\n"; }
function rsn_rec(int $n, int ...$x) { if ($n > 0) { rsn_rec($n - 1, ...$x); return; } rsn_print($x); }
function rsn_ping(int ...$x) { rsn_print($x); if (count($x) > 1) { array_pop($x); rsn_pong(...$x); } }
function rsn_pong(int ...$x) { rsn_ping(...$x); }
function rsn_gen(int ...$x) { foreach ($x as $k => $v) yield $k => $v * 2; }
function rsn_named(string $h = "d", int ...$x) { echo $h, " "; rsn_print($x); }
function rsn_by_string(int ...$x) { rsn_print($x); }
class RsnStatic { public static function m(int ...$x) { rsn_print($x); } }
function rsn_others(array $a) {
    rsn_rec(2, ...$a);
    rsn_pong(...$a);
    foreach (rsn_gen(...$a) as $k => $v) echo $k, "=", $v, ",";
    echo "\n";
    rsn_named(...$a, extra: 7);
    $first = rsn_rec(...);
    $first(0, ...$a);
    $closure = function (int ...$x) { rsn_print($x); };
    $closure(...$a);
    $name = "rsn_by_string";
    $name(...$a);
    $method = "RsnStatic::m";
    $method(...$a);
}
rsn_others(["a" => 12, "b" => 13]);
rsn_others([4, 5]);
"#,
            expected: "a=12,b=13,2\n\
a=12,b=13,2\n\
a=12,1\n\
a=24,b=26,\n\
d a=12,b=13,extra=7,3\n\
a=12,b=13,2\n\
a=12,b=13,2\n\
a=12,b=13,2\n\
a=12,b=13,2\n\
0=4,1=5,2\n\
0=4,1=5,2\n\
0=4,1\n\
0=8,1=10,\n\
4 0=5,extra=7,2\n\
0=4,1=5,2\n\
0=4,1=5,2\n\
0=4,1=5,2\n\
0=4,1=5,2\n",
        },
    ]);
}

/// A named value that the declared element refuses throws PHP's `TypeError`, a body that does
/// not check with string keys throws for one instead of misreading it, and neither the collected
/// hash nor its copies leak.
#[test]
fn test_runtime_spread_binding_unpacked_names_release_and_refuse() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function rsn_sum(int ...$x): array { $t = 0; foreach ($x as $k => $v) $t += $v + strlen((string) $k); return [$t, $x]; }
function rsn_join(string ...$x): string { $o = ""; foreach ($x as $k => $v) $o .= $k . $v; return $o; }
function rsn_unique(int ...$x): int { return count(array_unique($x)); }
class RsnHeap { public function m(string ...$x): array { $y = $x; $y["z"] = "q"; return $y; } }
function rsn_heap(array $a) {
    $n = 0;
    for ($i = 0; $i < 40; $i++) {
        $n += rsn_sum(...$a)[0] + strlen(rsn_join(...$a)) + count((new RsnHeap())->m("p", ...$a));
    }
    echo $n, "\n";
}
function rsn_refused(array $a) {
    try { rsn_sum(1, ...$a); } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
    try { echo rsn_unique(...$a), "\n"; } catch (Error $e) { echo get_class($e), ": ", explode(", called", $e->getMessage())[0], "\n"; }
}
rsn_heap(["a" => 12, "b" => "13"]);
rsn_refused([3, 3]);
rsn_refused(["a" => "bad"]);
rsn_refused(["a" => 3]);
"#);
    assert!(out.success, "program failed: {}", out.stderr);
    // PHP accepts the names in rsn_unique(); array_unique() does not take an exact `array` here,
    // so its variadic keeps list storage.
    assert_eq!(out.stdout, "1480\n1\n\
rsn_sum(): Argument #2 must be of type int, string given\n\
Error: Unpacking string keys into this variadic parameter is not supported yet\n\
Error: Unpacking string keys into this variadic parameter is not supported yet\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A forwarded collector (`...$rest`) that received names is cut by its real layout, a method
/// that keeps list storage still takes integer keys with gaps, and a `mixed ...$x` method is
/// checked again when a later class unpacks a keyed array into it.
#[test]
fn test_runtime_spread_binding_forwarded_names_and_integer_gaps() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class RsgMixed { public function m(mixed ...$x): string { return json_encode(array_map(fn($v) => $v, $x)) . json_encode(array_slice($x, 0, 1)); } }
class RsgLater { public function go(array $a): string { return (new RsgMixed)->m(...$a); } }
class RsgBase { public function f(string ...$x): string { if (count($x) > 99) { echo count(array_unique($x)); } return "B" . count($x); } }
class RsgChild extends RsgBase { public function f(string ...$x): string { return "C" . count($x); } }
function rsg_gen(array ...$x) { yield from $x; }
function rsg_show(iterable $g): string { $o = ""; foreach ($g as $k => $v) { $o .= $k . count($v) . ","; } return $o; }
function rsg_forward(...$rest): string { return rsg_show(rsg_gen(...$rest)); }
function rsg_call(array $a): void { echo call_user_func_array('rsg_forward', $a), "\n"; }
function rsg_method(RsgBase $o, array $a): void {
    try { echo $o->f(...$a), "\n"; } catch (Error $e) { echo get_class($e), "\n"; }
}
rsg_call([[1], [2, 3]]);
rsg_call(["a" => [1], "b" => [2, 3]]);
rsg_method(new RsgBase, [4 => "x", 9 => "y"]);
rsg_method(new RsgChild, [4 => "x"]);
echo (new RsgLater)->go(["a" => 1, "b" => "t"]), "\n";
"#);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "01,12,\na1,b2,\nB2\nC1\n{\"a\":1,\"b\":\"t\"}{\"a\":1}\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A callee that keeps raw storage never reads boxed cells as raw values: a scalar variadic of an
/// overridable method gets converted values, an object one throws, and a builtin refuses the
/// string keys of a forwarded collector.
#[test]
fn test_runtime_spread_binding_raw_storage_is_never_misread() {
    let out = compile_and_run_with_heap_debug(r#"<?php
interface RsuShape { public function f(string ...$x): string; public function n(int ...$x): string; }
class RsuBase implements RsuShape {
    public function f(string ...$x): string { return "base"; }
    public function n(int ...$x): string { return "base"; }
}
class RsuChild extends RsuBase {
    public function f(string ...$x): string { $o = ""; foreach ($x as $k => $v) { $o .= "$k=$v,"; } return $o . count(array_unique($x)); }
    public function n(int ...$x): string { $o = ""; foreach ($x as $k => $v) { $o .= "$k=$v,"; } return $o . count(array_unique($x)); }
}
class RsuItem { public function __construct(public int $v) {} }
function rsu_items(RsuItem ...$x): string { if (count($x) > 9) { foreach (array_pad($x, 20, $x[0]) as $i) { echo "z"; } } $t = 0; foreach ($x as $i) { $t += $i->v; } return "t" . $t; }
function rsu_format(...$a): string { return sprintf("%s-%s", ...$a); }
function rsu_try(callable $call): void {
    try { echo $call(), "\n"; } catch (Error $e) { echo get_class($e), "\n"; }
}
function rsu_all(RsuShape $o, array $strings, array $ints): void {
    rsu_try(fn() => $o->f(...$strings));
    rsu_try(fn() => $o->n(...$ints));
}
rsu_all(new RsuChild, ["xx", "yy", "yy"], [11, 12, 12]);
rsu_all(new RsuChild, [4 => 5, 9 => "yy"], [4 => "11", 9 => 12]);
rsu_all(new RsuChild, ["k" => "v"], ["bad"]);
rsu_all(new RsuBase, ["a"], []);
function rsu_objects(array $a): void { rsu_try(fn() => rsu_items(...$a)); }
rsu_objects([]);
rsu_objects([new RsuItem(1), new RsuItem(2)]);
rsu_try(fn() => call_user_func_array('rsu_format', ["p", "q"]));
rsu_try(fn() => call_user_func_array('rsu_format', json_decode('{"b":"p","c":"q"}', true)));
"#);
    assert!(out.success, "program failed: {}", out.stderr);
    // PHP prints `k=v,1` for the string key and `t3` for the objects: both are refused here.
    assert_eq!(out.stdout, "0=xx,1=yy,2=yy,2\n0=11,1=12,2=12,2\n0=5,1=yy,2\n0=11,1=12,2\n\
Error\nTypeError\nbase\nbase\nt0\nError\np-q\nArgumentCountError\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A constructor whose class is only known at run time, `new static`, and the callbacks of
/// `call_user_func_array()` collect lists, integer gaps and string keys of an unknown array.
#[test]
fn test_runtime_spread_binding_dynamic_callees_collect_unpacked_names() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class RdcItem { public function __construct(public int $v) {} }
class RdcInts { public string $r = ''; public function __construct(int ...$x) { foreach ($x as $k => $v) { $this->r .= "$k=" . ($v + 1) . ","; } $this->r .= count($x); } }
class RdcFloats { public string $r = ''; public function __construct(int $h, float ...$x) { $this->r = $h . ":"; foreach ($x as $k => $v) { $this->r .= "$k=" . ($v * 2) . ","; } $this->r .= count($x); } }
class RdcStrings { public string $r = ''; public function __construct(string ...$x) { foreach ($x as $k => $v) { $this->r .= "$k=" . strtoupper($v) . ","; } $this->r .= count($x); } }
class RdcItems { public string $r = ''; public function __construct(RdcItem ...$x) { foreach ($x as $k => $i) { $this->r .= "$k=" . $i->v . ","; } $this->r .= count($x); } }
class RdcFamily { public string $r = ''; public function __construct(RdcItem ...$x) { foreach ($x as $k => $i) { $this->r .= "$k=" . $i->v . ","; } }
    public static function make(array $a): static { return new static(...$a); }
    public static function pair(int $n): static { $l = [new RdcItem($n), new RdcItem(2)]; return new static(...$l); } }
class RdcFixed { public string $r; public function __construct(int $a, int $b = 7) { $this->r = "$a,$b"; }
    public static function pair(int $n): static { $l = [$n, 2]; return new static(...$l); } }
class RdcFamilyChild extends RdcFamily {}
class RdcMethods {
    public function m(string ...$x): string { $o = ""; foreach ($x as $k => $v) { $o .= "$k=$v,"; } return $o . count($x); }
    public static function s(int ...$x): string { $o = ""; foreach ($x as $k => $v) { $o .= "$k=$v,"; } return $o . count($x); }
}
function rdc_sum(int ...$x): string { $o = ""; foreach ($x as $k => $v) { $o .= "$k=$v,"; } return $o . array_sum($x); }
function rdc_new(string $class, array $a): void { echo (new $class(...$a))->r, "\n"; }
function rdc_calls(string $f, array $a): void {
    echo call_user_func_array([new RdcMethods, 'm'], $a), " ", call_user_func_array(['RdcMethods', 's'], $a), " ",
        call_user_func_array('RdcMethods::s', $a), " ", call_user_func_array($f, $a), "\n";
}
$t = "7" . rand(1, 1);
foreach (['RdcInts', 'RdcFloats', 'RdcStrings'] as $class) {
    rdc_new($class, [3, $t]);
    rdc_new($class, [4 => 3, 9 => $t]);
    rdc_new($class, [3, 'k' => $t]);
}
rdc_new('RdcFloats', ['k' => 2.5, 'h' => 4]);
rdc_new('RdcItems', [new RdcItem(1), new RdcItem(2)]);
rdc_new('RdcItems', [4 => new RdcItem(1), 9 => new RdcItem(2)]);
rdc_new('RdcItems', ['k' => new RdcItem(1), 'l' => new RdcItem(2)]);
rdc_new('RdcItems', []);
rdc_calls('rdc_sum', [3, $t]);
rdc_calls('rdc_sum', [4 => 3, 9 => $t]);
rdc_calls('rdc_sum', ['k' => 3, 'l' => $t]);
foreach ([RdcFamily::make([4 => new RdcItem(1)]), RdcFamilyChild::make(['k' => new RdcItem(5)]), RdcFamilyChild::pair(6), RdcFixed::pair(8)] as $o) { echo get_class($o), " ", $o->r, "\n"; }
"#);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "0=4,1=72,2\n\
0=4,1=72,2\n\
0=4,k=72,2\n\
3:0=142,1\n\
3:0=142,1\n\
3:k=142,1\n\
0=3,1=71,2\n\
0=3,1=71,2\n\
0=3,k=71,2\n\
4:k=5,1\n\
0=1,1=2,2\n\
0=1,1=2,2\n\
k=1,l=2,2\n\
0\n\
0=3,1=71,2 0=3,1=71,2 0=3,1=71,2 0=3,1=71,74\n\
0=3,1=71,2 0=3,1=71,2 0=3,1=71,2 0=3,1=71,74\n\
k=3,l=71,2 k=3,l=71,2 k=3,l=71,2 k=3,l=71,74\n\
RdcFamily 0=1,\n\
RdcFamilyChild k=5,\n\
RdcFamilyChild 0=6,1=2,\n\
RdcFixed 8,2\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The same callees with a body that keeps raw storage get converted values for a list or for
/// integer keys, and throw for a string key or an object of another class.
#[test]
fn test_runtime_spread_binding_dynamic_callees_never_read_raw_storage() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class RdrItem { public function __construct(public int $v) {} }
class RdrOther { public string $s = "other"; }
class RdrText { public function __toString(): string { return "text" . rand(1, 1); } }
class RdrBroken { public function __toString(): string { throw new Exception("broken"); } }
class RdrInts { public string $r = ''; public function __construct(int $h, int ...$x) { if (count($x) > 9) { echo count(array_unique($x)); } $this->r = $h . ":"; foreach ($x as $k => $v) { $this->r .= "$k=$v,"; } } }
class RdrStrings { public string $r = ''; public function __construct(string ...$x) { if (count($x) > 9) { echo count(array_unique($x)); } foreach ($x as $k => $v) { $this->r .= "$k=$v,"; } } }
class RdrItems { public string $r = ''; public function __construct(RdrItem ...$x) { if (count($x) > 9) { echo count(array_unique($x)); } foreach ($x as $k => $i) { $this->r .= "$k=" . $i->v . ","; } } }
class RdrAny { public string $r = ''; public function __construct(object ...$x) { if (count($x) > 9) { echo count(array_unique($x)); } foreach ($x as $k => $o) { $this->r .= "$k=" . get_class($o) . ","; } } }
class RdrMethods {
    public static function s(float ...$x): string { $o = ""; foreach ($x as $k => $v) { $o .= "$k=$v,"; } return $o . count(array_unique($x)); }
}
function rdr_strings(string ...$x): string { $o = ""; foreach ($x as $k => $v) { $o .= "$k=$v,"; } return $o . count(array_unique($x)); }
function rdr_new(string $class, array $a): void { try { echo (new $class(...$a))->r, "\n"; } catch (Throwable $e) { echo get_class($e), "\n"; } }
function rdr_call(array $a): void { try { echo call_user_func_array('rdr_strings', $a), "\n"; } catch (Throwable $e) { echo get_class($e), "\n"; } }
function rdr_static(array $a): void { try { echo call_user_func_array(['RdrMethods', 's'], $a), "\n"; } catch (Throwable $e) { echo get_class($e), "\n"; } }
$t = "7" . rand(1, 1);
rdr_new('RdrInts', [1, $t, 8.0]);
rdr_new('RdrInts', [2 => 1, 5 => $t, 9 => true]);
rdr_new('RdrInts', ['h' => 4]);
rdr_new('RdrInts', [1, 'k' => 5]);
rdr_new('RdrStrings', [2 => $t, 5 => 12, 9 => new RdrText]);
rdr_new('RdrStrings', [2 => $t, 5 => new RdrBroken]);
rdr_new('RdrStrings', ['k' => $t]);
rdr_new('RdrItems', [new RdrItem(1), new RdrItem(2)]);
rdr_new('RdrItems', [2 => new RdrItem(1), 5 => new RdrItem(2)]);
rdr_new('RdrItems', ['k' => new RdrItem(1)]);
rdr_new('RdrItems', [new RdrItem(1), new RdrOther]);
rdr_new('RdrItems', [2 => new RdrItem(1), 5 => 11]);
rdr_new('RdrAny', [new RdrItem(1), new RdrOther]);
rdr_new('RdrAny', [2 => new RdrOther]);
rdr_new('RdrAny', [new RdrOther, 11]);
rdr_new('RdrAny', [2 => $t]);
rdr_call([$t, 12]); rdr_call([4 => $t, 9 => 12]); rdr_call(['k' => $t]);
rdr_static([1.5, 2]); rdr_static([4 => 1.5, 9 => "2.5"]); rdr_static(['k' => 1.5]);
"#);
    assert!(out.success, "program failed: {}", out.stderr);
    // PHP collects the string keys (`1:k=5,`, `k=71,`, `k=1,`, `k=71,1`, `k=1.5,1`).
    assert_eq!(out.stdout, "1:0=71,1=8,\n\
1:0=71,1=1,\n\
4:\n\
Error\n\
0=71,1=12,2=text1,\n\
Exception\n\
Error\n\
0=1,1=2,\n\
0=1,1=2,\n\
Error\n\
TypeError\n\
TypeError\n\
0=RdrItem,1=RdrOther,\n\
0=RdrOther,\n\
TypeError\n\
TypeError\n\
0=71,1=12,2\n\
0=71,1=12,2\n\
Error\n\
0=1.5,1=2,2\n\
0=1.5,1=2.5,2\n\
Error\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
