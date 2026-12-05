//! Purpose:
//! Runs PHP 8.6's SPL iterator tentative-return-type fixtures.
//!
//! Called from:
//! - `cargo test --test codegen_tests iterator_types_php86`.
//!
//! Key details:
//! - PHP 8.6 narrows `DirectoryIterator::key()` from `mixed` to `int|string`,
//!   widens `current()` to `string|SplFileInfo|static`, and aligns
//!   `FilesystemIterator` and `SplFileObject` with their php-src stubs.
//! - The union rendering follows PHP's internal member order, so the expected
//!   strings are the canonical reflection order, not the declared one.

use crate::support::compile_and_run;

/// Verifies the 8.6 SPL iterator tentative return types through reflection.
///
/// php-src's 8.6 stubs keep these methods marked `@tentative-return-type`, so
/// `getReturnType()` answers null and `getTentativeReturnType()` carries the union.
#[test]
fn test_spl_iterator_return_types_php86() {
    let out = compile_and_run(
        r#"<?php
function describe(ReflectionMethod $method): string {
    return ($method->hasTentativeReturnType() ? 't' : '-')
        . (string) $method->getTentativeReturnType();
}
echo describe(new ReflectionMethod('DirectoryIterator', 'key')), "\n";
echo describe(new ReflectionMethod('DirectoryIterator', 'current')), "\n";
echo describe(new ReflectionMethod('FilesystemIterator', 'key')), "\n";
echo describe(new ReflectionMethod('FilesystemIterator', 'current')), "\n";
echo describe(new ReflectionMethod('SplFileObject', 'current')), "\n";
echo describe(new ReflectionMethod('SplFileObject', 'key')), "\n";
"#,
    );
    assert_eq!(
        out,
        "tstring|int\ntSplFileInfo|static|string\ntstring\ntSplFileInfo|static|string\ntarray|string|false\ntint\n"
    );
}
