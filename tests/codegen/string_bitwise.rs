//! Purpose:
//! Integration or regression tests for PHP's bitwise operators on strings: `&`, `|` and `^` on two
//! strings and `~` on one apply byte by byte.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - `^` and `&` cover the shorter operand's length, `|` the longer one's (the shorter padded with
//!   NUL bytes), and `~` flips every byte; the checker used to refuse two strings.
//! - Results print through `bin2hex()` so every byte shows; expected output is reference PHP 8.5's.
//! - Operands come from locals, parameters, compound assignment and a loop, so neither constant
//!   folding nor one storage shape decides the result.

use crate::support::*;

/// The four operators on two strings of unequal lengths.
#[test]
fn test_string_bitwise_operators_apply_byte_by_byte() {
    let out = compile_and_run(
        r#"<?php
$a = "ab\x01cd";
$b = "\xff\x0f\x10";
echo bin2hex($a ^ $b), ' ', bin2hex($a & $b), ' ', bin2hex($a | $b), ' ', bin2hex(~$b), "\n";
"#,
    );
    assert_eq!(out, "9e6d11 610200 ff6f116364 00f0ef\n");
}

/// Compound assignment, empty strings and typed parameters.
#[test]
fn test_string_bitwise_compound_empty_and_parameters() {
    let out = compile_and_run(
        r#"<?php
function x(string $a, string $b): string { return $a ^ $b; }
$c = "key1";
$c ^= "k\x00y\x01";
echo bin2hex($c), "\n";
echo bin2hex("" ^ "abc"), '|', bin2hex("" | "ab"), '|', bin2hex(~""), '|', bin2hex(x("\x00\xff", "\xff\xff")), "\n";
"#,
    );
    assert_eq!(out, "00650030\n|6162||ff00\n");
}

/// A loop folding one string into another, as a key derivation XORs its blocks.
#[test]
fn test_string_bitwise_xor_in_a_loop() {
    let out = compile_and_run(
        r#"<?php
$w = "\x12\x34\x56\x78";
$u = "\x0f\x0f\x0f\x0f";
for ($i = 0; $i < 3; $i++) {
    $w ^= $u;
}
echo bin2hex($w), "\n";
"#,
    );
    assert_eq!(out, "1d3b5977\n");
}

/// The helpers' results and the operands they borrow are released: a clean leak summary.
#[test]
fn test_string_bitwise_results_leave_no_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$key = str_repeat("k", 40);
$block = str_repeat("\x0f", 40);
$sum = 0;
for ($i = 0; $i < 50; $i++) {
    $key ^= $block;
    $mask = ~$key;
    $both = ($key & $block) | $mask;
    $sum += strlen($both);
}
echo $sum, ' ', bin2hex(substr($key, 0, 2)), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "2000 6b6b\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
