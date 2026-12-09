//! Purpose:
//! Pins boxed-array join normalization and owned result emission across supported targets.
//!
//! Called from:
//! - `crate::ir_lower::tests` through the Rust test harness.
//!
//! Key details:
//! - Both join arities share the same typed runtime target and ownership contract.

use crate::codegen::platform::Target;
use crate::ir::{Immediate, Op, Ownership, RuntimeCallTarget, RuntimeFnId};
use std::path::Path;

/// Fresh joins transfer their string owner without redundant scratch persistence at return or concat.
#[test]
fn owned_implode_results_are_not_persisted_again_at_string_boundaries() {
    let module = super::lower_source(r#"<?php
function joinOwnedResult(array $items): string { return implode(",", $items); }
function renderedTail(int $value): string { return "tail" . $value; }
function joinOwnedConcat(array $items, int $value): string {
    return implode(",", $items) . renderedTail($value);
}
class OwnedJoinMethod {
    public function join(string $left, string $right): string {
        $items = [$left, $right];
        return implode(",", $items);
    }
}
echo joinOwnedResult([1, 2]), joinOwnedConcat([3, 4], $argc);
echo (new OwnedJoinMethod())->join("left", "right");
"#);
    let mut observed = 0;
    for function in module.functions.iter().chain(module.class_methods.iter()) {
        for instruction in &function.instructions {
            if !matches!(instruction.immediate,
                Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { target: RuntimeFnId::Implode, .. })))
            {
                continue;
            }
            observed += 1;
            let joined = instruction.result.unwrap();
            assert_eq!(instruction.result_ownership, Ownership::Owned);
            assert!(!function.instructions.iter().any(|use_inst|
                use_inst.op == Op::StrPersist && use_inst.operands == [joined]), "{}", function.name);
        }
    }
    assert_eq!(observed, 3);
}

/// Declared-array joins emit normalization, exception owners and string persistence on every ABI.
#[test]
fn boxed_array_implode_normalization_is_owned_on_all_targets() {
    let source = r#"<?php
class JoinedObjectValue { public function __toString(): string { return "owned"; } }
function joinBoxedArray(array $items): string { return implode(",", $items); }
function joinOneBoxedArray(array $items): string { return join($items); }
echo joinBoxedArray(["a" => 42]), joinOneBoxedArray([true, false]);
echo joinBoxedArray(["object" => new JoinedObjectValue()]);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let joins = module.functions.iter().flat_map(|function| &function.instructions)
            .filter(|instruction| instruction.op == Op::RuntimeCall && matches!(
                instruction.immediate,
                Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { target: RuntimeFnId::Implode | RuntimeFnId::Join, .. }))
            )).collect::<Vec<_>>();
        assert_eq!(joins.len(), 2, "{name}");
        assert!(joins.iter().all(|instruction| instruction.result_ownership == Ownership::Owned), "{name}");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        for helper in ["__rt_mixed_unbox", "__rt_array_to_mixed", "__rt_hash_iter_next", "__rt_cleanup_call_operand_owner", "__rt_str_persist"] {
            assert!(assembly.contains(helper), "{name}: missing {helper}");
        }
        let saved_array = if name == "linux-x86_64" {
            "mov rax, QWORD PTR [rsp + 64]"
        } else {
            "ldr x0, [sp, #64]"
        };
        assert!(assembly.contains(saved_array), "{name}: normalized owner offset");
    }
}

/// Boxed `join()` operands name `join()` in the fallback diagnostic, never the `implode()` alias.
#[test]
fn boxed_join_fallback_diagnostic_names_called_function_on_all_targets() {
    let source = r#"<?php
function joinOneBoxed(mixed $items): string { return join($items); }
function joinTwoBoxed(mixed $items): string { return join(",", $items); }
echo joinOneBoxed(["a", "b"]), joinTwoBoxed(["c", "d"]);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        // 82a0c95471: the fallback raises php's own texts, "must be of type ?array, T given" and
        // "If argument #1 ($separator) is of type string, argument #2 ($array) must be of type
        // array, null given" (php -n, joinTwoBoxed(5) and joinOneBoxed(5)).
        assert!(
            assembly.contains("join(): Argument #2 ($array) must be of type ?array, "),
            "{name}: missing join() fallback diagnostic"
        );
        assert!(
            assembly.contains("join(): If argument #1 ($separator) is of type string, argument #2 ($array) must be of type array, "),
            "{name}: missing join() single-operand fallback diagnostic"
        );
        assert!(
            !assembly.contains("implode(): Argument #2 ($array) must be of type ?array, ")
                && !assembly.contains("implode(): If argument #1 ($separator) is of type string"),
            "{name}: join() fallback reported as implode()"
        );
    }
}
