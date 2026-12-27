//! Purpose: verify the call operand unwind stack on typed EIR paths.
//! Called from: lowering tests before and after the optimizer.
//! Key details: a result guard can be pushed before its result exists.

use crate::ir::{Function, Immediate, Op, Terminator};
use std::collections::HashMap;

/// Require matching stacks at joins and one retirement per popped guard.
fn verify(function: &Function) -> Result<(), &'static str> {
    let mut pending = vec![(function.entry, Vec::new(), None)];
    let mut incoming = HashMap::new();
    while let Some((id, mut stack, mut popped)) = pending.pop() {
        let state = (stack.clone(), popped);
        if let Some(old) = incoming.insert(id, state.clone()) {
            if old != state {
                return Err("incompatible guard stacks");
            }
            continue;
        }
        let block = function.block(id).unwrap();
        for &inst in &block.instructions {
            let inst = function.instruction(inst).unwrap();
            let slot = match inst.immediate {
                Some(Immediate::LocalSlot(s)) => Some(s),
                _ => None,
            };
            if popped.is_some() {
                if slot != popped || !matches!(inst.op, Op::UnsetLocal | Op::ReleaseLocalSlot) {
                    return Err("unretired operand");
                }
                popped = None;
                continue;
            }
            match inst.op {
                Op::PushCallOperandOwner => {
                    let s = slot.ok_or("missing slot")?;
                    if stack.contains(&s) {
                        return Err("duplicate guard");
                    }
                    stack.push(s);
                }
                Op::PopCallOperandOwner => {
                    if slot.is_none() || stack.pop() != slot {
                        return Err("unbalanced guard");
                    }
                    popped = slot;
                }
                Op::UnsetLocal | Op::ReleaseLocalSlot if slot.is_some_and(|s| stack.contains(&s)) => {
                    return Err("premature retirement")
                }
                _ => (),
            }
        }
        let term = block.terminator.as_ref().unwrap();
        if matches!(term, Terminator::Return { .. }) && (!stack.is_empty() || popped.is_some()) {
            return Err("live guard at return");
        }
        for next in crate::ir_passes::successors(term) {
            pending.push((next, stack.clone(), popped));
        }
    }
    Ok(())
}

/// Hold the first argument across both arms of the second, then corrupt one path.
fn exercise(target: &str) {
    let mut module=super::lower_source_at_for_target(
        "<?php function take(string $s,int $i): mixed {return $s;} function run(mixed $v,bool $b): mixed {return take((string)$v, $b ? 1 : 2);} echo run(123,true);",
        std::path::Path::new("main.php"),std::path::Path::new("."),crate::codegen::platform::Target::parse(target).unwrap());
    let function = module.functions.iter().find(|f| f.name == "run").unwrap();
    verify(function).unwrap();
    let pop = function
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .copied()
        .find(|&id| function.instruction(id).unwrap().op == Op::PopCallOperandOwner)
        .unwrap();
    let mut broken = function.clone();
    broken.blocks[1].instructions.push(pop);
    assert!(verify(&broken).is_err());
    let mut broken = function.clone();
    for block in &mut broken.blocks {
        block
            .instructions
            .retain(|&id| function.instruction(id).unwrap().op != Op::ReleaseLocalSlot);
    }
    assert!(verify(&broken).is_err());
    crate::ir_passes::optimize_module(&mut module);
    verify(module.functions.iter().find(|f| f.name == "run").unwrap()).unwrap();
}

supported_target_cases!(memoir_flow, exercise);
