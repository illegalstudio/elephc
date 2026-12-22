//! Purpose:
//! Checks the lifetime proof used to remove redundant object parameter receiver leases.
//!
//! Called from:
//! - The EIR pass suite on every supported target.
//!
//! Key details:
//! - Mutations, reference aliases and final boxed storage keep their original unwind owners.
//! - Interpreted scope access disables preparation even for an otherwise unchanged parameter.

use std::path::Path;

use crate::codegen::platform::Target;
use crate::ir::{Function, Module, Op, ValueDef};
use crate::ir_passes::borrowed_receiver_roots::BorrowedReceiverRoots;
use crate::ir_passes::driver::IrPass;

/// Covers an immutable parameter and independent reasons its frame owner may be replaced.
fn fixture(target: &str) -> Module {
    crate::ir_lower::tests::lower_source_at_for_target(r#"<?php
final class ParameterReceiver {
    public function read(int $value): int { return $value; }
}
function stable(ParameterReceiver $receiver): int { return $receiver->read(1); }
function stableLocal(): int {
    $receiver = new ParameterReceiver();
    return $receiver->read(1);
}
function reboundLocal(): int {
    $receiver = new ParameterReceiver();
    return $receiver->read(($receiver = new ParameterReceiver()) instanceof ParameterReceiver ? 1 : 0);
}
function aliasedLocal(): int {
    $receiver = new ParameterReceiver();
    $alias = &$receiver;
    return $receiver->read(1);
}
function reassigned(ParameterReceiver $receiver): int {
    return $receiver->read(($receiver = new ParameterReceiver()) instanceof ParameterReceiver ? 1 : 0);
}
function referenced(ParameterReceiver &$receiver): int { return $receiver->read(1); }
function aliased(ParameterReceiver $receiver): int {
    $alias = &$receiver;
    return $receiver->read(1);
}
function widened(ParameterReceiver $receiver, int $flag): int {
    $value = $receiver->read(1);
    if ($flag > 0) { $receiver = null; }
    return $value;
}
"#, Path::new("main.php"), Path::new("."), Target::parse(target).unwrap())
}

/// Returns the instruction producing the sole method receiver in one fixture function.
fn receiver_op(function: &Function) -> Op {
    let call = function.instructions.iter().find(|inst| inst.op == Op::MethodCall).unwrap();
    let ValueDef::Instruction { inst, .. } = function.value(call.operands[0]).unwrap().def
        else { panic!("receiver is not instruction-defined"); };
    function.instruction(inst).unwrap().op
}

/// Only immutable concrete by-value parameters lose their redundant retain on every backend.
#[test]
fn borrowed_receiver_roots_preserve_mutation_and_alias_guards_on_all_targets() {
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = fixture(target);
        let pass = BorrowedReceiverRoots::new(&module);
        for function in &mut module.functions {
            if !["stable", "reassigned", "referenced", "aliased", "widened"].contains(&function.name.as_str()) { continue; }
            let before = receiver_op(function);
            let owners = function.instructions.iter().filter(|inst| inst.op == Op::PushCallOperandOwner).count();
            if function.name == "stable" { assert_eq!(before, Op::Acquire, "{target}"); }
            let changed = pass.run(function, &mut module.data);
            let stable = function.name == "stable";
            assert_eq!(changed, stable, "{target}: {}", function.name);
            assert_eq!(receiver_op(function), if stable { Op::LoadLocal } else { before }, "{target}: {}", function.name);
            assert_eq!(function.instructions.iter().filter(|inst| inst.op == Op::PushCallOperandOwner).count(), if stable { 0 } else { owners }, "{target}: {}", function.name);
            crate::ir::validate_function(function).unwrap();
            assert!(!pass.run(function, &mut module.data), "{target}: preparation must be idempotent");
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// Eval-capable modules retain the same owners even for a syntactically unchanged parameter.
#[test]
fn borrowed_receiver_roots_keep_eval_scope_owners() {
    let mut module = fixture("linux-x86_64");
    module.required_runtime_features.eval_bridge = true;
    let pass = BorrowedReceiverRoots::new(&module);
    let function = module.functions.iter_mut().find(|function| function.name == "stable").unwrap();
    assert!(!pass.is_applicable(function));
    assert!(!pass.run(function, &mut module.data));
    assert_eq!(receiver_op(function), Op::Acquire);
}

/// A single owning entry store protects receiver borrows; rebinding and aliases retain leases.
#[test]
fn checked_managed_buffer_local_receiver_roots_on_all_targets() {
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = fixture(target);
        let pass = BorrowedReceiverRoots::new(&module);
        for function in &mut module.functions {
            if !["stableLocal", "reboundLocal", "aliasedLocal"].contains(&function.name.as_str()) { continue; }
            let before = receiver_op(function);
            let stable = function.name == "stableLocal";
            assert_eq!(pass.run(function, &mut module.data), stable, "{target}: {}", function.name);
            assert_eq!(receiver_op(function), if stable { Op::LoadLocal } else { before }, "{target}: {}", function.name);
            crate::ir::validate_function(function).unwrap();
            assert!(!pass.run(function, &mut module.data), "{target}: preparation must converge");
        }
    }
}

/// A scalar parameter guard whose per-class override table reads the receiver only borrows it:
/// the receiver lease is still removed, so the checked call keeps the unchecked call's cost.
#[test]
fn borrowed_receiver_roots_accept_the_receiver_an_override_guard_reads_on_all_targets() {
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = crate::ir_lower::tests::lower_source_at_for_target(r#"<?php
class Base { public function m(string $s): int { return strlen($s); } }
class Renamed extends Base { public function m(string $renamed): int { return 0; } }
function checked(Base $receiver, mixed $value): int { return $receiver->m($value); }
echo checked(new Renamed(), "x");
"#, Path::new("main.php"), Path::new("."), Target::parse(target).unwrap());
        let pass = BorrowedReceiverRoots::new(&module);
        let function = module.functions.iter_mut().find(|function| function.name == "checked").unwrap();
        let guard = function.instructions.iter().find(|inst| inst.op == Op::ScalarParamGuard)
            .expect("the mixed argument is guarded");
        let call = function.instructions.iter().find(|inst| inst.op == Op::MethodCall).unwrap();
        assert_eq!(guard.operands.last(), call.operands.first(), "{target}: the guard reads the receiver");
        assert_eq!(receiver_op(function), Op::Acquire, "{target}");
        assert!(pass.run(function, &mut module.data), "{target}");
        assert_eq!(receiver_op(function), Op::LoadLocal, "{target}");
        let guard = function.instructions.iter().find(|inst| inst.op == Op::ScalarParamGuard).unwrap();
        let call = function.instructions.iter().find(|inst| inst.op == Op::MethodCall).unwrap();
        assert_eq!(guard.operands.last(), call.operands.first(), "{target}: both read the parameter");
        assert!(!function.instructions.iter().any(|inst| inst.op == Op::Acquire
            && matches!(inst.result_php_type, crate::types::PhpType::Object(_))), "{target}");
        crate::ir::validate_function(function).unwrap();
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// A loop variable keeps no extra lease across a call, while rebinding, aliasing, handlers and
/// main scope, where a callee could rewrite the local, keep theirs on every target.
#[test]
fn borrowed_receiver_roots_cover_rebound_loop_locals_on_all_targets() {
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = crate::ir_lower::tests::lower_source_at_for_target(r#"<?php
final class LoopReceiver {
    public function read(int $value): int { return $value; }
}
function rebound(int $rounds): int {
    $all = [new LoopReceiver(), new LoopReceiver()];
    $sum = 0;
    for ($i = 0; $i < $rounds; $i++) { $current = $all[$i % 2]; $sum += $current->read(1); }
    return $sum;
}
function replacedByArgument(int $rounds): int {
    $current = new LoopReceiver();
    for ($i = 0; $i < $rounds; $i++) {
        $current = new LoopReceiver();
        $current->read(($current = new LoopReceiver()) instanceof LoopReceiver ? 1 : 0);
    }
    return 0;
}
function aliasedLoop(int $rounds): int {
    $sum = 0;
    for ($i = 0; $i < $rounds; $i++) {
        $current = new LoopReceiver();
        $alias = &$current;
        $sum += $current->read(1);
    }
    return $sum;
}
function guarded(int $rounds): int {
    $sum = 0;
    for ($i = 0; $i < $rounds; $i++) {
        $current = new LoopReceiver();
        try { $sum += $current->read(1); } catch (Exception $e) { $sum = 0; }
    }
    return $sum;
}
echo rebound($argc), replacedByArgument($argc), aliasedLoop($argc), guarded($argc);
$top = new LoopReceiver();
$top = new LoopReceiver();
echo $top->read(1);
"#, Path::new("main.php"), Path::new("."), Target::parse(target).unwrap());
        let pass = BorrowedReceiverRoots::new(&module);
        let mut checked = 0;
        for function in &mut module.functions {
            let stable = function.name == "rebound";
            let refused = ["replacedByArgument", "aliasedLoop", "guarded"]
                .contains(&function.name.as_str());
            if !stable && !refused && !function.flags.is_main { continue; }
            let before = receiver_op(function);
            assert_eq!(before, Op::Acquire, "{target}: {}", function.name);
            assert_eq!(pass.run(function, &mut module.data), stable, "{target}: {}", function.name);
            let after = if stable { Op::LoadLocal } else { before };
            assert_eq!(receiver_op(function), after, "{target}: {}", function.name);
            crate::ir::validate_function(function).unwrap();
            checked += 1;
        }
        assert_eq!(checked, 5, "{target}");
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}
