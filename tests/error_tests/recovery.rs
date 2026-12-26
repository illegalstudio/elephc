//! Purpose:
//! Integration or regression tests for diagnostic coverage of recovery, including parser recovery
//! collects multiple errors, parser block recovery collects multiple errors, type checker recovery
//! collects multiple errors, failed-assignment targets not cascading into `Undefined variable`, and
//! function-body errors raised from a top-level call, a callback or a first-class callable
//! surviving the stale initial-error filter, and class members that fail to parse being reported
//! once without cascading into the rest of the class.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Invalid PHP snippets are checked through shared diagnostic helpers for messages, spans, and recovery behavior.

use super::*;

/// Runs full type checking and returns every emitted diagnostic message.
fn checker_error_messages(src: &str) -> Vec<String> {
    check_source_full(src)
        .expect_err("expected source to fail type checking")
        .flatten()
        .iter()
        .map(|error| error.message.clone())
        .collect()
}

/// Verifies the parser collects multiple errors from malformed PHP with sequential
/// `echo ;` statements missing expressions. Uses `tokenize` + `parse_with_recovery`
/// to confirm at least 2 parse errors are reported.
#[test]
fn test_parser_recovery_collects_multiple_errors() {
    let tokens = tokenize("<?php echo ; echo ;").unwrap();
    let errors = parse_with_recovery(&tokens).unwrap_err();
    assert!(errors.len() >= 2, "expected multiple parse errors, got {:?}", errors);
}

/// Verifies the parser collects multiple errors inside a function block with sequential
/// `echo ;` statements missing expressions. Uses `parse` (not `parse_with_recovery`)
/// to confirm the flattened error list contains at least 2 parse errors.
#[test]
fn test_parser_block_recovery_collects_multiple_errors() {
    let tokens = tokenize("<?php function foo() { echo ; echo ; }").unwrap();
    let error = parse(&tokens).unwrap_err();
    assert!(
        error.flatten().len() >= 2,
        "expected multiple parse errors in block, got {:?}",
        error.flatten(),
    );
}

/// Verifies the type checker collects multiple errors when referencing undefined
/// variables across consecutive `echo` statements. Uses `check_source_full` to confirm
/// at least 2 checker errors are reported with their messages.
#[test]
fn test_type_checker_recovery_collects_multiple_errors() {
    let error = check_source_full("<?php strlen(); strlen();").unwrap_err();
    let all = error.flatten();
    assert!(
        all.len() >= 2,
        "expected multiple checker errors, got {:?}",
        all.iter().map(|error| error.message.clone()).collect::<Vec<_>>(),
    );
}

/// Verifies the type checker collects multiple early-errors from duplicate interface
/// names and duplicate extern function signatures in the same source. Uses
/// `check_source_full` to confirm at least 2 errors are reported with their messages.
#[test]
fn test_type_checker_recovery_collects_multiple_early_errors() {
    let error = check_source_full(
        "<?php interface A {} interface A {} extern function foo(): int; extern function foo(): int;",
    )
    .unwrap_err();
    let all = error.flatten();
    assert!(
        all.len() >= 2,
        "expected multiple early checker errors, got {:?}",
        all.iter().map(|error| error.message.clone()).collect::<Vec<_>>(),
    );
}

/// Verifies the type checker collects multiple method return type mismatch errors from
/// two methods in the same class that return an integer where string is expected. Uses
/// `check_source_full` to confirm at least 2 errors are reported with their messages.
#[test]
fn test_type_checker_recovery_collects_multiple_method_return_errors() {
    let error = check_source_full(
        "<?php class Demo { public function one(): string { return 1; } public function two(): string { return 2; } }",
    )
    .unwrap_err();
    let all = error.flatten();
    assert!(
        all.len() >= 2,
        "expected multiple method return errors, got {:?}",
        all.iter().map(|error| error.message.clone()).collect::<Vec<_>>(),
    );
}

/// Regression for #597: when an assignment's RHS fails to type-check, the checker must
/// still register the target so a later use does not cascade into a misleading
/// `Undefined variable` diagnostic. The exact issue repro must emit only the real RHS
/// error (the spread diagnostic), and nothing about the assigned `$s`.
#[test]
fn test_failed_assignment_target_no_undefined_cascade() {
    let messages =
        checker_error_messages("<?php $x = 5; $s = [...$x]; echo count($s);");
    assert_eq!(
        messages.len(),
        1,
        "expected exactly one diagnostic, got {:?}",
        messages,
    );
    assert!(
        messages[0].contains("Spread operator requires an array"),
        "expected the spread diagnostic, got {:?}",
        messages,
    );
    assert!(
        !messages.iter().any(|message| message.contains("Undefined variable")),
        "failed-assignment target must not cascade into Undefined variable, got {:?}",
        messages,
    );
}

/// Regression for #597: a single failed assignment followed by many uses of the target
/// must emit exactly one diagnostic (the real RHS error), not one per later use. Exercises
/// several downstream forms (count, index, var_dump, reassignment) to prove the poisoned
/// `mixed` target is accepted silently rather than producing spurious type errors.
#[test]
fn test_failed_assignment_many_uses_single_error() {
    let messages = checker_error_messages(
        "<?php $x = 5; $s = [...$x]; echo count($s); echo $s[0]; var_dump($s); $y = $s;",
    );
    assert_eq!(
        messages.len(),
        1,
        "one bad assignment with many later uses must emit exactly one error, got {:?}",
        messages,
    );
    assert!(
        messages[0].contains("Spread operator requires an array"),
        "expected the spread diagnostic, got {:?}",
        messages,
    );
}

/// Regression for #597: recovering a failed-assignment target must not turn the assigned
/// `$s` into a compile error. Undefined reads are runtime warnings in PHP 8, so the spread
/// error is the only static diagnostic here.
#[test]
fn test_failed_assignment_preserves_later_real_undefined() {
    let messages = checker_error_messages(
        "<?php $x = 5; $s = [...$x]; echo count($s); echo $undefined_for_real;",
    );
    assert_eq!(
        messages.len(),
        1,
        "expected only the spread error, got {:?}",
        messages,
    );
    assert!(
        messages.iter().any(|message| message.contains("Spread operator requires an array")),
        "expected the spread diagnostic, got {:?}",
        messages,
    );
    assert!(
        !messages.iter().any(|message| message.contains("Undefined variable: $s")),
        "the recovered target must not be reported as undefined, got {:?}",
        messages,
    );
}

/// Regression for #597: a typed local declaration whose initializer fails to type-check binds
/// the target as unknown for recovery, so later uses do not cascade. Only the real RHS error is
/// reported.
#[test]
fn test_failed_typed_assignment_no_undefined_cascade() {
    let messages =
        checker_error_messages("<?php $x = 5; int $s = [...$x]; echo count($s); echo $s;");
    assert_eq!(
        messages.len(),
        1,
        "a failed typed assignment must emit exactly one error, got {:?}",
        messages,
    );
    assert!(
        messages[0].contains("Spread operator requires an array"),
        "expected the spread diagnostic, got {:?}",
        messages,
    );
}

/// Regression for #597: a typed local whose initializer has an incompatible type is poisoned as
/// unknown, preventing a later consumer from producing a second diagnostic based on the rejected
/// declaration.
#[test]
fn test_failed_typed_assignment_mismatch_no_follow_on_error() {
    let messages = checker_error_messages("<?php int $s = \"bad\"; echo count($s);");
    assert_eq!(
        messages.len(),
        1,
        "a typed-assignment mismatch must not trigger follow-on errors, got {:?}",
        messages,
    );
    assert!(
        messages[0].contains("cannot initialize $s as int with string"),
        "expected the typed-assignment diagnostic, got {:?}",
        messages,
    );
}

/// Regression for #597: list destructuring is also a local-binding assignment. A non-array RHS
/// must report its own diagnostic while every newly named target remains usable for recovery.
#[test]
fn test_failed_list_unpack_targets_no_undefined_cascade() {
    let messages =
        checker_error_messages("<?php [$a, $b] = 42; echo count($a); echo $b;");
    assert_eq!(
        messages.len(),
        1,
        "failed list unpacking must emit only its RHS-shape error, got {:?}",
        messages,
    );
    assert!(
        messages[0].contains("List unpacking requires an array"),
        "expected the list-unpacking diagnostic, got {:?}",
        messages,
    );
}

/// Regression for #597: if list destructuring cannot infer its RHS at all, all targets are still
/// bound for recovery and only the genuinely undefined source variable is diagnosed.
#[test]
fn test_failed_list_unpack_inference_targets_no_undefined_cascade() {
    let messages =
        checker_error_messages("<?php [$a, $b] = $missing; echo count($a); echo $b;");
    assert_eq!(
        messages,
        vec!["List unpacking requires an array on the right-hand side".to_string()],
        "failed list-unpack inference must not leave either target undefined",
    );
}

/// Regression for #597: a failed reference assignment still names its target. Poisoning an
/// unbound target prevents the undefined source diagnostic from cascading to later target reads.
#[test]
fn test_failed_reference_assignment_target_no_undefined_cascade() {
    let messages =
        checker_error_messages("<?php $target =& $missing; echo count($target);");
    assert_eq!(
        messages,
        vec!["Undefined variable: $missing".to_string()],
        "failed reference assignment must not leave its target undefined",
    );
}

/// Regression for #597: a static local whose initializer fails must still be present in the local
/// recovery environment, so later reads in the same function do not add undefined-variable noise.
#[test]
fn test_failed_static_local_target_no_undefined_cascade() {
    let messages = checker_error_messages(
        "<?php function f(int $x): void { static $s = [...$x]; echo count($s); }",
    );
    assert_eq!(
        messages.len(),
        1,
        "failed static-local initialization must emit only the RHS error, got {:?}",
        messages,
    );
    assert!(
        messages[0].contains("Spread operator requires an array"),
        "expected the spread diagnostic, got {:?}",
        messages,
    );
}

/// Control for #597: a valid spread assignment must still type-check cleanly, proving the
/// error-recovery poisoning never fires for well-typed initializers.
#[test]
fn test_valid_spread_assignment_still_compiles() {
    assert!(
        check_source("<?php $x = [1, 2, 3]; $s = [...$x]; echo count($s);").is_ok(),
        "a valid spread assignment must type-check without recovery poisoning",
    );
}

/// Regression for #597: a failed top-level assignment target must not leak into a method-local
/// scope that happens to reuse the same name. Only the real RHS error may be reported.
#[test]
fn test_failed_top_level_assignment_does_not_poison_method_local() {
    let messages = checker_error_messages(
        "<?php $x = 5; $s = [...$x]; class C { public function f(): int { $s = 5; return $s; } }",
    );
    assert_eq!(
        messages.len(),
        1,
        "a poisoned top-level target must not leak into a same-named method local, got {:?}",
        messages,
    );
    assert!(
        messages[0].contains("Spread operator requires an array"),
        "expected the spread diagnostic, got {:?}",
        messages,
    );
}

/// Verifies method locals are isolated from ordinary top-level locals even when the top-level
/// binding is valid. Reusing a name with a different type must not cause a false reassignment or
/// return-type error inside the method.
#[test]
fn test_top_level_local_does_not_seed_method_scope() {
    assert!(
        check_source(
            "<?php $value = \"top\"; class C { public function f(): int { $value = 5; return $value; } }",
        )
        .is_ok(),
        "ordinary top-level locals must not participate in method-local type merging",
    );
}

/// Verifies PHP's scope boundary directly: a method cannot read an ordinary top-level local unless
/// it declares that name global, so the checker must report the method-local read as undefined.
#[test]
fn test_method_cannot_read_top_level_local_without_global() {
    let messages = checker_error_messages(
        "<?php $value = 5; class C { public function f(): int { return $value; } }",
    );
    assert!(
        messages.iter().any(|message| message.contains("got null")),
        "the method-local read must remain null rather than resolve the top-level int, got {:?}",
        messages,
    );
}

/// Verifies the method-scope isolation keeps PHP's explicit `global` escape hatch. The method
/// resolves the final top-level type even when that binding is introduced by the program's last
/// statement.
#[test]
fn test_method_global_declaration_uses_final_top_level_environment() {
    assert!(
        check_source(
            "<?php class C { public function f(): string { global $value; return $value; } } $value = \"ok\";",
        )
        .is_ok(),
        "explicit global declarations must resolve final top-level bindings",
    );
}

/// A body error raised while a top-level call resolves the function is reported once, although
/// the driver drops `Cannot index non-array` as stale when the final top-level pass is clean:
/// no later pass walks the failed body again, and the program compiled into a binary that
/// crashed at run time.
#[test]
fn test_function_body_index_error_from_top_level_call_is_reported() {
    let messages = checker_error_messages(
        "<?php function h(int $n) { $x = 5; return $x[0]; } var_dump(h(1));",
    );
    assert_eq!(
        messages.iter().filter(|message| *message == "Cannot index non-array").count(),
        1,
        "{:?}",
        messages
    );
}

/// An undefined property read inside a function called from the top level is refused like the
/// same read at the top level, instead of being dropped as a stale initial error and reaching
/// the backend.
#[test]
fn test_function_body_undefined_property_from_top_level_call_is_reported() {
    expect_error(
        "<?php class P { public $a = 1; } function f(P $p) { return $p->nope; } echo f(new P);",
        "Undefined property: P::nope",
    );
}

/// The same body errors are reported when the function declares no parameter types: its body
/// is walked again at its next call in the final pass, from that call's argument types.
#[test]
fn test_untyped_function_body_errors_from_top_level_call_are_reported() {
    let messages = checker_error_messages(
        "<?php function h($n) { $x = 5; return $x[0] + $n; } var_dump(h(1));",
    );
    assert_eq!(
        messages.iter().filter(|message| *message == "Cannot index non-array").count(),
        1,
        "{:?}",
        messages
    );
    expect_error(
        "<?php class P { public $a = 1; } function f($p) { return $p->nope; } echo f(new P);",
        "Undefined property: P::nope",
    );
}

/// A function that indexes the return of a helper is accepted when the helper's return was
/// stale in the first pass: the helper returns a static property that a later top-level
/// statement assigns an array, and the re-walk refreshes the helper before reading its return.
#[test]
fn test_rewalk_refreshes_helper_return_built_from_late_static_property() {
    expect_no_error(
        "<?php function a(int $n) { return b($n)[0]; } function b(int $n) { return C::$v; } class C { public static $v; } echo a(1); C::$v = [9];",
    );
    expect_no_error(
        "<?php function a($n) { return b($n)[0]; } function b($n) { return C::$v; } class C { public static $v; } echo a(1); C::$v = [9];",
    );
}

/// A body error of an untyped function is reported once when the program reaches the function
/// only through a callback or a first-class callable, also after such a call failed on its
/// arity before walking the body. The string-callback check discarded the
/// failed walk's errors, and the other paths read the provisional signature that walk left
/// instead of walking the body again in the final pass, so each program compiled a body that
/// `f(1)` refuses.
#[test]
fn test_untyped_function_body_error_reached_through_callbacks_is_reported() {
    let f = "function f($n) { $x = 5; return $x[0] + $n; }";
    let c = "function c($a, $b) { $x = 5; return $x[0] + $a - $b; }";
    let programs = [
        format!("<?php {f} print_r(array_map('f', [1, 2]));"),
        format!("<?php {f} print_r(array_filter([1, 2], 'f'));"),
        format!("<?php {c} $a = [3, 1]; usort($a, 'c'); print_r($a);"),
        format!("<?php {f} $h = f(...); var_dump($h(1));"),
        format!("<?php {f} print_r(array_map(f(...), [1, 2]));"),
        format!("<?php {f} var_dump(call_user_func('f', 1));"),
        format!("<?php {f} var_dump(call_user_func_array('f', [1]));"),
        format!("<?php {f} $a = [1]; var_dump(call_user_func_array('f', $a));"),
        format!("<?php {f} $a = ['n' => 1]; var_dump(call_user_func_array('f', $a));"),
        format!("<?php {f} $a = [0 => 1]; var_dump(call_user_func_array('f', $a));"),
        "<?php function f(&$n) { $x = 5; return $x[0] + $n; } $a = [1]; \
            var_dump(call_user_func_array('f', $a));"
            .to_string(),
        "<?php function f($n, &$r) { $x = 5; return $x[0] + $n; } $a = [[1], 2]; \
            var_dump(call_user_func_array('f', $a));"
            .to_string(),
        "<?php function f($n, $m) { $x = 5; return $x[0] + $n; } $a = [1, 'x']; \
            var_dump(call_user_func_array('f', $a));"
            .to_string(),
        format!("<?php {f} $a = []; var_dump(call_user_func_array('f', $a));"),
        format!("<?php {f} $a = [1]; var_dump(call_user_func_array(f(...), $a));"),
        format!("<?php {f} $h = f(...); $a = [1]; var_dump(call_user_func_array($h, $a));"),
        format!(
            "<?php {f} function arr(): array {{ return [1]; }} \
             var_dump(call_user_func_array('f', arr()));"
        ),
        format!(
            "<?php {f} function box(): mixed {{ return [1]; }} \
             var_dump(call_user_func_array('f', box()));"
        ),
        format!(
            "<?php {f} function arr(): array {{ return [1]; }} $a = arr(); \
             var_dump(call_user_func('f', ...$a));"
        ),
        format!(
            "<?php {f} function arr(): array {{ return [1]; }} $a = arr(); \
             var_dump(call_user_func(f(...), ...$a));"
        ),
        format!(
            "<?php {f} function arr(): array {{ return [1]; }} $a = arr(); $h = f(...); \
             var_dump(call_user_func($h, ...$a));"
        ),
        format!(
            "<?php {f} function src(): array<int>|array<string, int> {{ return [1]; }} \
             $a = src(); var_dump(call_user_func('f', ...$a));"
        ),
        format!("<?php {f} var_dump(call_user_func('f', 1, 2)); echo f(1);"),
        format!("<?php {f} $h = f(...); var_dump($h(1, 2)); echo f(1);"),
        "<?php function id<T>(T $x) { $a = 5; return $a[0]; } \
            print_r(array_map('id', [1, 2])); echo id(1);"
            .to_string(),
        format!("<?php {f} function w($n) {{ return array_map('f', [$n]); }} print_r(w(1));"),
    ];
    for program in &programs {
        let messages = checker_error_messages(program);
        assert_eq!(
            messages.iter().filter(|message| *message == "Cannot index non-array").count(),
            1,
            "{}: {:?}",
            program,
            messages
        );
    }
}

/// A callback whose first walk failed only on a helper's stale return is accepted: the helper
/// returns a static property that a later top-level statement assigns an array, and the
/// final-pass walk at the callback refreshes the helper before reading its return.
#[test]
fn test_callback_rewalk_refreshes_helper_return_built_from_late_static_property() {
    let helpers = "function a($n) { return b($n)[0] + $n; } \
        function b($n) { return C::$v; } class C { public static $v; }";
    for call in [
        "print_r(array_map('a', [1]));",
        "print_r(array_map(a(...), [1]));",
        "var_dump(call_user_func('a', 1));",
        "var_dump(call_user_func_array('a', [1]));",
        "$h = a(...); var_dump($h(1));",
        "$xs = [1]; var_dump(call_user_func_array('a', $xs));",
        "$xs = ['n' => 1]; var_dump(call_user_func_array('a', $xs));",
        "$xs = [1]; var_dump(call_user_func_array(a(...), $xs));",
        "$h = a(...); $xs = [1]; var_dump(call_user_func_array($h, $xs));",
        "function arr(): array { return [1]; } var_dump(call_user_func_array('a', arr()));",
        "function arr(): array { return [1]; } $xs = arr(); var_dump(call_user_func('a', ...$xs));",
        "function arr(): array { return [1]; } $xs = arr(); \
         var_dump(call_user_func(a(...), ...$xs));",
        "function src(): array<int>|array<string, int> { return [1]; } $xs = src(); \
         var_dump(call_user_func('a', ...$xs));",
    ] {
        expect_no_error(&format!("<?php {helpers} {call} C::$v = [9];"));
    }
    expect_no_error(
        "<?php function f(&$n) { return C::$v[0] + $n; } class C { public static $v; } \
         $a = [1]; var_dump(call_user_func_array('f', $a)); C::$v = [9];",
    );
}

/// A call reached under the eval barrier does not consume the re-walk of a failed untyped body:
/// that call resolves to `mixed` without walking the body, so the body is walked again at the
/// next call outside the barrier and its error is reported once.
#[test]
fn test_failed_body_rewalk_survives_calls_under_eval_barrier() {
    for call in ["array_map('f', [1]);", "call_user_func('f', 1);", "f(1);"] {
        let program = format!(
            "<?php function f($n) {{ $x = 5; return $x[0] + $n; }} \
             function outer() {{ $bad = C::$v[0]; eval(\"\"); {call} return $bad; }} \
             class C {{ public static $v; }} echo outer(); C::$v = [9]; echo f(1);"
        );
        let messages = checker_error_messages(&program);
        assert_eq!(
            messages.iter().filter(|message| *message == "Cannot index non-array").count(),
            1,
            "{}: {:?}",
            program,
            messages
        );
    }
}

/// A variable argument list does not decide whether an untyped defaulted parameter holds its
/// default or a list value, so a failed body with one is not re-walked over the list and a
/// valid body stays accepted: the re-walk bound `$m = [1]` to the list's `int` and reported
/// `$m[0]` once the stale static property error had cleared.
#[test]
fn test_variable_list_rewalk_skips_untyped_defaulted_parameters() {
    for program in [
        "<?php function f(&$r, $m = [1]) { return C::$v[0] + $m[0]; } \
         class C { public static $v; } $a = [1]; \
         var_dump(call_user_func_array('f', $a)); C::$v = [9];",
        "<?php function f($m = [1]) { return C::$v[0] + $m[0]; } \
         class C { public static $v; } \
         function src(): array<int>|array<float> { return [1]; } $a = src(); \
         var_dump(call_user_func('f', ...$a)); C::$v = [9];",
        "<?php function f($n = 0, &$r) { return $n[0]; } $a = [[1], 2]; \
         var_dump(call_user_func_array('f', $a));",
    ] {
        expect_no_error(program);
    }
}

/// `call_user_func_array` over a variable list binds every untyped by-value parameter, the
/// variadic tail included, to the list's value type, so a body that indexes it stays accepted
/// when the re-walk runs from it: beside a by-reference parameter (whose first walk bound the
/// by-value one to `int`), for a `mixed` list, for an empty list, and for a variadic tail that
/// a spread of the list would have typed `array<int>`; a `call_user_func` spread of a union of
/// array shapes, which the spread binder refuses, is accepted as well.
#[test]
fn test_call_user_func_array_variable_list_rewalk_accepts_valid_body() {
    for program in [
        "<?php function f($n) { return $n[0]; } $a = [[1], [2]]; \
         var_dump(call_user_func_array('f', $a));",
        "<?php function f($n, &$r) { return $n[0]; } $a = [[1], [2]]; \
         var_dump(call_user_func_array('f', $a));",
        "<?php function f($n) { return $n[0]; } $a = [1, 'x']; \
         var_dump(call_user_func_array('f', $a));",
        "<?php function f($n) { return $n[0]; } $a = []; \
         var_dump(call_user_func_array('f', $a));",
        "<?php function f($n, ...$rest) { return $rest[0][0]; } $a = [[1], [2]]; \
         var_dump(call_user_func_array('f', $a));",
        "<?php function f(&$r, ...$rest) { return $rest[0][0]; } $a = [0, [1]]; \
         var_dump(call_user_func_array('f', $a));",
        "<?php function f($n, &$r, ...$rest) { return $n[0]; } $a = [[1], [2], [3]]; \
         var_dump(call_user_func_array('f', $a));",
        "<?php function f($n) { return $n + 1; } \
         function src(): array<int>|array<string, int> { return [1]; } $a = src(); \
         var_dump(call_user_func('f', ...$a));",
        "<?php function f($n) { return $n + 1; } \
         function src(): array<int>|array<float> { return [1]; } $a = src(); \
         var_dump(call_user_func('f', ...$a));",
        "<?php function f($n) { return $n[0]; } \
         function src(): array<int>|array<string> { return [1]; } $a = src(); \
         var_dump(call_user_func('f', ...$a));",
    ] {
        expect_no_error(program);
    }
}

/// A `call_user_func` spread of a union of array shapes whose value types differ binds the
/// untyped parameter to the union of those value types, as a packed `array<int|float>` does,
/// so indexing an `int|float` parameter is reported once. Joining the differing value types
/// to `mixed` accepted the body, and the final pass then dropped the first walk's error.
#[test]
fn test_union_spread_rewalk_binds_union_of_differing_value_types() {
    let f = "function f($n) { return $n[0]; } \
        function src(): array<int>|array<float> { return [1]; } $a = src();";
    for call in [
        "var_dump(call_user_func('f', ...$a));",
        "var_dump(call_user_func(f(...), ...$a));",
        "$h = f(...); var_dump(call_user_func($h, ...$a));",
    ] {
        let program = format!("<?php {f} {call}");
        let messages = checker_error_messages(&program);
        assert_eq!(
            messages,
            vec!["Cannot index non-array".to_string()],
            "{}",
            program
        );
    }
}

/// A variadic callback whose first walk failed only on a helper's stale return is accepted: the
/// failed body is walked again, refreshing the helper, before the descriptor promotion of its
/// variadic collector re-resolves the signature from the provisional one.
#[test]
fn test_variadic_callback_rewalk_runs_before_descriptor_promotion() {
    expect_no_error(
        "<?php function f(...$n) { return g()[0]; } function g() { return C::$v; } \
         class C { public static $v; } var_dump(call_user_func('f', 1)); C::$v = [9];",
    );
}

/// Parses `src` and returns every parse error message, in order.
fn parse_error_messages(src: &str) -> Vec<String> {
    let tokens = tokenize(src).unwrap();
    parse(&tokens)
        .expect_err("expected source to fail parsing")
        .flatten()
        .iter()
        .map(|error| error.message.clone())
        .collect()
}

/// A promoted parameter's `null` default on a type that rejects null is a single error, as in
/// php 8.5 (`Fatal error: Cannot use null as default value for parameter $s of type string`).
/// It used to cascade: recovery resumed inside the constructor, so its `{}` and the class's `}`
/// were also reported as unexpected tokens.
#[test]
fn test_promoted_null_default_error_does_not_cascade() {
    for (src, expected) in [
        (
            "<?php class A { public function __construct(public string $s = null) {} }\necho 1;",
            "Cannot use null as default value for parameter $s of type string",
        ),
        (
            "<?php class A {\n  public function __construct(public string $s = null, public int $i = 1) {}\n  public function m() {}\n}\necho 1;",
            "Cannot use null as default value for parameter $s of type string",
        ),
        (
            "<?php $o = new class { public function __construct(public int $i = null) {} };\necho 1;",
            "Cannot use null as default value for parameter $i of type int",
        ),
        (
            "<?php enum E { case A; public function __construct(public int $i = null) {} }",
            "Cannot use null as default value for parameter $i of type int",
        ),
    ] {
        assert_eq!(parse_error_messages(src), vec![expected.to_string()], "source: {}", src);
    }
}

/// A member that fails to parse is skipped to its end: errors in two members of one class, or
/// in an interface member and a later statement, are each reported once, with nothing between.
#[test]
fn test_class_member_recovery_reports_each_member_error_once() {
    assert_eq!(
        parse_error_messages(
            "<?php class A {\n  public function __construct(public string $s = null) {}\n  public $p { get => 1; }\n  public function __construct(public array $a = null) { echo 1; }\n}",
        ),
        vec![
            "Cannot use null as default value for parameter $s of type string".to_string(),
            "Cannot use null as default value for parameter $a of type array".to_string(),
        ],
    );
    assert_eq!(
        parse_error_messages(
            "<?php interface I {\n  public function m(public int $x);\n  public function n();\n}\necho ;",
        ),
        vec![
            "Cannot declare promoted property outside a constructor".to_string(),
            "Unexpected token: Semicolon".to_string(),
        ],
    );
}

/// An unbalanced `(` or `[` inside a method body does not stretch the skip past that body's `}`:
/// the next member is still parsed, so its own error is reported too.
#[test]
fn test_class_member_recovery_stops_at_body_with_unclosed_delimiter() {
    for opener in ["(", "["] {
        let src = format!(
            "<?php class A {{ function one() {{ echo {opener}; }} function two(public int $x) {{}} }}"
        );
        let messages = parse_error_messages(&src);
        assert_eq!(messages.len(), 2, "source: {src}, got {messages:?}");
        assert_eq!(
            messages[1], "Cannot declare promoted property outside a constructor",
            "source: {src}, got {messages:?}"
        );
    }
}

/// A `{` inside a property or constant initializer (a `match`) does not end the skipped member:
/// the skip goes on to the declaration's `;`, so that `;` is not reported as a stray member, and
/// the next member's own error is still reported. A hook block after a default, even an empty or
/// misspelled one, still ends the member, and so does a `match` followed directly by a member.
#[test]
fn test_class_member_recovery_skips_braces_inside_initializers() {
    assert_eq!(
        parse_error_messages(
            "<?php class A { static const X = match (1) { default => 1 }; public function f() {} }",
        ),
        vec!["Cannot use the static modifier on a class constant".to_string()],
    );
    for src in [
        "<?php class A { public static readonly int $p = match (1) { default => 1 }; function two(public int $x) {} }",
        "<?php class A { public static readonly int $p = 1 { get => 2; } function two(public int $x) {} }",
        "<?php class A { public static readonly int $p = match (1) { default => 1 } + 1; function two(public int $x) {} }",
        "<?php class A { public static readonly int $p = match (1) { default => 1 } function two(public int $x) {} }",
    ] {
        assert_eq!(
            parse_error_messages(src),
            vec![
                "Static properties cannot be readonly".to_string(),
                "Cannot declare promoted property outside a constructor".to_string(),
            ],
            "source: {src}",
        );
    }
    for src in [
        "<?php class A { public int $p = 1 {} function two(public int $x) {} }",
        "<?php class A { public int $p = 1 { gte => 2; } function two(public int $x) {} }",
        "<?php class A { public int $p = 1 {} #[A] public function two(public int $x) {} }",
    ] {
        let messages = parse_error_messages(src);
        assert_eq!(messages.len(), 2, "source: {src}, got {messages:?}");
        assert_eq!(
            messages[1], "Cannot declare promoted property outside a constructor",
            "source: {src}, got {messages:?}"
        );
    }
}

/// A misplaced or repeated member modifier is one error: recovery resumes after the member, so
/// the constant's `=` and the class's `}` are not reported as follow-up errors (#2501, #2502).
#[test]
fn test_member_modifier_errors_do_not_cascade() {
    for (src, message) in [
        (
            "<?php class A { static const X = 1; }\necho A::X, \"\\n\";",
            "Cannot use the static modifier on a class constant",
        ),
        (
            "<?php class A { readonly const X = 1; }",
            "Cannot use the readonly modifier on a class constant",
        ),
        (
            "<?php class A { abstract const X = 1; }",
            "Cannot use the abstract modifier on a class constant",
        ),
        (
            "<?php class A { public public $p; }",
            "Multiple access type modifiers are not allowed",
        ),
    ] {
        assert_eq!(parse_error_messages(src), vec![message.to_string()], "source: {src}");
    }
}

/// An error in an inferred function body is reported once when the first call to the function
/// sits in a loop or behind `function_exists()`. Both infer the call with errors discarded
/// before checking it, and the failed walk used to leave a provisional `int` return type for the
/// checked call to read, so the program compiled and printed `0`.
#[test]
fn test_body_error_survives_speculative_call_inference() {
    let helpers = "function ns(string ...$r) { return json_encode($r); } \
        function go() { return ns('a', 5); }";
    for call in [
        "echo go();",
        "foreach ([1] as $x) echo go();",
        "for ($i = 0; $i < 1; $i++) { echo go(); }",
        "$i = 0; while ($i < 1) { echo go(); $i++; }",
        "do { $s = go(); } while (false); echo $s;",
        "while (go() === '') { echo 1; }",
        "foreach ([1] as $x) { foreach ([2] as $y) { echo go(); } }",
        "foreach ([1] as $x) { eval('$z = 1;'); echo go(); }",
        "function outer() { foreach ([1] as $x) { $s = go(); } return $s; } echo outer();",
        "class K { function m() { foreach ([1] as $x) { echo go(); } } } (new K)->m();",
        "if (function_exists('go')) { echo go(); }",
        "if (function_exists('go')) { foreach ([1] as $x) echo go(); }",
    ] {
        let messages = checker_error_messages(&format!("<?php {helpers} {call}"));
        assert_eq!(
            messages,
            ["Function 'ns' variadic parameter $r expects string, got int"],
            "{call}"
        );
    }
}

/// A refused argument is also reported when the function declares its return type. The body used to
/// compile with the raw argument in the callee's typed slot, so `go()` printed corrupt memory.
#[test]
fn test_refused_argument_survives_speculation_with_declared_return() {
    for (helper, call, expected) in [
        (
            "function ns(string ...$r) { return json_encode($r); }",
            "function go(): string { return ns('a', 5); }",
            "Function 'ns' variadic parameter $r expects string, got int",
        ),
        (
            "function ns(int ...$r) { return json_encode($r); }",
            "function go(): string { return ns(1, 2.5); }",
            "Function 'ns' variadic parameter $r expects int, got float",
        ),
        (
            "function ns(int $r) { return $r; }",
            "function go(): int { return ns('abc'); }",
            "Function 'ns' parameter $r expects int, got string",
        ),
    ] {
        let messages =
            checker_error_messages(&format!("<?php {helper} {call} foreach ([1] as $x) echo go();"));
        assert_eq!(messages.len(), 1, "{call}: {messages:?}");
        assert!(messages[0].starts_with(expected), "{call}: {messages:?}");
    }
}

/// A chain of failing functions that call each other from loops is walked again at each level
/// without the work exploding, and the error is reported once.
#[test]
fn test_body_error_through_nested_loop_calls_is_reported_once() {
    let mut source = String::from(
        "<?php function ns(string ...$r) { return json_encode($r); } \
         function f0() { return ns('a', 5); }",
    );
    for level in 1..6 {
        source.push_str(&format!(
            " function f{level}() {{ $o = ''; foreach ([1] as $x) {{ $o .= f{}(); }} return $o; }}",
            level - 1
        ));
    }
    source.push_str(" foreach ([1] as $x) echo f5();");
    assert_eq!(
        checker_error_messages(&source),
        ["Function 'ns' variadic parameter $r expects string, got int"]
    );
}

/// A scalar a declared variadic refuses is refused by the first call and by a call checked
/// against the already resolved signature, with the same message.
#[test]
fn test_declared_scalar_variadic_refusal_matches_on_first_and_later_calls() {
    for (declared, accepted, refused, got) in [
        ("string", "'a'", "5", "int"),
        ("string", "'a'", "2.5", "float"),
        ("string", "'a'", "true", "bool"),
        ("int", "1", "'x'", "string"),
        ("int", "1", "2.5", "float"),
        ("float", "1.5", "'x'", "string"),
        ("bool", "true", "'x'", "string"),
    ] {
        let function = format!("function f({declared} ...$r) {{ return count($r); }}");
        let expected =
            format!("Function 'f' variadic parameter $r expects {declared}, got {got}");
        for calls in [
            format!("echo f({refused});"),
            format!("echo f({accepted}); echo f({refused});"),
        ] {
            let messages = checker_error_messages(&format!("<?php {function} {calls}"));
            assert_eq!(messages, [expected.as_str()], "{declared}: {calls}");
        }
    }
}

/// Only the replacement of a guarded `false` keeps its hidden refusal: a local whose storage
/// cannot hold the new value is still reported from a loop, where it used to print `0`.
#[test]
fn test_incompatible_local_store_is_reported_through_a_loop() {
    let messages = checker_error_messages(
        "<?php function size($x) { if ($x > 3) { $x = 'big'; } return $x; } \
         foreach ([1, 9] as $n) { echo size($n); }",
    );
    assert_eq!(messages, ["Type error: cannot reassign $x from int to string"]);
}
