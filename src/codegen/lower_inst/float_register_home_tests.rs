//! Purpose:
//! Pins the register shapes `lower_float_binop` and `lower_int_to_float` emit for values that
//! live in allocated float homes, including the x86_64 two-operand hazards.
//!
//! Called from:
//! - The library unit-test harness through `codegen::lower_inst`.
//!
//! Key details:
//! - A synthetic function with float block parameters plus a hand-built allocation fixes each
//!   operand's and the result's home, so the cases do not depend on the linear-scan choices.
//! - x86_64 cannot run on every host: these tests assert the emitted text only.

use super::*;
use crate::codegen::data_section::DataSection;
use crate::codegen::emit::Emitter;
use crate::codegen::platform::Target;
use crate::codegen::shared_state::SharedCodegenState;
use crate::ir::{
    BasicBlock, BlockId, Effects, Function, IrType, Module, Op, Ownership, Value, ValueDef, ValueId,
};
use crate::ir_passes::Allocation;

/// Lowers `op(v0, v1) -> v2` over values typed `types` with the given homes; returns the text.
fn lower_with_homes(
    target: &str,
    op: Op,
    types: [PhpType; 3],
    homes: &[(u32, &'static str)],
) -> String {
    let target = Target::parse(target).unwrap();
    let module = Module::new(target);
    let mut function = Function::new("f".to_string(), IrType::Void, PhpType::Void);
    let entry = BlockId::from_raw(0);
    let ids: Vec<ValueId> = (0..3).map(ValueId::from_raw).collect();
    function.blocks.push(BasicBlock::new(entry, "entry".to_string(), ids.clone()));
    for (index, ty) in types.iter().enumerate() {
        let ir_type = if *ty == PhpType::Float { IrType::F64 } else { IrType::I64 };
        function.values.push(Value {
            ir_type,
            php_type: ty.clone(),
            def: ValueDef::BlockParam { block: entry, index: index as u16 },
            ownership: Ownership::NonHeap,
        });
    }
    function.entry = entry;
    let layout = crate::codegen::frame::layout_for_function(&function, target, false, false, false);
    let mut emitter = Emitter::new(target);
    let mut data = DataSection::new();
    let mut shared = SharedCodegenState::default();
    {
        let mut ctx = FunctionContext::new(
            &module, &function, &mut emitter, &mut data, &mut shared, layout, false, false, false, None,
        );
        let registers: Vec<(ValueId, &'static str)> =
            homes.iter().map(|(id, reg)| (ValueId::from_raw(*id), *reg)).collect();
        ctx.allocation = Allocation::with_test_registers(&registers);
        let operands = if op == Op::IToF { vec![ids[0]] } else { vec![ids[0], ids[1]] };
        let result_type = if types[2] == PhpType::Float { IrType::F64 } else { IrType::I64 };
        let inst = Instruction::new(
            op, operands, None, Some(ids[2]), result_type, types[2].clone(),
            Ownership::NonHeap, Effects::default(), None,
        );
        match op {
            Op::FAdd => floats::lower_float_binop(&mut ctx, &inst, "fadd", "addsd"),
            Op::FSub => floats::lower_float_binop(&mut ctx, &inst, "fsub", "subsd"),
            _ => floats::lower_int_to_float(&mut ctx, &inst),
        }
        .unwrap();
    }
    emitter.output()
}

/// Returns the instruction lines of emitted assembly, without comments and blank lines.
fn instructions(assembly: &str) -> Vec<String> {
    assembly
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with(['#', ';', '/']))
        .map(str::to_string)
        .collect()
}

/// AArch64 subtracts straight from the operand homes into the result home, keeping lhs first.
#[test]
fn aarch64_float_binop_uses_homes_in_place() {
    let floats = [PhpType::Float, PhpType::Float, PhpType::Float];
    let lines = instructions(&lower_with_homes(
        "linux-aarch64", Op::FSub, floats, &[(0, "d16"), (1, "d17"), (2, "d18")],
    ));
    assert_eq!(lines, ["fsub d18, d16, d17"]);
}

/// A spilled operand is loaded into the scratch registers and a spilled result is stored.
#[test]
fn aarch64_float_binop_spills_keep_the_scratch_path() {
    let floats = [PhpType::Float, PhpType::Float, PhpType::Float];
    let text = lower_with_homes("linux-aarch64", Op::FSub, floats, &[(0, "d16")]);
    assert!(text.contains("fsub d0, d16, d0"), "{text}");
    assert!(text.contains("stur d0") || text.contains("str d0"), "{text}");
}

/// x86_64 updates the result home from the lhs when the home is neither operand's register.
#[test]
fn x86_64_float_binop_updates_a_distinct_home() {
    let floats = [PhpType::Float, PhpType::Float, PhpType::Float];
    let lines = instructions(&lower_with_homes(
        "linux-x86_64", Op::FSub, floats, &[(0, "xmm2"), (1, "xmm3"), (2, "xmm4")],
    ));
    assert_eq!(lines, ["movsd xmm4, xmm2", "subsd xmm4, xmm3"]);
}

/// An accumulator update (`home == lhs`) emits the single two-operand instruction.
#[test]
fn x86_64_float_binop_accumulates_in_place() {
    let floats = [PhpType::Float, PhpType::Float, PhpType::Float];
    let lines = instructions(&lower_with_homes(
        "linux-x86_64", Op::FAdd, floats, &[(0, "xmm2"), (1, "xmm3"), (2, "xmm2")],
    ));
    assert_eq!(lines, ["addsd xmm2, xmm3"]);
}

/// With the result home equal to the rhs register, `$b - $a` must not overwrite its rhs first:
/// the subtraction runs in the scratch register and the result is copied out afterwards.
#[test]
fn x86_64_float_binop_home_equal_to_rhs_computes_in_scratch() {
    let floats = [PhpType::Float, PhpType::Float, PhpType::Float];
    let lines = instructions(&lower_with_homes(
        "linux-x86_64", Op::FSub, floats, &[(0, "xmm2"), (1, "xmm3"), (2, "xmm3")],
    ));
    assert_eq!(
        lines,
        ["movsd xmm1, xmm2", "subsd xmm1, xmm3", "movsd xmm0, xmm1", "movsd xmm3, xmm0"]
    );
}

/// Int-to-float converts from the integer operand's register into the float home directly.
#[test]
fn int_to_float_converts_register_to_home_on_both_architectures() {
    let types = [PhpType::Int, PhpType::Int, PhpType::Float];
    let arm = instructions(&lower_with_homes("linux-aarch64", Op::IToF, types.clone(), &[(0, "x13"), (2, "d18")]));
    assert_eq!(arm, ["scvtf d18, x13"]);
    let x86 = instructions(&lower_with_homes("linux-x86_64", Op::IToF, types, &[(0, "rdi"), (2, "xmm4")]));
    assert_eq!(x86, ["cvtsi2sd xmm4, rdi"]);
}
