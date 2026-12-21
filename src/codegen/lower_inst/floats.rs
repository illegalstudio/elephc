//! Purpose:
//! Lowers floating-point constants, arithmetic, comparisons, and scalar
//! conversions for the Phase 04 EIR backend.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Integer `/` lowers elsewhere; this module owns EIR operations whose
//!   storage/result representation is already floating-point.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::ir::{CmpPredicate, Immediate, InstId, Instruction, ValueId};
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::{
    expect_f64, expect_operand, expect_cmp_predicate, require_float, secondary_float_reg,
    store_if_result, x86_64_float_condition,
};
use crate::codegen::{CodegenIrError, Result};

/// Lowers a floating-point constant into the canonical float result register and slot.
pub(super) fn lower_const_f64(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_f64(inst)?;
    let label = ctx.data.add_float(value);
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, scratch, &label);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let assembly = format!("ldr {}, [{}]", abi::float_result_reg(ctx.emitter), scratch);
            ctx.emitter.instruction(&assembly);                                 // load the 64-bit float literal through the symbol scratch register
        }
        Arch::X86_64 => {
            let assembly = format!("movsd {}, QWORD PTR [{}]", abi::float_result_reg(ctx.emitter), scratch);
            ctx.emitter.instruction(&assembly);                                 // load the 64-bit float literal through the symbol scratch register
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers a floating-point comparison into a boolean result value.
pub(super) fn lower_float_compare(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    let predicate = expect_cmp_predicate(inst)?;
    let lhs_reg = secondary_float_reg(ctx.emitter.target.arch);
    let rhs_reg = abi::float_result_reg(ctx.emitter);
    require_float(ctx.load_value_to_reg(lhs, lhs_reg)?, inst)?;
    require_float(ctx.load_value_to_reg(rhs, rhs_reg)?, inst)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fcmp d1, d0");                             // compare float operands for the EIR predicate
            let assembly = format!("cset x0, {}", aarch64_float_condition(predicate)?);
            ctx.emitter.instruction(&assembly);                                 // materialize the ordered float predicate result as 0 or 1
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("ucomisd xmm1, xmm0");                      // compare float operands for the EIR predicate
            emit_x86_64_float_predicate_result(ctx, predicate)?;
        }
    }
    store_if_result(ctx, inst)
}

/// Emits a fused floating-point compare for a following `cond_br` and returns its predicate.
///
/// x86_64 swaps the operands of `<` and `<=`, making every fused ordered predicate use `ja` or
/// `jae`. Their direct forms reject unordered operands and their inverses include unordered,
/// which preserves PHP's NaN behavior without materializing a boolean.
pub(in crate::codegen) fn emit_fused_float_compare(
    ctx: &mut FunctionContext<'_>,
    inst_id: InstId,
) -> Result<CmpPredicate> {
    let inst = ctx
        .function
        .instruction(inst_id)
        .cloned()
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst_id.as_raw()))?;
    let lhs = expect_operand(&inst, 0)?;
    let rhs = expect_operand(&inst, 1)?;
    let predicate = expect_cmp_predicate(&inst)?;
    let lhs_reg = secondary_float_reg(ctx.emitter.target.arch);
    let rhs_reg = abi::float_result_reg(ctx.emitter);
    require_float(ctx.load_value_to_reg(lhs, lhs_reg)?, &inst)?;
    require_float(ctx.load_value_to_reg(rhs, rhs_reg)?, &inst)?;
    ctx.emitter.comment("-- compare floats for a fused conditional branch --");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fcmp d1, d0");                             // set flags for the ordered float branch
        }
        Arch::X86_64
            if matches!(
                predicate,
                CmpPredicate::Slt
                    | CmpPredicate::Sle
                    | CmpPredicate::Olt
                    | CmpPredicate::Ole
            ) =>
        {
            ctx.emitter.instruction("ucomisd xmm0, xmm1");                      // swap operands so below becomes ordered above
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("ucomisd xmm1, xmm0");                      // set flags for the ordered float branch
        }
    }
    Ok(predicate)
}

/// Returns the target branch suffix for a fused PHP float predicate or its exact negation.
///
/// `inverted` means logical negation, not the opposite ordered comparison: unordered NaN
/// operands must take every inverted relational condition.
pub(in crate::codegen) fn float_branch_condition_suffix(
    arch: Arch,
    predicate: CmpPredicate,
    inverted: bool,
) -> Result<&'static str> {
    match (arch, predicate, inverted) {
        (Arch::AArch64, CmpPredicate::Slt | CmpPredicate::Olt, false) => Ok("mi"),
        (Arch::AArch64, CmpPredicate::Slt | CmpPredicate::Olt, true) => Ok("pl"),
        (Arch::AArch64, CmpPredicate::Sle | CmpPredicate::Ole, false) => Ok("ls"),
        (Arch::AArch64, CmpPredicate::Sle | CmpPredicate::Ole, true) => Ok("hi"),
        (Arch::AArch64, CmpPredicate::Sgt | CmpPredicate::Ogt, false) => Ok("gt"),
        (Arch::AArch64, CmpPredicate::Sgt | CmpPredicate::Ogt, true) => Ok("le"),
        (Arch::AArch64, CmpPredicate::Sge | CmpPredicate::Oge, false) => Ok("ge"),
        (Arch::AArch64, CmpPredicate::Sge | CmpPredicate::Oge, true) => Ok("lt"),
        (
            Arch::X86_64,
            CmpPredicate::Slt | CmpPredicate::Olt | CmpPredicate::Sgt | CmpPredicate::Ogt,
            false,
        ) => Ok("a"),
        (
            Arch::X86_64,
            CmpPredicate::Slt | CmpPredicate::Olt | CmpPredicate::Sgt | CmpPredicate::Ogt,
            true,
        ) => Ok("be"),
        (
            Arch::X86_64,
            CmpPredicate::Sle | CmpPredicate::Ole | CmpPredicate::Sge | CmpPredicate::Oge,
            false,
        ) => Ok("ae"),
        (
            Arch::X86_64,
            CmpPredicate::Sle | CmpPredicate::Ole | CmpPredicate::Sge | CmpPredicate::Oge,
            true,
        ) => Ok("b"),
        _ => Err(CodegenIrError::unsupported(format!(
            "fused float comparison predicate {:?}",
            predicate
        ))),
    }
}

/// Returns the AArch64 condition for PHP float comparisons, excluding unordered NaN cases.
fn aarch64_float_condition(predicate: CmpPredicate) -> Result<&'static str> {
    match predicate {
        CmpPredicate::Eq => Ok("eq"),
        CmpPredicate::Ne => Ok("ne"),
        CmpPredicate::Slt | CmpPredicate::Olt => Ok("mi"),
        CmpPredicate::Sle | CmpPredicate::Ole => Ok("ls"),
        CmpPredicate::Sgt | CmpPredicate::Ogt => Ok("gt"),
        CmpPredicate::Sge | CmpPredicate::Oge => Ok("ge"),
    }
}

/// Materializes a PHP float comparison from x86_64 flags, treating unordered as false.
fn emit_x86_64_float_predicate_result(
    ctx: &mut FunctionContext<'_>,
    predicate: CmpPredicate,
) -> Result<()> {
    match predicate {
        CmpPredicate::Ne => {
            ctx.emitter.instruction("setne al");                                // materialize ordered float inequality in the low byte
            ctx.emitter.instruction("setp r10b");                               // materialize unordered NaN comparison as true for !=
            ctx.emitter.instruction("or al, r10b");                             // merge ordered inequality with unordered inequality
        }
        predicate => {
            let assembly = format!("set{} al", x86_64_float_condition(predicate)?);
            ctx.emitter.instruction(&assembly);                                 // materialize the ordered float predicate in the low byte
            ctx.emitter.instruction("setnp r10b");                              // materialize whether the comparison was ordered
            ctx.emitter.instruction("and al, r10b");                            // clear ordered predicates for unordered NaN comparisons
        }
    }
    ctx.emitter.instruction("movzx rax, al");                                   // widen the predicate byte into the integer result register
    Ok(())
}

/// Returns the register that holds a float operand, using its allocated home in place.
///
/// A float-typed value with an allocated float register is read where it lives. Anything else
/// (spilled, rematerialized, or a non-float type) is loaded into `fallback` exactly as before,
/// keeping the `require_float` type check.
pub(super) fn float_operand_register(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    fallback: &str,
    inst: &Instruction,
) -> Result<String> {
    if let Some(home) = ctx.allocation.register_of(value) {
        if abi::is_float_register(home) && ctx.value_php_type(value)?.codegen_repr() == PhpType::Float {
            return Ok(home.to_string());
        }
    }
    require_float(ctx.load_value_to_reg(value, fallback)?, inst)?;
    Ok(fallback.to_string())
}

/// Lowers a two-operand floating-point arithmetic instruction.
///
/// Register-allocated operands are read in place and AArch64 writes the result straight into
/// the result's float home. x86_64's two-operand form updates its destination, so it only
/// targets the home when the home is not the right operand's register; otherwise it computes in
/// the float scratch register and copies the result out.
pub(super) fn lower_float_binop(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    aarch64_mnemonic: &str,
    x86_64_mnemonic: &str,
) -> Result<()> {
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    let lhs_scratch = secondary_float_reg(ctx.emitter.target.arch);
    let result_reg = abi::float_result_reg(ctx.emitter);
    let home = inst
        .result
        .and_then(|result| ctx.allocation.register_of(result))
        .filter(|reg| abi::is_float_register(reg));
    let mut wrote_home = false;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let lhs_reg = float_operand_register(ctx, lhs, lhs_scratch, inst)?;
            let rhs_reg = float_operand_register(ctx, rhs, result_reg, inst)?;
            let destination = home.unwrap_or(result_reg);
            let assembly = format!("{} {}, {}, {}", aarch64_mnemonic, destination, lhs_reg, rhs_reg);
            ctx.emitter.instruction(&assembly);                                 // compute the floating-point result directly in its destination
            wrote_home = home.is_some();
        }
        Arch::X86_64 => {
            let rhs_reg = float_operand_register(ctx, rhs, result_reg, inst)?;
            if let Some(destination) = home.filter(|destination| *destination != rhs_reg) {
                if ctx.allocation.register_of(lhs) != Some(destination) {
                    require_float(ctx.load_value_to_reg(lhs, destination)?, inst)?;
                }
                let assembly = format!("{} {}, {}", x86_64_mnemonic, destination, rhs_reg);
                ctx.emitter.instruction(&assembly);                             // update the allocated float home with the arithmetic operand
                wrote_home = true;
            } else {
                require_float(ctx.load_value_to_reg(lhs, lhs_scratch)?, inst)?;
                let assembly = format!("{} {}, {}", x86_64_mnemonic, lhs_scratch, rhs_reg);
                ctx.emitter.instruction(&assembly);                             // update the left float scratch with the arithmetic result
                let assembly = format!("movsd {}, {}", result_reg, lhs_scratch);
                ctx.emitter.instruction(&assembly);                             // move the float arithmetic result back to the result register
            }
        }
    }
    if !wrote_home {
        store_if_result(ctx, inst)?;
    }
    Ok(())
}

/// Lowers floating-point exponentiation through libc `pow`.
pub(super) fn lower_float_pow(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            require_float(ctx.load_value_to_reg(lhs, "d0")?, inst)?;
            require_float(ctx.load_value_to_reg(rhs, "d1")?, inst)?;
            ctx.emitter.bl_c("pow");
        }
        Arch::X86_64 => {
            require_float(ctx.load_value_to_reg(lhs, "xmm0")?, inst)?;
            require_float(ctx.load_value_to_reg(rhs, "xmm1")?, inst)?;
            ctx.emitter.instruction("call pow");                                // compute floating-point exponentiation through libc pow()
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers floating-point negation.
pub(super) fn lower_float_neg(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    require_float(ctx.load_value_to_result(value)?, inst)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fneg d0, d0");                             // negate the loaded floating-point operand
        }
        Arch::X86_64 => {
            // Flip the sign bit, as `fneg` does: `0.0 - x` would turn `-(0.0)` into `+0.0`.
            ctx.emitter.instruction("pcmpeqd xmm1, xmm1");                      // set every bit of the scratch float register
            ctx.emitter.instruction("psllq xmm1, 63");                          // keep only the IEEE-754 sign bit of each quadword
            ctx.emitter.instruction("xorpd xmm0, xmm1");                        // flip the operand's sign bit in the result register
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers a float-to-int conversion using the target ABI conversion helper.
pub(super) fn lower_float_to_int(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    if matches!(inst.immediate, Some(Immediate::FloatKeyDiagnostic)) {
        require_float(ctx.load_value_to_result(value)?, inst)?;
        abi::emit_call_label(ctx.emitter, "__rt_float_key_to_int");
        return store_if_result(ctx, inst);
    }
    if matches!(inst.immediate, Some(Immediate::Bool(true))) {
        emit_string_offset_cast_warning(ctx);
    }
    require_float(ctx.load_value_to_result(value)?, inst)?;
    abi::emit_float_result_to_int_result(ctx.emitter);
    store_if_result(ctx, inst)
}

/// Reports PHP's string-offset cast warning through the shared diagnostic channel.
pub(super) fn emit_string_offset_cast_warning(ctx: &mut FunctionContext<'_>) {
    let message = b"Warning: String offset cast occurred\n";
    let (label, len) = ctx.data.add_string(message);
    let (pointer_reg, length_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::emit_symbol_address(ctx.emitter, pointer_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, length_reg, len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");
}

/// Lowers an integer-like-to-float conversion, treating PHP null as numeric zero.
pub(super) fn lower_int_to_float(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    // An integer or bool operand that already lives in a register converts from it directly,
    // into the result's float home when it has one (no int-result and float-result round trip).
    if let Some(source) = ctx.allocation.register_of(value) {
        if !abi::is_float_register(source)
            && matches!(ctx.value_php_type(value)?, PhpType::Int | PhpType::Bool)
        {
            let home = inst
                .result
                .and_then(|result| ctx.allocation.register_of(result))
                .filter(|reg| abi::is_float_register(reg));
            let destination = home.unwrap_or(abi::float_result_reg(ctx.emitter));
            let mnemonic = match ctx.emitter.target.arch {
                Arch::AArch64 => "scvtf",
                Arch::X86_64 => "cvtsi2sd",
            };
            let assembly = format!("{} {}, {}", mnemonic, destination, source);
            ctx.emitter.instruction(&assembly);                                 // convert the allocated integer straight into the float destination
            if home.is_none() {
                store_if_result(ctx, inst)?;
            }
            return Ok(());
        }
    }
    match ctx.load_value_to_result(value)? {
        PhpType::Int | PhpType::Bool => {}
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "{} for PHP type {:?}",
                inst.op.name(),
                other
            )))
        }
    }
    abi::emit_int_result_to_float_result(ctx.emitter);
    store_if_result(ctx, inst)
}
