//! Purpose:
//! Interpreter tests for PCRE builtins migrated from php-src's
//! `ext/pcre/tests/*.phpt` suite (sixth batch), rewritten as Rust eval tests.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.

use super::super::*;
use super::support::*;

/// Migrates `preg_replace_callback_array_fatal_error.phpt`: an invalid callable
/// entry raises a TypeError (php-src's uncaught fatal becomes a caught one).
#[test]
fn execute_program_migrated_preg_replace_callback_array_fatal_error() {
    let program = parse_fragment(
        br#"function b() { return "b"; }
try {
    var_dump(preg_replace_callback_array(array("/a/" => 'b', "/b/" => 'invalid callable'), 'a'));
} catch (\TypeError $e) {
    echo $e::class, "\n";
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "TypeError\n");
}
