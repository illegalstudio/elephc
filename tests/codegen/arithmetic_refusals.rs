//! Purpose:
//! End-to-end tests for arithmetic operands PHP refuses with `TypeError: Unsupported operand types`
//! when their type is only known at run time.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected output was recorded from PHP 8.3; `/` and `**` operands are chosen so that the
//!   documented `int`/`float` result differences do not show.
//! - Every program also asserts a clean heap, since a throwing operator unwinds past its operands.

use crate::support::*;

/// Every arithmetic operator names both operand types for every way the operands can be typed,
/// and still converts numeric prefixes, null, booleans and floats.
#[test]
fn test_arithmetic_refuses_unsupported_run_time_operands() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function attempt(callable $f): void {
    try { echo json_encode($f()), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
class Plain { public $n; public array $list = []; }
class Child extends Plain {}
function add(mixed $a, mixed $b) { return $a + $b; }
function subtract(mixed $a, int $b) { return $a - $b; }
function times(mixed $a) { return 4 * $a; }
function divide(mixed $a) { return $a / 4; }
function into(mixed $a, float $b) { return $b / $a; }
function remainder(mixed $a) { return $a % 4; }
function power(mixed $a, mixed $b) { return $a ** $b; }
function typed(string $s) { return $s * 1.5; }
function either(int|string $v) { return $v % 5; }
function negative(mixed $a) { return -$a; }
function positive(mixed $a) { return +$a; }
function compound(mixed $a) { $a += 1; $a *= 2; $a -= 3; return $a; }
function property(mixed $v) { $p = new Plain; $p->n = $v; $p->n += 2; return $p->n; }
function element(mixed $v) { $l = ["k" => $v]; $l["k"] *= 2; return $l["k"]; }
function guarded(mixed $a) { try { $r = $a * 2; return "kept"; } catch (TypeError $e) { return "caught"; } finally { echo "f "; } }
function unused(mixed $a) { try { $a * 2; $a % 2; return "kept"; } catch (TypeError $e) { return "caught"; } }
$file = fopen("php://memory", "r");
foreach (["abc", "", "-", ".", " 5x", "-.5", "\v6", [1], new Plain, fn() => 1, $file, null, true, 6.5] as $v) {
    attempt(fn() => add($v, 1)); attempt(fn() => add("z", $v)); attempt(fn() => subtract($v, 1)); attempt(fn() => times($v));
    attempt(fn() => divide($v)); attempt(fn() => remainder($v)); attempt(fn() => power($v, 1.5));
    attempt(fn() => negative($v)); attempt(fn() => positive($v));
}
attempt(fn() => into("q", 2.0)); attempt(fn() => into("8", 2.0)); attempt(fn() => typed("x")); attempt(fn() => typed("3 apples"));
attempt(fn() => either("no")); attempt(fn() => either("12")); attempt(fn() => compound("q")); attempt(fn() => compound("6"));
attempt(fn() => property("q")); attempt(fn() => property("6")); attempt(fn() => element("q")); attempt(fn() => element([1])); attempt(fn() => element("6"));
attempt(fn() => add([1], [5, 6])); attempt(fn() => subtract([1], 2)); attempt(fn() => power([1], [2])); attempt(fn() => add(new class {}, 1));
echo guarded("q"), " ", guarded("1"), " ", unused("q"), " ", unused("4"), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "Unsupported operand types: string + int\n",
            "Unsupported operand types: string + string\n",
            "Unsupported operand types: string - int\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string / int\n",
            "Unsupported operand types: string % int\n",
            "Unsupported operand types: string ** float\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string + int\n",
            "Unsupported operand types: string + string\n",
            "Unsupported operand types: string - int\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string / int\n",
            "Unsupported operand types: string % int\n",
            "Unsupported operand types: string ** float\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string + int\n",
            "Unsupported operand types: string + string\n",
            "Unsupported operand types: string - int\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string / int\n",
            "Unsupported operand types: string % int\n",
            "Unsupported operand types: string ** float\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string + int\n",
            "Unsupported operand types: string + string\n",
            "Unsupported operand types: string - int\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string / int\n",
            "Unsupported operand types: string % int\n",
            "Unsupported operand types: string ** float\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: string * int\n",
            "6\n",
            "Unsupported operand types: string + string\n",
            "4\n",
            "20\n",
            "1.25\n",
            "1\n",
            "11.180339887498949\n",
            "-5\n",
            "5\n",
            "0.5\n",
            "Unsupported operand types: string + string\n",
            "-1.5\n",
            "-2\n",
            "-0.125\n",
            "0\n",
            "\n",
            "0.5\n",
            "-0.5\n",
            "7\n",
            "Unsupported operand types: string + string\n",
            "5\n",
            "24\n",
            "1.5\n",
            "2\n",
            "14.696938456699069\n",
            "-6\n",
            "6\n",
            "Unsupported operand types: array + int\n",
            "Unsupported operand types: string + array\n",
            "Unsupported operand types: array - int\n",
            "Unsupported operand types: array * int\n",
            "Unsupported operand types: array / int\n",
            "Unsupported operand types: array % int\n",
            "Unsupported operand types: array ** float\n",
            "Unsupported operand types: array * int\n",
            "Unsupported operand types: array * int\n",
            "Unsupported operand types: Plain + int\n",
            "Unsupported operand types: string + Plain\n",
            "Unsupported operand types: Plain - int\n",
            "Unsupported operand types: Plain * int\n",
            "Unsupported operand types: Plain / int\n",
            "Unsupported operand types: Plain % int\n",
            "Unsupported operand types: Plain ** float\n",
            "Unsupported operand types: Plain * int\n",
            "Unsupported operand types: Plain * int\n",
            "Unsupported operand types: Closure + int\n",
            "Unsupported operand types: string + Closure\n",
            "Unsupported operand types: Closure - int\n",
            "Unsupported operand types: Closure * int\n",
            "Unsupported operand types: Closure / int\n",
            "Unsupported operand types: Closure % int\n",
            "Unsupported operand types: Closure ** float\n",
            "Unsupported operand types: Closure * int\n",
            "Unsupported operand types: Closure * int\n",
            "Unsupported operand types: resource + int\n",
            "Unsupported operand types: string + resource\n",
            "Unsupported operand types: resource - int\n",
            "Unsupported operand types: resource * int\n",
            "Unsupported operand types: resource / int\n",
            "Unsupported operand types: resource % int\n",
            "Unsupported operand types: resource ** float\n",
            "Unsupported operand types: resource * int\n",
            "Unsupported operand types: resource * int\n",
            "1\n",
            "Unsupported operand types: string + null\n",
            "-1\n",
            "0\n",
            "0\n",
            "0\n",
            "0\n",
            "0\n",
            "0\n",
            "2\n",
            "Unsupported operand types: string + bool\n",
            "0\n",
            "4\n",
            "0.25\n",
            "1\n",
            "1\n",
            "-1\n",
            "1\n",
            "7.5\n",
            "Unsupported operand types: string + float\n",
            "5.5\n",
            "26\n",
            "1.625\n",
            "2\n",
            "16.57181341917655\n",
            "-6.5\n",
            "6.5\n",
            "Unsupported operand types: float / string\n",
            "0.25\n",
            "Unsupported operand types: string * float\n",
            "4.5\n",
            "Unsupported operand types: string % int\n",
            "2\n",
            "Unsupported operand types: string + int\n",
            "11\n",
            "Unsupported operand types: string + int\n",
            "8\n",
            "Unsupported operand types: string * int\n",
            "Unsupported operand types: array * int\n",
            "12\n",
            "[1,6]\n",
            "Unsupported operand types: array - int\n",
            "Unsupported operand types: array ** array\n",
            "Unsupported operand types: class@anonymous + int\n",
            "f caught f kept caught kept\n",
        ),
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Owned temporaries on either side of a refusing operator are released when it throws.
#[test]
fn test_refused_arithmetic_releases_owned_operands() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function mk(int $i): mixed { return $i % 2 ? str_repeat("no", $i) : "12" . $i; }
function obj(int $i): mixed { return $i % 3 ? new ArrayObject([$i]) : [$i, "s" . $i]; }
$thrown = 0; $sum = 0;
for ($i = 0; $i < 12; $i++) {
    foreach (["+", "-", "*", "/", "%", "**"] as $op) {
        foreach ([0, 1, 2] as $shape) {
            try {
                $l = $shape == 1 ? obj($i) : mk($i);
                $x = match ($op) {
                    "+" => $shape == 2 ? mk($i + 1) + obj($i) : mk($i) + ($sum % 7 + 1),
                    "-" => $shape == 2 ? (mk(2) - 1) - obj($i) : $l - strlen("ab" . $i),
                    "*" => $shape == 2 ? mk($i) * mk($i + 1) : trim(" " . $i . "x ") * $l,
                    "/" => $shape == 2 ? mk($i) / mk($i + 1) : $l / trim(" 4" . $i . " "),
                    "%" => $shape == 2 ? mk($i) % mk($i + 1) : trim(" 4" . $i) % $l,
                    "**" => $shape == 2 ? (mk(2) - 1) ** obj($i) : $l ** 1,
                };
                $sum += (int) $x % 5;
            } catch (TypeError $e) { $thrown++; }
        }
    }
}
echo $thrown, " ", $sum, "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "174 83\n",
        ),
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `eval` refuses the same operands with the same messages and unites two arrays under `+`.
#[test]
fn test_eval_arithmetic_refuses_unsupported_operands() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval('
foreach (["abc", "", " 6x", ".5", [1], new stdClass, null, true, 2.5] as $v) {
    foreach (["+", "-", "*", "/", "%", "**", "n", "p"] as $op) {
        try {
            echo json_encode(match ($op) { "+" => $v + 1.5, "-" => 7 - $v, "*" => 3 * $v, "/" => $v / 4, "%" => $v % 4, "**" => $v ** 2, "n" => -$v, "p" => +$v }), ";";
        } catch (TypeError $e) { echo $e->getMessage(), ";"; }
    }
    echo "\n";
}
$a = [1, "k" => 2]; $b = [5, 6, "k" => 9, "z" => [3]];
echo json_encode($a + $b), json_encode($b + $a), json_encode([1] + [4, 5]), "\n";
$a += ["n" => 1]; $a[] = 7; echo json_encode($a), "\n";
$s = "q"; try { $s *= 2; } catch (TypeError $e) { echo $e->getMessage(), $s, "\n"; }

');
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "Unsupported operand types: string + float;Unsupported operand types: int - string;Unsupported operand types: string * int;Unsupported operand types: string / int;Unsupported operand types: string % int;Unsupported operand types: string ** int;Unsupported operand types: string * int;Unsupported operand types: string * int;\n",
            "Unsupported operand types: string + float;Unsupported operand types: int - string;Unsupported operand types: string * int;Unsupported operand types: string / int;Unsupported operand types: string % int;Unsupported operand types: string ** int;Unsupported operand types: string * int;Unsupported operand types: string * int;\n",
            "7.5;1;18;1.5;2;36;-6;6;\n",
            "2;6.5;1.5;0.125;0;0.25;-0.5;0.5;\n",
            "Unsupported operand types: array + float;Unsupported operand types: int - array;Unsupported operand types: array * int;Unsupported operand types: array / int;Unsupported operand types: array % int;Unsupported operand types: array ** int;Unsupported operand types: array * int;Unsupported operand types: array * int;\n",
            "Unsupported operand types: stdClass + float;Unsupported operand types: int - stdClass;Unsupported operand types: stdClass * int;Unsupported operand types: stdClass / int;Unsupported operand types: stdClass % int;Unsupported operand types: stdClass ** int;Unsupported operand types: stdClass * int;Unsupported operand types: stdClass * int;\n",
            "1.5;7;0;0;0;0;0;0;\n",
            "2.5;6;3;0.25;1;1;-1;1;\n",
            "4;4.5;7.5;0.625;2;6.25;-2.5;2.5;\n",
            "{\"0\":1,\"k\":2,\"1\":6,\"z\":[3]}{\"0\":5,\"1\":6,\"k\":9,\"z\":[3]}[1,5]\n",
            "{\"0\":1,\"k\":2,\"n\":1,\"1\":7}\n",
            "Unsupported operand types: string * intq\n",
        ),
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
