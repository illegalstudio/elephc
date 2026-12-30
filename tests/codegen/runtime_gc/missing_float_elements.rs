//! Purpose:
//! Verifies that a missing element of a float or bool array reads as `null` wherever PHP can tell
//! it from zero, and that the boxes carrying it are released.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
//! - An `@` on the read asks for the `null` in stores, integer arithmetic and undeclared returns.
//! - Keys depend on `$argc` where a constant key would let an earlier pass decide the read.

use crate::support::*;

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// A direct argument and an undeclared or nullable return carry the missing element's `null`.
#[test]
fn test_missing_float_element_is_null_in_arguments_and_returns() {
    assert_clean(
        r#"<?php
class P {
    public $d = [1.5, 2.5];
    function get($i) { return $this->d[$i]; }
    function nullable(int $i): ?float { return @$this->d[$i]; }
}
function show($v) { var_dump($v); }
function nullable(?float $v) { var_dump($v); }
function e1() { $a = [1.5, 2.5]; return @$a[7]; }
function e2() { $a = [1.5, 2.5]; var_dump(@$a[7], $a[1]); }
function e3(int $n) { $h = ["a" => 1.5]; show(@$h["z"]); nullable(@$h["z"]); return @$h["z"]; }
function e4(int $n) { $m = [[1.5], [2.5, 3.5]]; var_dump(@$m[$n - 1][4], @$m[9][0], $m[$n][1]); }
$p = new P;
var_dump(e1()); e2(); var_dump(e3($argc)); e4($argc);
var_dump(@$p->get(7), $p->get(1), $p->nullable(7), $p->nullable(0));
"#,
        "NULL\nNULL\nfloat(2.5)\nNULL\nNULL\nNULL\nNULL\nNULL\nfloat(3.5)\n\
         NULL\nfloat(2.5)\nNULL\nfloat(1.5)\n",
    );
}

/// Text output, `??`, `match` and comparisons with `null` see the miss; numeric uses see zero.
#[test]
fn test_missing_float_element_in_expressions() {
    assert_clean(
        r#"<?php
function text(int $n) {
    $a = [1.5, 2.5];
    echo "[", @$a[$n + 6], "][" . @$a[$n + 6] . "][", (string)@$a[$n + 6], "]{$a[$n]}";
    print @$a[$n + 6];
    echo json_encode(@$a[$n + 6]), gettype(@$a[$n + 6]), "\n";
}
function compare(int $n) {
    $a = [1.5, 0.0];
    var_dump(@$a[$n + 6] === null, $a[$n] === null, $a[$n] === 0.0, @$a[$n + 6] === 0.0);
    var_dump(is_null(@$a[$n + 6]), @$a[$n + 6] == null, @$a[$n + 6] == "", $a[0] == 1.5);
    echo match (@$a[$n + 6]) { 0.0 => "zero", null => "null", default => "other" }, "\n";
}
function numbers(int $n) {
    $a = [1.5, 2.5];
    var_dump(@$a[$n + 6] + 1.5, @$a[$n + 6] < 1.0, max($a[0], $a[$n]), (float)@$a[$n + 6]);
}
text($argc); compare($argc); numbers($argc);
"#,
        "[][][]2.5nullNULL\n\
         bool(true)\nbool(false)\nbool(true)\nbool(false)\n\
         bool(true)\nbool(true)\nbool(true)\nbool(true)\nnull\n\
         float(1.5)\nbool(true)\nfloat(2.5)\nfloat(0)\n",
    );
}

/// A local that receives the element keeps the `null`, also over a float it held before.
#[test]
fn test_missing_float_element_survives_a_local() {
    assert_clean(
        r#"<?php
function plain(int $n) { $a = [1.5, 2.5]; $x = @$a[$n + 6]; var_dump($x); $y = $a[$n]; echo $y, "|", $y * 2, "\n"; return $x; }
function rebound(int $n) { $a = [1.5]; $x = 0.5; if ($n > 0) { $x = @$a[$n + 6]; } var_dump($x); return $x; }
function either(int $n) { $a = [1.5]; if ($n > 0) { $x = @$a[$n + 6]; } else { $x = 1.0; } var_dump($x); }
function loop() {
    $a = [1.5, 2.5];
    for ($i = 0; $i < 4; $i++) { $x = @$a[$i]; echo $x === null ? "none" : $x + 1, " "; }
    echo "\n";
}
function total(int $n) { $a = [1.5, 2.5]; $s = 0.0; for ($i = 0; $i < $n + 1; $i++) { $v = $a[$i]; $s += $v * 2; } var_dump($s); }
var_dump(plain($argc), rebound($argc)); either($argc); loop(); total($argc);
$g = [1.5]; $t = @$g[$argc + 6]; var_dump($t); $t = 2.5; var_dump($t);
"#,
        "NULL\n2.5|5\nNULL\nNULL\nNULL\nNULL\n2.5 3.5 none none \nfloat(8)\nNULL\nfloat(2.5)\n",
    );
}

/// A missing bool element is `null` in the same places.
#[test]
fn test_missing_bool_element_is_null() {
    assert_clean(
        r#"<?php
function direct(int $n) { $b = [true, false]; var_dump(@$b[$n + 6], $b[0], $b[$n]); return @$b[$n + 6]; }
function local(int $n) { $b = [true, true]; $q = @$b[$n + 8]; var_dump($q); }
var_dump(direct($argc)); local($argc);
"#,
        "NULL\nbool(true)\nbool(false)\nNULL\nNULL\n",
    );
}

/// Arrays from builtins that leave the element tag out of the header still read as floats.
#[test]
fn test_float_elements_of_builtin_results_keep_their_type() {
    assert_clean(
        r#"<?php
function go(int $n) {
    $src = [1.5, 2.5, 3.5];
    $a = array_reverse($src); var_dump($a[$n], @$a[$n + 6]);
    $a = $src; $r = array_splice($a, 0, 2); var_dump($r[$n], $a[0], @$r[$n + 6]);
    $a = $src; array_splice($a, 1, 0, 9.5); var_dump($a[$n], $a[3], @$a[$n + 6]);
    $b = [true, true]; array_splice($b, 1, 1, false); var_dump($b[$n], $b[0], @$b[$n + 6]);
}
go($argc);
"#,
        "float(2.5)\nNULL\nfloat(2.5)\nfloat(3.5)\nNULL\nfloat(9.5)\nfloat(3.5)\nNULL\n\
         bool(false)\nbool(true)\nNULL\n",
    );
}

/// A plain (unsuppressed) read still warns once and yields `null`.
#[test]
fn test_missing_float_element_still_warns_once() {
    let out = compile_and_run_capture(
        "<?php function f(int $n) { $a = [1.5]; $x = $a[$n + 6]; return $x; } var_dump(f($argc));",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout.matches("NULL").count(), 1, "stdout: {}", out.stdout);
    let printed = format!("{}{}", out.stdout, out.stderr);
    assert_eq!(printed.matches("Undefined array key 7").count(), 1, "{printed}");
}

/// An undeclared function, method or closure hands on a missing int or string element as `null`.
#[test]
fn test_suppressed_missing_int_and_string_returns() {
    assert_clean(
        r#"<?php
class G {
    public $d = [1, 2]; public $n = ["a", "b"];
    function i($k) { return @$this->d[$k]; }
    function s($k) { return @$this->n[$k]; }
    static function st($k) { $a = [5]; return @$a[$k]; }
    function dec($k): int { return @$this->d[$k] + 0; }
}
function g(int $i) { $a = [1, 2]; return @$a[$i]; }
function carried(int $i) { $a = [1, 2]; $x = @$a[$i]; return $x; }
function takes(int $x) { return $x * 2; }
$g = new G; $k = $argc + 6;
var_dump(g($k), g(1), carried($k), carried(0), $g->i($k), $g->i(1), $g->s($k), $g->s(1), G::st($k), $g->dec($k));
$z = [7, 8];
$arrow = fn($k) => @$z[$k];
$closure = function ($k) use ($z) { return @$z[$k]; };
var_dump($arrow($k), $arrow(1), $closure($k), $closure(0));
echo takes(g(1)) + g(0), $z[g(0)], array_sum([g(0), g(1)]), "\n";
"#,
        "NULL\nint(2)\nNULL\nint(1)\nNULL\nint(2)\nNULL\nstring(1) \"b\"\nNULL\nint(0)\n\
         NULL\nint(8)\nNULL\nint(7)\n583\n",
    );
}

/// Array literals keep a miss as `null`, in list, keyed and mixed form, beside present elements.
#[test]
fn test_suppressed_missing_elements_in_literals() {
    assert_clean(
        r#"<?php
function lit(int $k) {
    $f = [1.5]; $i = [4]; $s = ["x"]; $b = [true];
    echo json_encode([@$f[$k]]), json_encode([@$i[$k], @$s[$k], @$b[$k]]);
    echo json_encode(["a" => @$f[$k], "b" => @$s[0], "c" => @$i[$k]]);
    echo json_encode([...[1], @$b[$k], @$f[0]]), "\n";
    $x = @$f[$k]; $y = [$x, @$s[0]]; var_dump($y);
}
lit($argc + 6);
"#,
        "[null][null,null,null]{\"a\":null,\"b\":\"x\",\"c\":null}[1,null,1.5]\n\
         array(2) {\n  [0]=>\n  NULL\n  [1]=>\n  string(1) \"x\"\n}\n",
    );
}

/// Appends and keyed writes store the `null` in locals, nested arrays and properties.
#[test]
fn test_suppressed_missing_elements_in_stores() {
    assert_clean(
        r#"<?php
class Store { public $p = []; public array $a = []; public $fl = [1.5]; public static $s = []; public static $k = []; }
function locals(int $n) {
    $f = [1.5]; $i = [4]; $s = ["x"]; $b = [true];
    $q = []; $q[] = @$f[$n]; $q[] = 2.5; echo json_encode($q);
    $z = [3]; $z[0] = @$i[$n]; $z[] = @$i[$n]; $z[] = @$i[0]; echo json_encode($z);
    $t = ["a"]; $t[0] = @$s[$n]; $t["k"] = @$s[$n]; echo json_encode($t);
    $h = ["a" => 1.0]; $h["b"] = @$b[$n]; $h["a"] = @$f[$n]; echo json_encode($h);
    $u[] = @$f[$n]; echo json_encode($u);
    $l = []; for ($k = 0; $k < 3; $k++) { $l[] = @$f[$k]; $m["x$k"] = @$i[$k]; }
    echo json_encode([$l, $m]), "\n";
}
function shared(int $n) {
    $f = [1.5]; $s = ["x"]; $b = [true]; $o = new Store;
    $o->p[] = @$b[$n]; $o->a["z"] = @$s[$n]; $o->fl[] = @$f[$n]; $o->fl[0] = @$f[$n];
    Store::$s[] = @$f[$n]; Store::$k["l"] = @$s[$n];
    $m = [[1.5]]; $m[0][] = @$f[$n]; $m[0][0] = @$f[$n];
    echo json_encode([$o, Store::$s, Store::$k, $m]), "\n";
}
locals($argc + 6); shared($argc + 6);
"#,
        "[null,2.5][null,null,4]{\"0\":null,\"k\":null}{\"a\":null,\"b\":null}[null]\
         [[1.5,null,null],{\"x0\":4,\"x1\":null,\"x2\":null}]\n\
         [{\"p\":[null],\"a\":{\"z\":null},\"fl\":[null,null]},[null],{\"l\":null},[[null,null]]]\n",
    );
}

/// A property with a declared element type stores a miss as that type's zero.
#[test]
fn test_suppressed_missing_elements_keep_declared_property_elements() {
    assert_clean(
        r#"<?php
class T { public array<float> $f = [1.5]; public array<bool> $b = [true]; public array<string> $s = ["a"]; public static array<float> $sf = [1.5]; }
function go(int $n) {
    $f = [2.5]; $t = [true]; $s = ["x"]; $o = new T;
    $o->f[] = @$f[$n]; $o->f[0] = @$f[$n]; $o->b[0] = @$t[$n]; $o->s[0] = @$s[$n]; T::$sf[0] = @$f[$n];
    var_dump($o->f[0], $o->f[1], $o->b[0], $o->s[0], T::$sf[0]);
}
go(0); go($argc + 6);
"#,
        "float(2.5)\nfloat(2.5)\nbool(true)\nstring(1) \"x\"\nfloat(2.5)\n\
         float(0)\nfloat(0)\nbool(false)\nstring(0) \"\"\nfloat(0)\n",
    );
}

/// `null` counts as the int 0 in arithmetic, and a present element or a float operand gives a float.
#[test]
fn test_suppressed_missing_float_arithmetic_is_int() {
    assert_clean(
        r#"<?php
function sums(int $k) {
    $f = [1.5];
    var_dump(@$f[$k] + 1, 3 - @$f[$k], @$f[$k] * 2, -@$f[$k], @$f[$k] + @$f[$k], 2 ** @$f[$k], (@$f[$k]) ** 2);
    var_dump(@$f[$k] + 1.0, @$f[0] + 1, -@$f[0]);
    $x = @$f[$k]; var_dump($x + 1);
}
function powers($n, bool $t) { var_dump($n ** 2, 2 ** $n, $t ** 2, "2.5" ** $t); }
sums($argc + 6); powers(null, $argc > 0);
"#,
        "int(1)\nint(3)\nint(0)\nint(0)\nint(0)\nint(1)\nint(0)\n\
         float(1)\nfloat(2.5)\nfloat(-1.5)\nint(1)\n\
         int(0)\nint(1)\nint(1)\nfloat(2.5)\n",
    );
}

/// A missing bool element is false in every condition and cast, from packed and hash storage.
#[test]
fn test_missing_bool_element_is_false_as_a_condition() {
    assert_clean(
        r#"<?php
function cond(int $k) {
    $b = [true, false]; $h = ["a" => true];
    if (@$b[$k]) echo "T"; else echo "F";
    echo @$b[$k] ? "T" : "F", !@$b[$k] ? "T" : "F", @$b[$k] && true ? "T" : "F", @$h["z"] || false ? "T" : "F";
    if (@$h["z"]) echo "T"; elseif (@$h["a"]) echo "A";
    while (@$b[$k]) { echo "loop"; break; }
    var_dump((int)@$b[$k], (bool)@$h["z"], @$b[$k] ?: "none", @$b[$k] ?? "miss", isset($b[$k]), empty($b[$k]));
    if ($b[0]) echo "T"; if (!$b[1]) echo "F\n";
}
cond($argc + 6);
"#,
        "FFTFFAint(0)\nbool(false)\nstring(4) \"none\"\nstring(4) \"miss\"\nbool(false)\nbool(true)\nTF\n",
    );
}

/// Appending a boxed value to an unset local or to a static property releases its box.
#[test]
fn test_boxed_appends_release_their_operand() {
    assert_clean(
        r#"<?php
class S { public static $l = []; public static $m = [1]; }
function boxed(int $n): mixed { return $n; }
function go(int $n) {
    $u[] = boxed($n); $u[] = [$n]; $u[] = "s" . $n; $y = boxed(9); $u[] = $y;
    S::$l[] = boxed($n); S::$l[] = $y; S::$m[] = boxed(5); S::$m[0] = boxed(6);
    echo json_encode([$u, S::$l, S::$m, $y]), "\n";
}
go($argc);
"#,
        "[[1,[1],\"s1\",9],[1,9],[6,5],9]\n",
    );
}

/// `@` before the read does not hide a miss from `??`, and a present element keeps its type.
#[test]
fn test_suppressed_missing_element_takes_the_coalesce_default() {
    assert_clean(
        r#"<?php
function half(float $x) { return $x / 2; }
function go(int $k) {
    $f = [1.5]; $b = [true]; $h = ["a" => true];
    var_dump(@$f[$k] ?? "none", @$b[$k] ?? "none", @$h["z"] ?? 3, @$f[0] ?? 0.5, @$b[0] ?? false);
    $x = @$f[$k] ?? 0.5; $x += 1; var_dump($x, half(@$f[$k] ?? 3.0), [@$f[$k] ?? 2.5]);
}
go($argc + 6);
"#,
        "string(4) \"none\"\nstring(4) \"none\"\nint(3)\nfloat(1.5)\nbool(true)\n\
         float(1.5)\nfloat(1.5)\narray(1) {\n  [0]=>\n  float(2.5)\n}\n",
    );
}
