//! Purpose:
//! End-to-end tests for the syntax interpreted code accepts beyond plain statements:
//! multi-level `break`, heredoc, unpacking, `(object)`, array union, binary strings and float
//! keys.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Every fragment depends on `$argc`, so the interpreter runs it instead of the compiler.
//! - Expected texts are PHP's output for the same program.

use super::eval_fragment_programs::*;

/// A multi-level `break` or `continue` counts `switch` as one level.
#[test]
fn test_eval_break_and_continue_leave_several_loops() {
    let out = evaluated(r##"for ($i = 0; $i < 3; $i++) { for ($j = 0; $j < 3; $j++) { if ($j == 1) continue 2; if ($i == 2) break 2; echo "$i$j,"; } } echo "\n";
foreach ([1, 2, 3] as $v) { switch ($v) { case 1: continue 2; case 3: break 2; default: echo "s$v,"; } } echo "\n";
$a = [1, 2]; foreach ($a as &$v) { while (true) { $v++; continue 2; } } unset($v); echo $a[0], $a[1], "\n";
"##);
    assert_eq!(out, r##"00,10,
s2,
23
"##);
}

/// Heredoc bodies lose the closing indentation and interpolate; nowdoc does not.
#[test]
fn test_eval_heredoc_nowdoc_and_binary_strings() {
    let out = evaluated(r##"$n = "x"; echo <<<A
  hello $n {$n}s "q" \"e\" \$n\t|
    indented
  A, <<<'B'
raw $n \n
B, "\n";
echo .5 + 1, b"x", b'y', b"z$n", "\n";
"##);
    assert_eq!(out, r##"hello x xs "q" \"e\" $n	|
  indentedraw $n \n
1.5xyzx
"##);
}

/// Unpacking renumbers integer keys, `+` keeps the left entry, `(object)` copies keys.
#[test]
fn test_eval_arrays_unpack_and_unite() {
    let out = evaluated(r##"$a = [1, 2]; print_r([...$a, ...["k" => 3], 4]);
print_r([0, ...new ArrayIterator([5, "z" => 6])]);
$one = 1; try { $x = [...$one]; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$o = (object)["a" => 1, "b" => [2]]; echo $o->a, get_class($o), $o->b[0], "\n";
echo implode(",", [1] + [5, 6]), "\n"; $a += ["x" => 2, 0 => 9]; print_r($a);
"##);
    assert_eq!(out, r##"Array
(
    [0] => 1
    [1] => 2
    [k] => 3
    [2] => 4
)
Array
(
    [0] => 0
    [1] => 5
    [z] => 6
)
Error: Only arrays and Traversables can be unpacked
1stdClass2
1,6
Array
(
    [0] => 1
    [1] => 2
    [x] => 2
)
"##);
}

/// A literal pattern is a value inside an expression; `foreach` by reference writes properties.
#[test]
fn test_eval_patterns_and_property_references() {
    let out = evaluated(r##"$x = [$a, $b] = [1, 2]; echo count($x), $a, $b, "\n"; if ([$c] = [5]) echo $c, "\n";
$o = new stdClass; $o->p = 1; $o->q = 2; foreach ($o as $k => &$v) { $v++; } unset($v); echo $o->p, $o->q, "\n";
class Held { public $a = 1; private $b = 2; function scale() { foreach ($this as &$v) { $v *= 10; } unset($v); return $this->a . "," . $this->b; } }
$held = new Held; echo $held->scale(), "\n"; var_dump(new Held);
"##);
    assert_eq!(out, r##"212
5
23
10,20
object(Held)#3 (2) {
  ["a"]=>
  int(1)
  ["b":"Held":private]=>
  int(2)
}
"##);
}

/// Each access with a fractional float key raises PHP's deprecation once.
#[test]
fn test_eval_float_array_keys_report_the_truncation() {
    let out = evaluated(r##"set_error_handler(function($l, $m) { echo "[$l] $m\n"; return true; });
$a = [1.5 => "a"]; echo "A\n"; $a[2.7] = 1; echo "B\n"; echo $a[2.1], "\n"; var_dump(isset($a[1.5]), empty($a[1.5]), array_key_exists(1.5, $a)); unset($a[1.5]); echo "C\n"; $a[3.5][] = 1; echo "D\n"; $a[4.5] .= "x"; echo count($a), "\n"; $b = [10, 20]; $b[1.5]++; echo $b[1], "\n"; [1.5 => $z] = $a + [1 => 9]; echo $z, "\n"; echo "abc"[1.5], "\n"; $r = &$b[0.5]; $r = 7; echo $b[0], "\n";
"##);
    assert_eq!(out, r##"[8192] Implicit conversion from float 1.5 to int loses precision
A
[8192] Implicit conversion from float 2.7 to int loses precision
B
[8192] Implicit conversion from float 2.1 to int loses precision
1
[8192] Implicit conversion from float 1.5 to int loses precision
[8192] Implicit conversion from float 1.5 to int loses precision
[8192] Implicit conversion from float 1.5 to int loses precision
bool(true)
bool(false)
bool(true)
[8192] Implicit conversion from float 1.5 to int loses precision
C
[8192] Implicit conversion from float 3.5 to int loses precision
D
[8192] Implicit conversion from float 4.5 to int loses precision
[2] Undefined array key 4
3
[8192] Implicit conversion from float 1.5 to int loses precision
21
[8192] Implicit conversion from float 1.5 to int loses precision
9
[2] String offset cast occurred
b
[8192] Implicit conversion from float 0.5 to int loses precision
7
"##);
}

/// `getTrace()` lists the frames that `getTraceAsString()` prints, without arguments.
#[test]
fn test_eval_get_trace_lists_the_frames() {
    let out = evaluated(r##"class TraceA { static function s($x) { throw new RuntimeException("s"); } function i() { self::s(1); } }
function trace_f() { (new TraceA)->i(); }
try { trace_f(); } catch (Exception $e) { foreach ($e->getTrace() as $f) { foreach ($f as $k => $v) echo "$k=", str_replace(MAIN, "MAIN", $v), ";"; echo "\n"; } }
"##);
    assert_eq!(out, r##"file=MAIN(16) : eval()'d code;line=1;function=s;class=TraceA;type=::;
file=MAIN(16) : eval()'d code;line=2;function=i;class=TraceA;type=->;
file=MAIN(16) : eval()'d code;line=3;function=trace_f;
file=MAIN;line=16;function=eval;
"##);
}
