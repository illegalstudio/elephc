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

/// Compiles and runs `examples/parameter-type-checks/main.php`: runtime-typed arguments bound
/// to nullable, union, class, `iterable` and variadic parameters through callables and directly.
#[test]
fn test_example_parameter_type_checks_compiles_and_runs() {
    let out = compile_and_run(include_str!("../../../examples/parameter-type-checks/main.php"));
    assert_eq!(
        out,
        concat!(
            "resize: 640 px\n",
            "resize: auto 3\n",
            "resize: Handlers::resize(): Argument #1 ($width) must be of type ?int, string given\n",
            "tag: fast+2+1.5\n",
            "tag: Handlers::tag(): Argument #2 must be of type string, array given\n",
            "pay: 250 cents\n",
            "pay: Handlers::pay(): Argument #1 ($amount) must be of type Money, int given\n",
            "each: sum 3\n",
            "each: Handlers::each(): Argument #1 ($items) must be of type Traversable|array, string given\n",
            "640 px fast+2+1.5\n",
        ),
    );
}

/// Compiles and runs `examples/array-typed-parameters/main.php`: `mixed` values from decoded
/// JSON and untyped constructor parameters reaching `array`, `?array` and `?Throwable`
/// parameters, accepted or rejected with PHP's runtime `TypeError`.
#[test]
fn test_example_array_typed_parameters_compiles_and_runs() {
    let out = compile_and_run(include_str!("../../../examples/array-typed-parameters/main.php"));
    assert_eq!(
        out,
        "9\nfast, native\nuntagged\naverage(): Argument #1 ($values) must be of type array, string given\nweekly 27 stale cache\nReport::__construct(): Argument #1 ($rows) must be of type array, string given\nException::__construct(): Argument #3 ($previous) must be of type ?Throwable, string given\n",
    );
}
