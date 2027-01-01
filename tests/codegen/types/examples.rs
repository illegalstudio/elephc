//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of types examples, including example functions compiles and runs.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Uses checked-in example PHP fixtures through include_str! in addition to inline native-output assertions.

use super::*;

/// Compiles and runs the checked-in `examples/functions/main.php` fixture and asserts stdout contains
/// the expected function outputs including `my_abs`, `my_max`, `clamp`, `gcd`, power, `describe`,
/// `add_ten`, `profile` (named args), `str_repeat` (named args), etc.
#[test]
fn test_example_functions_compiles_and_runs() {
    let out = compile_and_run(include_str!("../../../examples/functions/main.php"));
    assert_eq!(
        out,
        "my_abs(-42) = 42\nmy_max(3, 7) = 7\nclamp(15, 0, 10) = 10\ngcd(48, 18) = 6\n2^10 = 1024\ndescribe(42) = integer:42\ndescribe(null) = NULL:null\nadd_ten() = 20\nprofile(age: 30, name: \"Ada\") = Ada:30\nprofile(..., name: \"Lin\") = Lin:31\nstr_repeat(times: 3, string: \"ha\") = hahaha\nstr_repeat(..., times: 3) = hahaha\n",
    );
}

/// Compiles and runs `examples/class-typed-boundaries/main.php`: `mixed` and `object|null`
/// values reaching class-typed returns, parameters and properties, accepted or rejected with
/// PHP's runtime `TypeError`.
#[test]
fn test_example_class_typed_boundaries_compiles_and_runs() {
    let out = compile_and_run(include_str!("../../../examples/class-typed-boundaries/main.php"));
    assert_eq!(
        out,
        "a\nTimerQueue::extractRaw(): Return value must be of type ?Timer, string returned\nb\nCannot assign ArrayObject to property Scheduler::$next of type ?Timer\ntimer c\ndescribe(): Argument #1 ($timer) must be of type Timer, int given\n",
    );
}

/// Compiles and runs `examples/array-typed-parameters/main.php`: `mixed` values from decoded
/// JSON and untyped constructor parameters reaching `array`, `?array`, `iterable` and `?Throwable`
/// parameters and an `array` return, accepted or rejected with PHP's runtime `TypeError`.
#[test]
fn test_example_array_typed_parameters_compiles_and_runs() {
    let out = compile_and_run(include_str!("../../../examples/array-typed-parameters/main.php"));
    assert_eq!(
        out,
        "9\nfast, native\nuntagged\naverage(): Argument #1 ($values) must be of type array, string given\nweekly 27 stale cache\nReport::__construct(): Argument #1 ($rows) must be of type array, string given\nException::__construct(): Argument #3 ($previous) must be of type ?Throwable, string given\n[x][y] [fast][native]\njoinAll(): Argument #1 ($items) must be of type Traversable|array, int given\njoinAll(): Argument #1 ($items) must be of type Traversable|array, string given\ndecodeList(): Return value must be of type array, false returned\n",
    );
}
