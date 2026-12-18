//! Purpose:
//! Regression coverage for `array_merge()` with an operand whose static type is `mixed` or a
//! union with an array member (issue #2940).
//!
//! Called from:
//! - The native codegen suite's array module.
//!
//! Key details:
//! - PHP checks the operands at run time, so the call compiles and merges the boxed array.
//! - A non-array payload raises PHP's `TypeError` naming the argument and the given type.
//!   Expected output was produced by PHP 8.5 from the same source.

use crate::support::{compile_and_run, compile_and_run_with_heap_debug};

/// The reproduction from issue #2940: a `mixed` read of a heterogeneous hash merges as an array.
#[test]
fn test_array_merge_mixed_first_operand_issue_2940() {
    let out = compile_and_run(
        r#"<?php
$a = ["x" => [1, 2], "y" => "s"];
$k = "x";
$m = $a[$k] ?? [];
print_r(array_merge($m, [3]));
echo json_encode(array_merge(["k" => 1], $m)), json_encode(array_merge($m, $m)), "\n";
"#,
    );
    assert_eq!(
        out,
        "Array\n(\n    [0] => 1\n    [1] => 2\n    [2] => 3\n)\n{\"k\":1,\"0\":1,\"1\":2}[1,2,1,2]\n"
    );
}

/// A `mixed` or `array|T` operand holding a hash or a list merges on either side, and a
/// non-array payload throws PHP's `TypeError` with the given type for both arguments.
#[test]
fn test_array_merge_mixed_operands_shapes_and_type_errors() {
    let out = compile_and_run(
        r#"<?php
class Box {}
function both(mixed $a, mixed $b): void {
    try { echo json_encode(array_merge($a, $b)), "\n"; }
    catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
function union(array|string $a): void {
    try { echo json_encode(array_merge($a, ["u" => 1])), "\n"; }
    catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
both(["a" => 1, 5 => 2], [7, "b" => 3]);
both([], [1]);
both("s", [1]);
both([1], 4);
both(null, [1]);
both([1], true);
both(false, [1]);
both(1.5, [1]);
both(new Box(), [1]);
union(["p" => 0]);
union("str");
"#,
    );
    assert_eq!(
        out,
        concat!(
            "{\"a\":1,\"0\":2,\"1\":7,\"b\":3}\n",
            "[1]\n",
            "array_merge(): Argument #1 must be of type array, string given\n",
            "array_merge(): Argument #2 must be of type array, int given\n",
            "array_merge(): Argument #1 must be of type array, null given\n",
            "array_merge(): Argument #2 must be of type array, true given\n",
            "array_merge(): Argument #1 must be of type array, false given\n",
            "array_merge(): Argument #1 must be of type array, float given\n",
            "array_merge(): Argument #1 must be of type array, Box given\n",
            "{\"p\":0,\"u\":1}\n",
            "array_merge(): Argument #1 must be of type array, string given\n",
        )
    );
}

/// Merged results and the `TypeError` paths release every allocation across repeated calls.
#[test]
fn test_array_merge_mixed_operands_heap_clean() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function run(mixed $sections, string $name, array $values): string {
    $out = json_encode(array_merge($sections[$name] ?? [], $values));
    try { array_merge($sections["bad"], $values); } catch (TypeError $e) { $out .= "T"; }
    return $out;
}
for ($i = 0; $i < 3; $i++) {
    $sections = ["db" => ["host" => "h" . $i], "bad" => "x" . $i];
    echo run($sections, "db", ["port" => $i]), run($sections, "none", [$i]), ",";
}
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        concat!(
            "{\"host\":\"h0\",\"port\":0}T[0]T,",
            "{\"host\":\"h1\",\"port\":1}T[1]T,",
            "{\"host\":\"h2\",\"port\":2}T[2]T,",
        ),
        "{}",
        output.stderr
    );
    assert!(
        output.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        output.stderr
    );
}
