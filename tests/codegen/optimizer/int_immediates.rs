//! Purpose:
//! End-to-end check that large integer constants loaded through the shortest AArch64 wide-move
//! sequences (`movz`/`movn` chains and bitmask `mov`) produce the values PHP prints.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core optimizer::int_immediates`.
//!
//! Key details:
//! - `$argc` keeps each constant an operand of a runtime computation so it survives as an
//!   immediate load; expected strings come from a real `php` run.
//! - The exact instruction selection is pinned by the ABI unit tests in
//!   `src/codegen_support/abi/tests/int_immediates.rs`.

use super::*;

/// Large constants that exercise movz-only, movn-only, bitmask and four-step loads.
#[test]
fn test_large_integer_immediates_match_php() {
    let source = r#"<?php
echo $argc * 0 + 9223372036854775805, "\n";
echo PHP_INT_MAX - $argc, "\n";
echo $argc + 65536, "\n";
echo $argc + 4294967296, "\n";
echo $argc - 281474976710657, "\n";
echo $argc * 0 + 9223372036854775806, "\n";
echo $argc * 0 + -9223372036854775807 - 1, "\n";
echo ($argc * 0 + 0x123456789abcdef0) ^ $argc, "\n";
echo ($argc * 0 + 0x7ffffffffffffffd) & 0xff, "\n";
"#;
    let out = compile_and_run(source);
    assert_eq!(
        out,
        "9223372036854775805\n9223372036854775806\n65537\n4294967297\n-281474976710656\n\
         9223372036854775806\n-9223372036854775808\n1311768467463790321\n253\n"
    );
}
