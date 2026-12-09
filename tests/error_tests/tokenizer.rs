//! Purpose:
//! Pins tokenizer argument diagnostics and PhpToken's final constructor contract.
//!
//! Called from:
//! - The frontend error suite in CI, without linking the bridge.
//!
//! Key details:
//! - Every failure checks a tokenizer-specific diagnostic rather than missing injection.

use super::*;

/// Both tokenizer functions reject missing and surplus arguments.
#[test]
fn tokenizer_function_arity_errors() {
    for (source, name) in [
        ("<?php token_get_all();", "token_get_all"),
        ("<?php token_get_all('x', 0, 1);", "token_get_all"),
        ("<?php token_name();", "token_name"),
        ("<?php token_name(1, 2);", "token_name"),
    ] {
        let error = check_source(source).expect_err("invalid arity must fail");
        assert!(error.contains(name) && !error.contains("Undefined"), "{error}");
    }
}

/// A statically sized spread cannot smuggle surplus positional arguments past arity.
#[test]
fn tokenizer_function_static_spread_arity_error() {
    let error = check_source("<?php token_get_all('x', ...[0, 1]);")
        .expect_err("surplus spread elements must fail");
    assert!(
        error.contains("Function 'token_get_all' expects 1 to 2 arguments, got 3"),
        "{error}"
    );
}

/// A nested unpack makes the spread length unknown, so arity is left to the runtime.
#[test]
fn tokenizer_function_nested_spread_skips_static_arity_error() {
    check_source("<?php $empty = []; token_get_all('x', ...[0, ...$empty]);")
        .expect("a nested unpack must not be counted as a positional argument");
}

/// Tokenizer string and integer parameters reject array input when the call RUNS, as php does:
/// the program compiles, and `tests/codegen/tokenizer.rs` asserts php's exact `TypeError`.
#[test]
fn tokenizer_function_argument_type_errors() {
    for source in ["<?php token_get_all([]);", "<?php token_name([]);"] {
        let result = check_source(source);
        assert!(result.is_ok(), "php defers this to a run-time TypeError; got: {result:?}");
    }
}

/// PHP permits subclassing PhpToken but forbids replacing its final constructor.
#[test]
fn tokenizer_phptoken_constructor_is_final() {
    let error = check_source("<?php class BadToken extends PhpToken { public function __construct() {} }")
        .expect_err("final constructor override must fail");
    assert!(error.contains("final") && !error.contains("Undefined"), "{error}");
}
