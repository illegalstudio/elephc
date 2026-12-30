//! Purpose:
//! Interpreter tests for PCRE builtins migrated from php-src's
//! `ext/pcre/tests/*.phpt` suite (fifth batch): the tests that depend on the
//! `pcre.backtrack_limit` / `pcre.recursion_limit` INI settings are migrated by
//! overriding the test provider's match/depth limits for the duration of the
//! test, which is exactly what those INI settings do in php-src.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.

use super::super::*;
use super::support::*;

/// Migrates `backtrack_limit.phpt` (INI `pcre.backtrack_limit=2 pcre.jit=0`):
/// a backtracking pattern exhausts the match limit while a linear one does not.
#[test]
fn execute_program_migrated_backtrack_limit() {
    let program = parse_fragment(
        br#"var_dump(preg_match_all('/.*\p{N}/', '0123456789', $dummy));
var_dump(preg_last_error() === PREG_BACKTRACK_LIMIT_ERROR);
var_dump(preg_match_all('/\p{Nd}/', '0123456789', $dummy));
var_dump(preg_last_error() === PREG_NO_ERROR);"#,
    )
    .expect("parse eval fragment");
    crate::regex_provider::eval_test_set_pcre_limits(2, 10_000_000);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    crate::regex_provider::eval_test_reset_pcre_limits();

    assert_eq!(values.output, "bool(false)\nbool(true)\nint(10)\nbool(true)\n");
}

/// Migrates `recursion_limit.phpt` (INI `pcre.jit=0 pcre.recursion_limit=2`):
/// a nested-capture pattern exhausts the depth limit while a flat one does not.
#[test]
fn execute_program_migrated_recursion_limit() {
    let program = parse_fragment(
        br#"var_dump(preg_match_all('/\p{Ll}(\p{L}((\p{Ll}\p{Ll})))/', 'aeiou', $dummy));
var_dump(preg_last_error() === PREG_RECURSION_LIMIT_ERROR);
var_dump(preg_match_all('/\p{Ll}\p{L}\p{Ll}\p{Ll}/', 'aeiou', $dummy));
var_dump(preg_last_error() === PREG_NO_ERROR);"#,
    )
    .expect("parse eval fragment");
    crate::regex_provider::eval_test_set_pcre_limits(10_000_000, 2);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    crate::regex_provider::eval_test_reset_pcre_limits();

    assert_eq!(values.output, "bool(false)\nbool(true)\nint(1)\nbool(true)\n");
}

/// Migrates `errors04.phpt` (INI `pcre.backtrack_limit=2 pcre.jit=0`): the
/// backtrack-limit error message is `Backtrack limit exhausted`.
#[test]
fn execute_program_migrated_errors04_backtrack_limit_msg() {
    let program = parse_fragment(
        br#"var_dump(preg_match_all('/.*\p{N}/', '0123456789', $dummy));
var_dump(preg_last_error_msg() === 'Backtrack limit exhausted');
var_dump(preg_match_all('/\p{Nd}/', '0123456789', $dummy));
var_dump(preg_last_error_msg() === 'No error');"#,
    )
    .expect("parse eval fragment");
    crate::regex_provider::eval_test_set_pcre_limits(2, 10_000_000);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    crate::regex_provider::eval_test_reset_pcre_limits();

    assert_eq!(values.output, "bool(false)\nbool(true)\nint(10)\nbool(true)\n");
}

/// Migrates `no_jit_bug70110.phpt`: `(*NO_JIT)` is a PCRE2-native verb, so the
/// patterns match regardless of JIT support (SKIPIF on PCRE_JIT_SUPPORT dropped).
#[test]
fn execute_program_migrated_no_jit_bug70110() {
    let program = parse_fragment(
        br#"var_dump(preg_match('/(*NO_JIT)^(A{1,2}B)+$$/', str_repeat('AB', 8192)));
var_dump(preg_match('~(*NO_JIT)(a)*~', str_repeat('a', 5431), $match));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "int(1)\nint(1)\n");
}

/// Migrates `errors05.phpt` (INI `pcre.jit=1`): with JIT on, the deep
/// backtracking pattern exhausts the JIT stack and the error message is
/// `JIT stack limit exhausted`.
#[test]
fn execute_program_migrated_errors05_jit_stack_limit_msg() {
    let program = parse_fragment(
        br#"var_dump(preg_match('/^(foo)+$/', str_repeat('foo', 1024*8192)));
var_dump(preg_last_error_msg() === 'JIT stack limit exhausted');"#,
    )
    .expect("parse eval fragment");
    crate::regex_provider::eval_test_enable_jit(true);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    crate::regex_provider::eval_test_enable_jit(false);

    assert_eq!(values.output, "bool(false)\nbool(true)\n");
}

/// Migrates `preg_match_error3.phpt` (INI `pcre.jit=1`): with JIT on, the deep
/// backtracking pattern fails with PREG_JIT_STACKLIMIT_ERROR.
#[test]
fn execute_program_migrated_preg_match_error3_jit_stack_limit() {
    let program = parse_fragment(
        br#"var_dump(preg_match('/^(foo)+$/', str_repeat('foo', 1024*8192)));
var_dump(preg_last_error() === PREG_JIT_STACKLIMIT_ERROR);"#,
    )
    .expect("parse eval fragment");
    crate::regex_provider::eval_test_enable_jit(true);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    crate::regex_provider::eval_test_enable_jit(false);

    assert_eq!(values.output, "bool(false)\nbool(true)\n");
}
