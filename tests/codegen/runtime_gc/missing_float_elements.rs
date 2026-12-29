//! Purpose:
//! Verifies that a missing element of a float or bool array reads as `null` wherever PHP can tell
//! it from zero, and that the boxes carrying it are released.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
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
