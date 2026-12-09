//! Purpose:
//! Integration or regression tests for optimizer-sensitive codegen coverage of optimizer, constant folding expressions, including constant folding nested integer arithmetic runtime, constant folding pow removes pow call from user assembly, and constant folding string concat removes runtime concat call.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled and run so folding, propagation, or pruning stays behavior-preserving.

use super::*;

/// Returns only `main`'s section of the user assembly. Synthetic builtin
/// method bodies (e.g. the eval Reflection surface) legitimately call runtime
/// string helpers and would trip needle-based assertions about user code.
fn main_function_asm(user_asm: &str) -> &str {
    // The readable assembly marks the function with an `@fn` comment; the compact assembly an
    // ordinary build writes has no comments, so its `main` label is the fallback.
    let Some(start) = user_asm
        .find("@fn name={main} ")
        .or_else(|| user_asm.find("\n_main:"))
        .or_else(|| user_asm.find("\nmain:"))
    else {
        return user_asm;
    };
    let rest = &user_asm[start..];
    let end = rest.find("\n.globl ").unwrap_or(rest.len());
    &rest[..end]
}

/// Verifies that nested integer arithmetic with literals is constant-folded at compile time
/// and the result is emitted directly as a literal in the generated binary.
#[test]
fn test_constant_folding_nested_integer_arithmetic_runtime() {
    let out = compile_and_run("<?php echo (2 + 3) * 4;");
    assert_eq!(out, "20");
}

/// Verifies that a literal power expression is folded so the `pow` runtime call is
/// eliminated from user assembly. Regression: compiler must not emit a `pow` symbol.
#[test]
fn test_constant_folding_pow_removes_pow_call_from_user_assembly() {
    let dir = make_cli_test_dir("elephc_constant_folding_pow");
    let (user_asm, _runtime_asm, required_libraries) =
        compile_source_to_asm_with_options("<?php echo 2 ** 3;", &dir, 8_388_608, false, false);

    assert!(
        !asm_without_embedded_script_path(&user_asm).contains("pow"),
        "constant-folded pow expression should not leave a pow call in user assembly:\n{}",
        user_asm
    );

    let out = assemble_and_run(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "8");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies that a string literal concatenation is folded so the `__rt_concat`
/// runtime call is eliminated from user assembly.
#[test]
fn test_constant_folding_string_concat_removes_runtime_concat_call() {
    let dir = make_cli_test_dir("elephc_constant_folding_concat");
    let (user_asm, _runtime_asm, required_libraries) = compile_source_to_asm_with_options(
        r#"<?php echo "hello " . "world";"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    assert!(
        !main_function_asm(&user_asm).contains("__rt_concat"),
        "constant-folded concat expression should not call __rt_concat in user assembly:\n{}",
        user_asm
    );

    let out = assemble_and_run(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "hello world");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies that `null ?? <constant string concat>` is folded, eliminating the
/// `__rt_concat` call from user assembly even when the concat is inside the null-coalesce.
#[test]
fn test_constant_folding_null_coalesce_removes_runtime_concat_call() {
    let dir = make_cli_test_dir("elephc_constant_folding_null_coalesce");
    let (user_asm, _runtime_asm, required_libraries) = compile_source_to_asm_with_options(
        r#"<?php echo null ?? ("hello " . "world");"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    assert!(
        !main_function_asm(&user_asm).contains("__rt_concat"),
        "constant-folded null coalesce should not leave __rt_concat in user assembly:\n{}",
        user_asm
    );

    let out = assemble_and_run(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "hello world");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies that a ternary with constant-foldable power expressions eliminates
/// `pow` calls from both branches (selected and unselected) in user assembly.
#[test]
fn test_constant_folding_ternary_removes_pow_call_from_user_assembly() {
    let dir = make_cli_test_dir("elephc_constant_folding_ternary");
    let (user_asm, _runtime_asm, required_libraries) = compile_source_to_asm_with_options(
        r#"<?php echo (2 < 3) ? (2 ** 3) : (3 ** 4);"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    assert!(
        !asm_without_embedded_script_path(&user_asm).contains("pow"),
        "constant-folded ternary should not leave a pow call in user assembly:\n{}",
        user_asm
    );

    let out = assemble_and_run(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "8");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies constant folding of truthiness negation and spaceship operator with
/// literal operands that all fold to a single integer result.
#[test]
fn test_constant_folding_truthiness_and_spaceship_runtime() {
    let out = compile_and_run(
        r#"<?php
echo !("0");
echo (2 <=> 3) + 2;
"#,
    );
    assert_eq!(out, "11");
}

/// Verifies the spaceship operator folds NAN comparisons to PHP's result: NAN is uncomparable,
/// so `<=>` yields 1 whenever either operand is NAN (`NAN <=> 1.0`, `1.0 <=> NAN`, `NAN <=> NAN`
/// all give 1 in PHP). Ordinary ordering still folds correctly.
#[test]
fn test_constant_folding_spaceship_with_nan() {
    let out = compile_and_run(
        r#"<?php
echo (NAN <=> 1.0), ",";
echo (1.0 <=> NAN), ",";
echo (NAN <=> NAN), ",";
echo (1.0 <=> 2.0);
"#,
    );
    assert_eq!(out, "1,1,1,-1");
}

/// Verifies that a literal int-cast from a string is folded, eliminating the
/// `__rt_str_to_int` call from user assembly.
#[test]
fn test_constant_folding_int_cast_removes_runtime_str_to_int_call() {
    let dir = make_cli_test_dir("elephc_constant_folding_cast_int");
    let (user_asm, _runtime_asm, required_libraries) =
        compile_source_to_asm_with_options("<?php echo (int)\"42\";", &dir, 8_388_608, false, false);

    assert!(
        !user_asm.contains("__rt_str_to_int"),
        "constant-folded int cast should not leave __rt_str_to_int in user assembly:\n{}",
        user_asm
    );

    let out = assemble_and_run(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "42");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies that a literal string-cast from an integer is folded, eliminating the
/// `__rt_itoa` call from user assembly.
#[test]
fn test_constant_folding_string_cast_removes_runtime_itoa_call() {
    let dir = make_cli_test_dir("elephc_constant_folding_cast_string");
    let (user_asm, _runtime_asm, required_libraries) =
        compile_source_to_asm_with_options("<?php echo (string)42;", &dir, 8_388_608, false, false);

    assert!(
        !main_function_asm(&user_asm).contains("__rt_itoa"),
        "constant-folded string cast should not leave __rt_itoa in user assembly:\n{}",
        user_asm
    );

    let out = assemble_and_run(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "42");

    let _ = fs::remove_dir_all(&dir);
}
