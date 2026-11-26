//! Purpose:
//! Pins late-widened string local reads across alias-capable user calls.
//!
//! Called from:
//! - The all-target AST-to-EIR ownership regression suite.
//!
//! Key details:
//! - A future eval barrier changes the physical slot after argument lowering.
//! - An independent payload lease must already be published at the earlier call.

use crate::ir::{Immediate, Op};

/// The sole string argument has an unwind owner before its future Mixed storage is discovered.
fn verify_late_string_argument_owner(target: &str) {
    let module = super::lower_source_at_for_target(r#"<?php
function lateArgumentAlias(string $value): string {
    if ($value !== '') { throw new RuntimeException('stop'); }
    return $value;
}
$argument = $argc > 0 ? 'before' : '';
try { lateArgumentAlias($argument); } catch (RuntimeException $error) { echo $error->getMessage(); }
$code = $argc > 9 ? 'echo "unreachable";' : '';
eval($code);
echo $argument;
"#, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap());
    let main = module.functions.iter().find(|function| function.name == "main").unwrap();
    let (call_index, call) = main.instructions.iter().enumerate().find(|(_, inst)|
        inst.op == Op::Call && matches!(inst.immediate, Some(Immediate::Data(data))
            if module.data.function_names[data.as_raw() as usize] == "lateArgumentAlias"))
        .expect("the fixture must reach the alias-capable native call");
    let argument = call.operands[0];
    let lease = main.instructions.iter().find(|inst| inst.result == Some(argument)).unwrap();
    assert_eq!(lease.op, Op::Acquire, "{target}: a provisional load needs its own lease");
    // Changed invariant (branch commit 7a0f5064d3, `returned_parameter_has_independent_owner`):
    // the callee acquires a returned by-value `string` parameter, so the result cannot alias the
    // argument and the call roots an ordinary independent lease (a plain `Acquire` released
    // after the call) instead of an evaluation pin (`Acquire true`) with alias-aware retirement.
    assert_eq!(lease.immediate, None,
        "{target}: the independent lease takes its own reference without consuming the source variable");
    let slot = main.instructions.iter().find_map(|inst| match inst.immediate {
        Some(Immediate::LocalSlot(slot)) if inst.op == Op::StoreLocal && inst.operands == [argument] => Some(slot),
        _ => None,
    }).expect("the lease must have storage visible to exception cleanup");
    let publish = main.instructions.iter().position(|inst| inst.op == Op::PushCallOperandOwner
        && inst.immediate == Some(Immediate::LocalSlot(slot))).unwrap();
    assert!(publish < call_index, "{target}: publish before entering the throwing callee");
    assert!(main.instructions[call_index + 1..].iter().any(|inst| inst.op == Op::PopCallOperandOwner
        && inst.immediate == Some(Immediate::LocalSlot(slot))),
        "{target}: successful calls detach the record");
    assert!(main.instructions[call_index + 1..].iter().any(|inst| inst.op == Op::ReleaseLocalSlot
        && inst.immediate == Some(Immediate::LocalSlot(slot))),
        "{target}: successful calls release the independent lease");
}

supported_target_cases!(late_string_argument_owners, verify_late_string_argument_owner);

/// A computed name owns its early result across a throwing RHS despite a future eval barrier.
fn verify_late_property_name_owner(target: &str) {
    let module = super::lower_source_at_for_target(r#"<?php
class LateNameTarget { public int $value = 1; }
function lateNameRhs(bool $reject): mixed {
    if ($reject) { throw new RuntimeException('rhs'); }
    return 3;
}
function lateComputedName(string $name): string { return str_repeat($name, 1); }
function lateNameWrite(bool $reject): void {
    $object = new LateNameTarget();
    $name = 'value';
    try { $object->{lateComputedName($name)} = $reject ? 'bad' : lateNameRhs($reject); } catch (TypeError $error) {}
    $code = $reject ? '$widened = 1;' : '';
    eval($code);
    echo $name;
}
lateNameWrite(false);
"#, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap());
    let function = module.functions.iter().find(|function| function.name == "lateNameWrite").unwrap();
    let rhs = function.instructions.iter().position(|inst| inst.op == Op::Call
        && matches!(inst.immediate, Some(Immediate::Data(id))
            if module.data.function_names[id.as_raw() as usize] == "lateNameRhs")).unwrap();
    let computed = function.instructions.iter().find(|inst| inst.op == Op::Call
        && matches!(inst.immediate, Some(Immediate::Data(id))
            if module.data.function_names[id.as_raw() as usize] == "lateComputedName"))
        .expect("computed names must be evaluated once").result.unwrap();
    let mut names = std::collections::HashSet::from([computed]);
    let mut slots = std::collections::HashSet::new();
    let (store_index, store) = function.instructions.iter().enumerate()
        .find(|(_, inst)| inst.op == Op::DynamicPropSet).expect("the runtime name must stay dynamic");
    // The RHS pin lends the SSA owner. The final store moves that same owner into
    // another rooted slot, so follow its storage transfers through the whole window.
    for inst in &function.instructions[..store_index] {
        let related = inst.operands.iter().any(|value| names.contains(value))
            || matches!(inst.immediate, Some(Immediate::LocalSlot(slot))
                if inst.op == Op::LoadLocal && slots.contains(&slot));
        if related {
            if let Some(result) = inst.result { names.insert(result); }
            if let Some(Immediate::LocalSlot(slot)) = inst.immediate {
                if inst.op == Op::StoreLocal { slots.insert(slot); }
            }
        }
    }
    assert!(function.instructions[..rhs].iter().any(|inst| inst.op == Op::PushCallOperandOwner
        && matches!(inst.immediate, Some(Immediate::LocalSlot(slot)) if slots.contains(&slot))),
        "{target}: the computed name must survive a throwing RHS before the store exists");
    assert_eq!(function.instructions.iter().filter(|inst| inst.op == Op::Call
        && matches!(inst.immediate, Some(Immediate::Data(id))
            if module.data.function_names[id.as_raw() as usize] == "lateComputedName")).count(), 1,
        "{target}: the final store must reuse the captured computed name");
    assert_eq!(function.value(store.operands[1]).unwrap().php_type, crate::types::PhpType::Str);
    assert!(function.instructions[store_index + 1..].iter().any(|inst| inst.op == Op::ReleaseLocalSlot
        && matches!(inst.immediate, Some(Immediate::LocalSlot(slot)) if slots.contains(&slot))),
        "{target}: retire the early name after a successful store");
}

supported_target_cases!(late_property_name_owners, verify_late_property_name_owner);

/// A runtime property name read from a plain string local is not copied when the value written is a
/// leaf, and still is when the right-hand side can run code.
fn verify_runtime_name_lease_follows_the_value(target: &str) {
    let acquires = |value: &str| {
        let source = format!(r#"<?php
function side(string $k): string {{ return $k . "x"; }}
class LeaseBox {{ public mixed $x = 1; function set(LeaseBox $o, string $k, mixed $v): void {{ $o->$k = {value}; }} }}
$b = new LeaseBox(); $b->set($b, "x", 3);
"#);
        let module = super::lower_source_at_for_target(&source, std::path::Path::new("main.php"),
            std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
        let function = module.class_methods.iter().find(|function| function.name == "LeaseBox::set").unwrap();
        // Only copies of the name (a string) count: the value may keep its own lease.
        function.instructions.iter().filter(|inst| inst.op == Op::Acquire
            && inst.result.and_then(|id| function.value(id)).is_some_and(|value|
                value.php_type.codegen_repr() == crate::types::PhpType::Str)).count()
    };
    assert_eq!(acquires("$v"), 0, "{target}: a variable value cannot change the name local");
    assert_eq!(acquires("3"), 0, "{target}: a literal value cannot change the name local");
    assert!(acquires("side($k)") > 0, "{target}: a call may run code, so the name keeps its lease");
}

supported_target_cases!(runtime_name_lease_follows_the_value, verify_runtime_name_lease_follows_the_value);
