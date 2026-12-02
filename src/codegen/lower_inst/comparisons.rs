//! Purpose:
//! Lowers scalar equality and ordering EIR opcodes for the Phase 04 backend.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Strict equality respects static PHP type identity before comparing payloads.
//! - Mixed strict equality boxes concrete operands and delegates tag/payload comparison
//!   to the shared runtime helper; a Mixed operand against `null` only tests its unwrapped tag.
//! - Loose equality mirrors the legacy scalar paths for int/bool/null/string
//!   combinations and delegates string numeric parsing to shared runtime helpers.
//! - Mixed/int equality compares integer-tagged payloads without floating-point promotion.
//! - Proven integer/float ordering uses direct tag dispatch; all other Mixed ordering
//!   delegates to the shared PHP comparison table so floats retain
//!   their fractional payload, boolean operands keep PHP truthiness semantics, and
//!   relational operators can reject unordered NaN results independently of spaceship.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::ir::{Instruction, ValueId};
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::{expect_operand, secondary_float_reg, store_if_result};
use crate::codegen::{CodegenIrError, Result};

mod mixed_loose;

use mixed_loose::emit_mixed_loose_compare;

/// Lowers ordered string comparison (`<`, `<=`, `>`, `>=`) via lexicographic `__rt_strcmp`.
///
/// Loads both operands into the runtime comparator's string registers, calls `__rt_strcmp`
/// (result `< 0` / `0` / `> 0`), then reduces it to a PHP boolean by applying the EIR
/// comparison predicate against zero — mirroring the integer-compare path. Comparison is by
/// byte sequence and length; PHP's numeric-string ordering rule is not applied here (the
/// synthetic date/time methods compare single format characters, for which the two agree).
pub(super) fn lower_str_cmp(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    let predicate = super::expect_cmp_predicate(inst)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_string_value_to_regs(lhs, "x1", "x2")?;
            ctx.load_string_value_to_regs(rhs, "x3", "x4")?;
            abi::emit_call_label(ctx.emitter, "__rt_strcmp");
            ctx.emitter
                .instruction(&format!("cmp {}, #0", result_reg));               // compare the lexicographic result against zero
            let set_inst = format!(
                "cset {}, {}",
                result_reg,
                super::aarch64_condition(predicate)?
            );
            ctx.emitter.instruction(&set_inst);                                 // materialize the ordered predicate as 0 or 1
        }
        Arch::X86_64 => {
            ctx.load_string_value_to_regs(lhs, "rdi", "rsi")?;
            ctx.load_string_value_to_regs(rhs, "rdx", "rcx")?;
            abi::emit_call_label(ctx.emitter, "__rt_strcmp");
            ctx.emitter
                .instruction(&format!("cmp {}, 0", result_reg));                // compare the lexicographic result against zero
            ctx.emitter
                .instruction(&format!("set{} al", super::x86_64_condition(predicate)?)); // materialize the ordered predicate in the low byte
            ctx.emitter
                .instruction(&format!("movzx {}, al", result_reg));             // widen the predicate byte into the integer result register
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers strict equality or inequality for scalar values.
pub(super) fn lower_strict_eq(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    is_equal: bool,
) -> Result<()> {
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    let lhs_ty = ctx.value_php_type(lhs)?.codegen_repr();
    let rhs_ty = ctx.value_php_type(rhs)?.codegen_repr();
    // A proven int/float box compares its tag inline instead of boxing a scalar partner.
    // Two concrete scalars keep the direct typed comparisons below.
    if (lhs_ty == PhpType::Mixed || rhs_ty == PhpType::Mixed)
        && crate::codegen::stack_numeric::numeric_identity(ctx.function, &ctx.numeric_values, inst)
    {
        return super::numeric_comparisons::lower_identity(ctx, inst, is_equal);
    }
    // A `?ptr<T>` against `null` tests its pointer word for 0.
    for (pointer, other_ty) in [(lhs, &rhs_ty), (rhs, &lhs_ty)] {
        if matches!(other_ty, PhpType::Void | PhpType::Never)
            && crate::types::is_nullable_pointer_type(&ctx.raw_value_php_type(pointer)?)
        {
            ctx.load_value_to_result(pointer)?;
            if is_equal {
                super::builtins::emit_int_result_zero_bool(ctx);
            } else {
                super::predicates::emit_int_result_nonzero_bool(ctx);
            }
            return store_if_result(ctx, inst);
        }
    }
    // A `?ptr<T>` against any other value (but a packed record address) compares as the PHP
    // value it boxes to, null for address 0 and the integer address otherwise: a live pointer
    // is `=== (int)$p`, and a null one is not a plain `ptr_null()`, whose 0 is no PHP null.
    // Two `?ptr<T>` words compare directly below.
    // A boxed value against `null` only needs its unwrapped runtime tag. Boxing the null partner
    // for `__rt_mixed_strict_eq` would allocate a temporary cell on every comparison.
    for (mixed, mixed_ty, other_ty) in [(lhs, &lhs_ty, &rhs_ty), (rhs, &rhs_ty, &lhs_ty)] {
        if *mixed_ty == PhpType::Mixed && matches!(other_ty, PhpType::Void | PhpType::Never) {
            emit_mixed_null_identity(ctx, mixed, is_equal)?;
            return store_if_result(ctx, inst);
        }
    }
    let lhs_nullable_pointer = crate::types::is_nullable_pointer_type(&ctx.raw_value_php_type(lhs)?);
    let rhs_nullable_pointer = crate::types::is_nullable_pointer_type(&ctx.raw_value_php_type(rhs)?);
    let other_ty = if lhs_nullable_pointer { &rhs_ty } else { &lhs_ty };
    if (lhs_nullable_pointer != rhs_nullable_pointer && !matches!(other_ty, PhpType::Packed(_)))
        || needs_mixed_strict_compare(&lhs_ty)
        || needs_mixed_strict_compare(&rhs_ty)
    {
        emit_mixed_strict_compare(ctx, lhs, &lhs_ty, rhs, &rhs_ty, is_equal)?;
        return store_if_result(ctx, inst);
    }
    if is_array_like(&lhs_ty) && is_array_like(&rhs_ty) {
        // Two concrete array/hash operands compare by deep PHP structure, not pointer identity or
        // static element type; the static element types may even differ (e.g. `Array(Int)` vs the
        // empty `Array(Never)`) while the runtime values are structurally equal.
        emit_array_deep_eq_call(ctx, lhs, rhs, is_equal)?;
        return store_if_result(ctx, inst);
    }
    // A packed record address (a buffer element or a nested record read) is a raw pointer word
    // like a `ptr<T>`, so both compare by address identity in either combination. A closure is
    // its descriptor pointer, the same word `__rt_mixed_strict_eq` compares for a boxed closure.
    if matches!(
        (&lhs_ty, &rhs_ty),
        (PhpType::Object(_), PhpType::Object(_))
            | (PhpType::Iterable, PhpType::Iterable)
            | (PhpType::Callable, PhpType::Callable)
            | (
                PhpType::Pointer(_) | PhpType::Packed(_),
                PhpType::Pointer(_) | PhpType::Packed(_)
            )
            // Two Closures are identical when they are the same object: the same descriptor.
            | (PhpType::Callable, PhpType::Callable)
    ) {
        emit_pointer_compare(ctx, lhs, rhs, is_equal)?;
        return store_if_result(ctx, inst);
    }
    if matches!(
        (&lhs_ty, &rhs_ty),
        (PhpType::Object(_) | PhpType::Callable | PhpType::Iterable, PhpType::Void)
            | (PhpType::Void, PhpType::Object(_) | PhpType::Callable | PhpType::Iterable)
    ) {
        // A statically object-typed slot can still hold null at runtime (an untyped property
        // declared `= null` whose only assignments are objects). `=== null` must then test the
        // pointer against both null encodings (zero slot, scalar null sentinel) instead of
        // folding to false.
        let object = if lhs_ty == PhpType::Void { rhs } else { lhs };
        emit_object_null_compare(ctx, object, is_equal)?;
        return store_if_result(ctx, inst);
    }
    if lhs_ty != rhs_ty {
        emit_bool_literal(ctx, !is_equal);
        return store_if_result(ctx, inst);
    }
    match lhs_ty {
        PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never => {
            emit_intish_compare(ctx, lhs, rhs, is_equal, false)?;
        }
        PhpType::Float => {
            // Reached only when both operands are float (mismatched types returned above).
            emit_float_compare(ctx, lhs, &PhpType::Float, rhs, &PhpType::Float, is_equal)?;
        }
        PhpType::Str => {
            emit_string_eq_call(ctx, lhs, rhs, is_equal, "__rt_str_eq")?;
        }
        PhpType::Array(_) => {
            emit_array_eq_call(ctx, lhs, rhs, is_equal)?;
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "{} for PHP type {:?}",
                inst.op.name(),
                other
            )))
        }
    }
    store_if_result(ctx, inst)
}

/// Compares two borrowed indexed arrays through PHP's recursive strict-equality helper.
fn emit_array_eq_call(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    rhs: ValueId,
    is_equal: bool,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(lhs, "x0")?;
            ctx.load_value_to_reg(rhs, "x1")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_strict_eq");
            if !is_equal {
                ctx.emitter.instruction("eor x0, x0, #1");                      // invert recursive strict equality for PHP !==
            }
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(lhs, "rdi")?;
            ctx.load_value_to_reg(rhs, "rsi")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_strict_eq");
            if !is_equal {
                ctx.emitter.instruction("xor rax, 1");                          // invert recursive strict equality for PHP !==
            }
        }
    }
    Ok(())
}

/// Tests a pointer-like operand against PHP null: a zeroed slot and the runtime null sentinel
/// both encode null for an object-shaped value.
pub(in crate::codegen::lower_inst) fn emit_object_null_compare(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    is_equal: bool,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x9", 0x7fff_ffff_ffff_fffe);
            ctx.emitter.instruction("cmp x0, #0");                              // is the pointer slot zeroed
            ctx.emitter.instruction("ccmp x0, x9, #4, ne");                     // otherwise compare against the null sentinel
            ctx.emitter.instruction(&format!("cset x0, {}", if is_equal { "eq" } else { "ne" })); // materialize the null test
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "r10", 0x7fff_ffff_ffff_fffe);
            ctx.emitter.instruction("test rax, rax");                           // is the pointer slot zeroed
            ctx.emitter.instruction("sete cl");                                 // remember the zero encoding of null
            ctx.emitter.instruction("cmp rax, r10");                            // compare against the null sentinel
            ctx.emitter.instruction("sete al");                                 // remember the sentinel encoding of null
            ctx.emitter.instruction("or al, cl");                               // either encoding is PHP null
            if !is_equal {
                ctx.emitter.instruction("xor al, 1");                           // invert for !==
            }
            ctx.emitter.instruction("movzx rax, al");                           // widen the boolean byte into the result register
        }
    }
    Ok(())
}

/// Emits a pointer-like identity comparison for strict equality.
fn emit_pointer_compare(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    rhs: ValueId,
    is_equal: bool,
) -> Result<()> {
    let lhs_reg = abi::secondary_scratch_reg(ctx.emitter);
    let rhs_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(lhs, lhs_reg)?;
    ctx.load_value_to_reg(rhs, rhs_reg)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, {}", lhs_reg, rhs_reg));  // compare pointer-like payloads for PHP strict identity
            ctx.emitter.instruction(
                &format!("cset x0, {}", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize pointer identity as a boolean
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, {}", lhs_reg, rhs_reg));  // compare pointer-like payloads for PHP strict identity
            ctx.emitter.instruction(
                &format!("set{} al", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize pointer identity in the low byte
            ctx.emitter.instruction("movzx rax, al");                           // widen the pointer identity byte into the integer result register
        }
    }
    Ok(())
}

/// Returns true when a codegen type is a concrete array or hash payload (an indexed `Array` or an
/// associative `AssocArray`), whose strict comparison must recurse into the deep-equality helper.
fn is_array_like(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
}

/// Emits a deep structural strict-equality comparison for two concrete array/hash operands by
/// calling `__rt_array_strict_eq` on the raw array pointers. The operands are staged through the
/// temporary stack so the argument registers cannot clobber each other, and the boolean result is
/// inverted for the `!==` form. No boxing or refcount mutation occurs: the helper is read-only.
fn emit_array_deep_eq_call(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    rhs: ValueId,
    is_equal: bool,
) -> Result<()> {
    ctx.load_value_to_result(lhs)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    ctx.load_value_to_result(rhs)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_call_label(ctx.emitter, "__rt_array_strict_eq");
            if !is_equal {
                ctx.emitter.instruction("eor x0, x0, #1");                      // invert deep array equality for inequality
            }
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 0);
            abi::emit_call_label(ctx.emitter, "__rt_array_strict_eq");
            if !is_equal {
                ctx.emitter.instruction("xor rax, 1");                          // invert deep array equality for inequality
            }
        }
    }
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    Ok(())
}

/// Returns true for boxed runtime payloads that need mixed-aware comparison.
fn is_mixed_like(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Mixed)
}

/// Returns true when strict equality needs runtime tag comparison through Mixed boxing.
fn needs_mixed_strict_compare(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::TaggedScalar)
}

/// Compares a mixed operand against another mixed or concrete operand using runtime tags.
fn emit_mixed_strict_compare(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    lhs_ty: &PhpType,
    rhs: ValueId,
    rhs_ty: &PhpType,
    is_equal: bool,
) -> Result<()> {
    let left_box_temp = !is_mixed_like(lhs_ty);
    let right_box_temp = !is_mixed_like(rhs_ty);
    materialize_value_as_mixed(ctx, lhs, lhs_ty)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    materialize_value_as_mixed(ctx, rhs, rhs_ty)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_strict_eq");
            if !is_equal {
                ctx.emitter.instruction("eor x0, x0, #1");                      // invert the mixed strict-equality result for !==
            }
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 0);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_strict_eq");
            if !is_equal {
                ctx.emitter.instruction("xor rax, 1");                          // invert the mixed strict-equality result for !==
            }
        }
    }
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    if left_box_temp {
        decref_mixed_temp_at(ctx, 32);
    }
    if right_box_temp {
        decref_mixed_temp_at(ctx, 16);
    }
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    Ok(())
}

/// Answers `$mixed === null` (or `!==`) from the runtime tag `__rt_mixed_unbox` reports.
///
/// The unbox helper follows nested boxes and maps a null pointer or a null container payload
/// to tag 8, which is exactly when `__rt_mixed_strict_eq` would match a boxed null partner.
fn emit_mixed_null_identity(ctx: &mut FunctionContext<'_>, value: ValueId, is_equal: bool) -> Result<()> {
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox_lenient");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #8");                              // runtime tag 8 means the boxed value is PHP null
            if is_equal {
                ctx.emitter.instruction("cset x0, eq");                         // === null holds exactly for the null tag
            } else {
                ctx.emitter.instruction("cset x0, ne");                         // !== null holds for every non-null tag
            }
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 8");                              // runtime tag 8 means the boxed value is PHP null
            if is_equal {
                ctx.emitter.instruction("sete al");                             // === null holds exactly for the null tag
            } else {
                ctx.emitter.instruction("setne al");                            // !== null holds for every non-null tag
            }
            ctx.emitter.instruction("movzx eax, al");                           // widen the identity flag to a PHP bool word
        }
    }
    Ok(())
}

/// Loads an SSA value as a boxed Mixed pointer in the integer result register.
fn materialize_value_as_mixed(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    ty: &PhpType,
) -> Result<()> {
    let ty = ty.codegen_repr();
    if is_mixed_like(&ty) {
        ctx.load_value_to_result(value)?;
        return Ok(());
    }
    match ty {
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                crate::codegen::sentinels::NULL_SENTINEL,
            );
        }
        _ => {
            ctx.load_value_to_result(value)?;
            // The declared type, so a `?ptr<T>` operand boxes address 0 as PHP null.
            let box_ty = ctx.mixed_box_type(value)?;
            crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
            return Ok(());
        }
    }
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &ty);
    Ok(())
}

/// Releases a temporary Mixed box saved on the temporary stack.
fn decref_mixed_temp_at(ctx: &mut FunctionContext<'_>, offset: usize) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", offset);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", offset);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
}

/// Lowers loose equality or inequality for scalar int/bool/null and string pairs.
pub(super) fn lower_loose_eq(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    is_equal: bool,
) -> Result<()> {
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    let lhs_ty = ctx.value_php_type(lhs)?;
    let rhs_ty = ctx.value_php_type(rhs)?;
    if has_nullable_pointer_operand(ctx, lhs, rhs)? {
        // A `?ptr<T>` boxes as PHP null for address 0 and as its integer address otherwise,
        // and goes through PHP's full `==` table like the Mixed value it used to be.
        emit_mixed_loose_compare(ctx, lhs, &lhs_ty, rhs, &rhs_ty, is_equal)?;
    } else if lhs_ty == PhpType::Str && rhs_ty == PhpType::Str {
        emit_string_eq_call(ctx, lhs, rhs, is_equal, "__rt_str_loose_eq")?;
    } else if string_bool_comparable(&lhs_ty, &rhs_ty) {
        emit_bool_string_loose_eq(ctx, lhs, &lhs_ty, rhs, &rhs_ty, is_equal)?;
    } else if string_null_comparable(&lhs_ty, &rhs_ty) {
        emit_null_string_loose_eq(ctx, lhs, &lhs_ty, rhs, &rhs_ty, is_equal)?;
    } else if string_numeric_comparable(&lhs_ty, &rhs_ty) {
        emit_numeric_string_loose_eq(ctx, lhs, &lhs_ty, rhs, &rhs_ty, is_equal)?;
    } else if float_numeric_comparable(&lhs_ty, &rhs_ty) {
        emit_float_compare(ctx, lhs, &lhs_ty, rhs, &rhs_ty, is_equal)?;
    } else if mixed_numeric_comparable(&lhs_ty, &rhs_ty) {
        emit_mixed_numeric_compare(ctx, lhs, &lhs_ty, rhs, &rhs_ty, is_equal)?;
    } else if loose_intish_comparable(&lhs_ty, &rhs_ty) {
        let compare_truthiness = lhs_ty == PhpType::Bool || rhs_ty == PhpType::Bool;
        emit_intish_compare(ctx, lhs, rhs, is_equal, compare_truthiness)?;
    } else if runtime_loose_comparable(&lhs_ty) && runtime_loose_comparable(&rhs_ty) {
        emit_mixed_loose_compare(ctx, lhs, &lhs_ty, rhs, &rhs_ty, is_equal)?;
    } else {
        return Err(CodegenIrError::unsupported(format!(
            "{} for PHP types {:?} and {:?}",
            inst.op.name(),
            lhs_ty,
            rhs_ty
        )));
    }
    store_if_result(ctx, inst)
}

/// Returns true when either comparison operand is a `?ptr<T>`, compared through PHP's runtime
/// tables (a plain pointer keeps its unsupported diagnostic).
fn has_nullable_pointer_operand(ctx: &FunctionContext<'_>, lhs: ValueId, rhs: ValueId) -> Result<bool> {
    Ok(crate::types::is_nullable_pointer_type(&ctx.raw_value_php_type(lhs)?)
        || crate::types::is_nullable_pointer_type(&ctx.raw_value_php_type(rhs)?))
}

/// Returns true when a PHP type can be boxed into a `Mixed` cell and handed to
/// `__rt_mixed_loose_eq`, the runtime implementation of PHP's full `==` table.
///
/// Compiler-only storage (raw pointers, buffers, packed structs) has no PHP value
/// identity, so those keep the "unsupported" diagnostic instead of silently
/// comparing as integers.
fn runtime_loose_comparable(ty: &PhpType) -> bool {
    !matches!(
        ty,
        PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_)
    )
}

/// Returns true when loose equality must compare a bool with a string by PHP truthiness.
fn string_bool_comparable(lhs_ty: &PhpType, rhs_ty: &PhpType) -> bool {
    matches!((lhs_ty, rhs_ty), (PhpType::Bool, PhpType::Str) | (PhpType::Str, PhpType::Bool))
}

/// Returns true when loose equality must compare null with the empty string.
fn string_null_comparable(lhs_ty: &PhpType, rhs_ty: &PhpType) -> bool {
    matches!(
        (lhs_ty, rhs_ty),
        (PhpType::Void | PhpType::Never, PhpType::Str)
            | (PhpType::Str, PhpType::Void | PhpType::Never)
    )
}

/// Returns true when loose equality must parse a string as a PHP numeric string.
fn string_numeric_comparable(lhs_ty: &PhpType, rhs_ty: &PhpType) -> bool {
    matches!((lhs_ty, rhs_ty), (PhpType::Int | PhpType::Float, PhpType::Str))
        || matches!((lhs_ty, rhs_ty), (PhpType::Str, PhpType::Int | PhpType::Float))
}

/// Returns true when loose equality compares two numeric operands with at least
/// one float (`1.5 == 1`): both sides are promoted to float and compared
/// numerically, matching PHP (`1.0 == 1` is true, `1.5 == 1` is false). Bool is
/// excluded because PHP compares a bool operand by truthiness, and string/mixed
/// operands are handled by their own branches above.
fn float_numeric_comparable(lhs_ty: &PhpType, rhs_ty: &PhpType) -> bool {
    let numeric = |ty: &PhpType| matches!(ty, PhpType::Int | PhpType::Float);
    (*lhs_ty == PhpType::Float || *rhs_ty == PhpType::Float) && numeric(lhs_ty) && numeric(rhs_ty)
}

/// Returns true when loose equality involves a `Mixed` operand and a numeric
/// (`Int`/`Float`) operand. Runtime tags still decide the exact PHP rule:
/// float/int/null payloads compare numerically, strings use numeric-string
/// parsing, booleans compare by truthiness, resources compare through their PHP
/// display id, objects convert to one with a warning, and arrays never equal numbers.
fn mixed_numeric_comparable(lhs_ty: &PhpType, rhs_ty: &PhpType) -> bool {
    let numeric = |ty: &PhpType| matches!(ty, PhpType::Int | PhpType::Float);
    let one_mixed = *lhs_ty == PhpType::Mixed || *rhs_ty == PhpType::Mixed;
    let one_numeric = numeric(lhs_ty) || numeric(rhs_ty);
    one_mixed && one_numeric
}

/// Emits loose equality for a `Mixed` vs numeric (`Int`/`Float`) pair using
/// the runtime Mixed tag before choosing the comparison rule.
fn emit_mixed_numeric_compare(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    lhs_ty: &PhpType,
    rhs: ValueId,
    rhs_ty: &PhpType,
    is_equal: bool,
) -> Result<()> {
    let (mixed_value, numeric_value, numeric_ty) = if *lhs_ty == PhpType::Mixed {
        (lhs, rhs, rhs_ty)
    } else {
        (rhs, lhs, lhs_ty)
    };
    let float_reg = abi::float_result_reg(ctx.emitter);
    load_numeric_to_float_reg(ctx, numeric_value, numeric_ty, float_reg)?;
    abi::emit_push_float_reg(ctx.emitter, float_reg);
    ctx.load_value_to_result(mixed_value)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");

    let string_label = ctx.next_label("mixed_numeric_string");
    let bool_label = ctx.next_label("mixed_numeric_bool");
    let resource_label = ctx.next_label("mixed_numeric_resource");
    let object_label = ctx.next_label("mixed_numeric_object");
    let non_scalar_label = ctx.next_label("mixed_numeric_non_scalar");
    let done_label = ctx.next_label("mixed_numeric_done");
    let integer_label = (*numeric_ty == PhpType::Int)
        .then(|| ctx.next_label("mixed_numeric_integer"));
    if let Some(label) = &integer_label {
        // Unbox tag zero denotes an integer. Preserve all 64 payload bits on this path.
        abi::emit_branch_if_int_result_zero(ctx.emitter, label);
    }
    emit_mixed_numeric_tag_dispatch(
        ctx,
        &string_label,
        &bool_label,
        &resource_label,
        &object_label,
        &non_scalar_label,
    );

    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
    emit_compare_current_float_with_saved_numeric(ctx, is_equal);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&string_label);
    emit_mixed_numeric_string_compare(ctx, is_equal, &done_label);

    ctx.emitter.label(&bool_label);
    emit_mixed_numeric_bool_compare(ctx, is_equal);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&non_scalar_label);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    emit_bool_literal(ctx, !is_equal);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&resource_label);
    emit_mixed_numeric_resource_compare(ctx, numeric_value, numeric_ty, is_equal)?;
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&object_label);
    emit_mixed_numeric_object_compare(ctx, numeric_ty, is_equal, &non_scalar_label);
    abi::emit_jump(ctx.emitter, &done_label);

    if let Some(label) = integer_label {
        ctx.emitter.label(&label);
        emit_exact_mixed_int_compare(ctx, numeric_value, is_equal)?;
    }
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Warns for a borrowed object or Closure, then compares numeric one without boxing.
fn emit_mixed_numeric_object_compare(
    ctx: &mut FunctionContext<'_>,
    numeric_ty: &PhpType,
    is_equal: bool,
    non_object: &str,
) {
    let checked = ctx.next_label("mixed_numeric_object_checked");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #10");                             // ordinary objects already have PHP object identity
            ctx.emitter.instruction(&format!("b.ne {checked}"));                // only callable descriptors need their object handle checked
            crate::codegen_support::callable_descriptor::emit_require_object_handle(ctx.emitter, "x1", non_object);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 10");                             // ordinary objects already have PHP object identity
            ctx.emitter.instruction(&format!("jne {checked}"));                 // only callable descriptors need their object handle checked
            crate::codegen_support::callable_descriptor::emit_require_object_handle(ctx.emitter, "rdi", non_object);
        }
    }
    ctx.emitter.label(&checked);
    let kind = i64::from(*numeric_ty == PhpType::Float);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #10");                             // callable descriptors use the fixed Closure spelling
            ctx.emitter.instruction("cset x3, eq");                             // select Closure metadata before replacing the runtime tag
            ctx.emitter.instruction("mov x0, x1");                              // borrow the unboxed object for its class name
            abi::emit_load_int_immediate(ctx.emitter, "x1", kind);
            ctx.emitter.instruction("mov x2, #0");                              // allow the warning helper to discover an eval owner context
            abi::emit_call_label(ctx.emitter, "__rt_sprintf_warn_object_numeric");
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rsi", kind);
            ctx.emitter.instruction("xor edx, edx");                            // allow the warning helper to discover an eval owner context
            ctx.emitter.instruction("cmp rax, 10");                             // callable descriptors use the fixed Closure spelling
            ctx.emitter.instruction("sete cl");                                 // select Closure metadata without inspecting its descriptor
            ctx.emitter.instruction("movzx ecx, cl");                           // normalize the Closure class selector
            abi::emit_call_label(ctx.emitter, "__rt_sprintf_warn_object_numeric_x64");
        }
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    abi::emit_int_result_to_float_result(ctx.emitter);
    emit_compare_current_float_with_saved_numeric(ctx, is_equal);
}

/// Compares an unboxed integer payload exactly, discarding the saved float approximation.
fn emit_exact_mixed_int_compare(
    ctx: &mut FunctionContext<'_>,
    numeric_value: ValueId,
    is_equal: bool,
) -> Result<()> {
    let payload_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    };
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    abi::emit_push_reg(ctx.emitter, payload_reg);
    ctx.load_value_to_result(numeric_value)?;
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, scratch);
    emit_compare_reg_with_result(ctx, scratch, is_equal);
    Ok(())
}

/// Compares a boxed resource through its PHP display id instead of its native payload.
fn emit_mixed_numeric_resource_compare(
    ctx: &mut FunctionContext<'_>,
    numeric_value: ValueId,
    numeric_ty: &PhpType,
    is_equal: bool,
) -> Result<()> {
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
    if *numeric_ty == PhpType::Int {
        abi::emit_release_temporary_stack(ctx.emitter, 16);
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        ctx.load_value_to_result(numeric_value)?;
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_pop_reg(ctx.emitter, scratch);
        emit_compare_reg_with_result(ctx, scratch, is_equal);
    } else {
        debug_assert_eq!(*numeric_ty, PhpType::Float);
        abi::emit_int_result_to_float_result(ctx.emitter);
        emit_compare_current_float_with_saved_numeric(ctx, is_equal);
    }
    Ok(())
}

/// Branches from a Mixed-vs-number loose comparison to tag-specific rules.
fn emit_mixed_numeric_tag_dispatch(
    ctx: &mut FunctionContext<'_>,
    string_label: &str,
    bool_label: &str,
    resource_label: &str,
    object_label: &str,
    non_scalar_label: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #1");                              // check whether the mixed payload is a string
            ctx.emitter.instruction(&format!("b.eq {}", string_label));         // use PHP numeric-string comparison for string payloads
            ctx.emitter.instruction("cmp x0, #3");                              // check whether the mixed payload is a boolean
            ctx.emitter.instruction(&format!("b.eq {}", bool_label));           // use PHP truthiness comparison for boolean payloads
            ctx.emitter.instruction("cmp x0, #4");                              // check whether the mixed payload is an indexed array
            ctx.emitter.instruction(&format!("b.eq {}", non_scalar_label));     // arrays are never loosely equal to numeric operands
            ctx.emitter.instruction("cmp x0, #5");                              // check whether the mixed payload is an associative array
            ctx.emitter.instruction(&format!("b.eq {}", non_scalar_label));     // hashes are never loosely equal to numeric operands
            ctx.emitter.instruction("cmp x0, #6");                              // check whether the mixed payload is an object
            ctx.emitter.instruction(&format!("b.eq {}", object_label));         // objects convert to one and emit PHP's numeric warning
            ctx.emitter.instruction("cmp x0, #10");                             // check whether the mixed payload is a Closure descriptor
            ctx.emitter.instruction(&format!("b.eq {}", object_label));         // Closure values convert to one with their class warning
            ctx.emitter.instruction("cmp x0, #9");                              // check whether the mixed payload is a resource
            ctx.emitter.instruction(&format!("b.eq {}", resource_label));       // resources compare through their PHP display id
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 1");                              // check whether the mixed payload is a string
            ctx.emitter.instruction(&format!("je {}", string_label));           // use PHP numeric-string comparison for string payloads
            ctx.emitter.instruction("cmp rax, 3");                              // check whether the mixed payload is a boolean
            ctx.emitter.instruction(&format!("je {}", bool_label));             // use PHP truthiness comparison for boolean payloads
            ctx.emitter.instruction("cmp rax, 4");                              // check whether the mixed payload is an indexed array
            ctx.emitter.instruction(&format!("je {}", non_scalar_label));       // arrays are never loosely equal to numeric operands
            ctx.emitter.instruction("cmp rax, 5");                              // check whether the mixed payload is an associative array
            ctx.emitter.instruction(&format!("je {}", non_scalar_label));       // hashes are never loosely equal to numeric operands
            ctx.emitter.instruction("cmp rax, 6");                              // check whether the mixed payload is an object
            ctx.emitter.instruction(&format!("je {}", object_label));           // objects convert to one and emit PHP's numeric warning
            ctx.emitter.instruction("cmp rax, 10");                             // check whether the mixed payload is a Closure descriptor
            ctx.emitter.instruction(&format!("je {}", object_label));           // Closure values convert to one with their class warning
            ctx.emitter.instruction("cmp rax, 9");                              // check whether the mixed payload is a resource
            ctx.emitter.instruction(&format!("je {}", resource_label));         // resources compare through their PHP display id
        }
    }
}

/// Compares the current float result against the saved numeric operand.
fn emit_compare_current_float_with_saved_numeric(ctx: &mut FunctionContext<'_>, is_equal: bool) {
    let sec_reg = secondary_float_reg(ctx.emitter.target.arch);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("fmov {}, d0", sec_reg));          // preserve the mixed numeric payload as the right comparison operand
            abi::emit_pop_float_reg(ctx.emitter, "d0");
            ctx.emitter.instruction(&format!("fcmp d0, {}", sec_reg));          // compare the numeric operand against the mixed numeric payload
            ctx.emitter.instruction(
                &format!("cset x0, {}", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize equality as boolean
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("movsd {}, xmm0", sec_reg));       // preserve the mixed numeric payload as the right comparison operand
            abi::emit_pop_float_reg(ctx.emitter, "xmm0");
            ctx.emitter.instruction(&format!("ucomisd xmm0, {}", sec_reg));     // compare the numeric operand against the mixed numeric payload
            emit_x86_64_float_equality_result(ctx, is_equal);
            ctx.emitter.instruction("movzx rax, al");                           // widen the mixed numeric equality byte into the result register
        }
    }
}

/// Compares an unboxed Mixed string payload against the saved numeric operand.
fn emit_mixed_numeric_string_compare(
    ctx: &mut FunctionContext<'_>,
    is_equal: bool,
    done_label: &str,
) {
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rax, rdi");                                // move the unboxed string pointer into the string result register
    }
    abi::emit_call_label(ctx.emitter, "__rt_str_to_number");
    let false_label = ctx.next_label("mixed_numeric_string_false");
    let saved_float_reg = secondary_float_reg(ctx.emitter.target.arch);
    abi::emit_pop_float_reg(ctx.emitter, saved_float_reg);
    emit_branch_if_current_flag_false(ctx, &false_label);
    emit_compare_saved_float_with_parsed_string(ctx);
    emit_float_bool_from_flags(ctx, is_equal);
    abi::emit_jump(ctx.emitter, done_label);
    ctx.emitter.label(&false_label);
    emit_bool_literal(ctx, !is_equal);
    abi::emit_jump(ctx.emitter, done_label);
}

/// Compares a Mixed boolean payload against the saved numeric operand by PHP truthiness.
fn emit_mixed_numeric_bool_compare(ctx: &mut FunctionContext<'_>, is_equal: bool) {
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    let float_reg = abi::float_result_reg(ctx.emitter);
    abi::emit_pop_float_reg(ctx.emitter, float_reg);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fcmp d0, #0.0");                           // compare the numeric operand against PHP false
            ctx.emitter.instruction("cset x0, ne");                             // materialize numeric truthiness, treating NaN as truthy
            ctx.emitter.instruction("cmp x0, x1");                              // compare numeric truthiness with the mixed boolean payload
            ctx.emitter.instruction(
                &format!("cset x0, {}", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize boolean loose equality
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("xorpd xmm1, xmm1");                        // materialize a zero float for numeric truthiness
            ctx.emitter.instruction("ucomisd xmm0, xmm1");                      // compare the numeric operand against PHP false
            ctx.emitter.instruction("setne al");                                // mark nonzero numeric operands as truthy
            ctx.emitter.instruction("setp r10b");                               // mark unordered NaN operands as truthy
            ctx.emitter.instruction("or al, r10b");                             // merge nonzero and unordered truthiness
            ctx.emitter.instruction("movzx rax, al");                           // widen numeric truthiness into the result register
            ctx.emitter.instruction("cmp rax, rdi");                            // compare numeric truthiness with the mixed boolean payload
            ctx.emitter.instruction(
                &format!("set{} al", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize boolean loose equality
            ctx.emitter.instruction("movzx rax, al");                           // widen the boolean equality byte into the result register
        }
    }
}

/// Emits loose equality for bool/string operands using PHP truthiness rules.
fn emit_bool_string_loose_eq(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    lhs_ty: &PhpType,
    rhs: ValueId,
    rhs_ty: &PhpType,
    is_equal: bool,
) -> Result<()> {
    let (bool_value, string_value) = if *lhs_ty == PhpType::Bool {
        (lhs, rhs)
    } else {
        debug_assert_eq!(*rhs_ty, PhpType::Bool);
        (rhs, lhs)
    };
    let bool_reg = abi::tertiary_scratch_reg(ctx.emitter);
    load_intish_value(ctx, bool_value, bool_reg, true)?;
    ctx.load_value_to_result(string_value)?;
    emit_string_truthiness_to_result(ctx);
    emit_compare_reg_with_result(ctx, bool_reg, is_equal);
    Ok(())
}

/// Emits loose equality for null/string operands using PHP's empty-string rule.
fn emit_null_string_loose_eq(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    lhs_ty: &PhpType,
    rhs: ValueId,
    _rhs_ty: &PhpType,
    is_equal: bool,
) -> Result<()> {
    let string_value = if *lhs_ty == PhpType::Str { lhs } else { rhs };
    ctx.load_value_to_result(string_value)?;
    emit_compare_current_string_length_to_zero(ctx, is_equal);
    Ok(())
}

/// Emits loose equality for number/string operands using PHP numeric-string parsing.
fn emit_numeric_string_loose_eq(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    lhs_ty: &PhpType,
    rhs: ValueId,
    rhs_ty: &PhpType,
    is_equal: bool,
) -> Result<()> {
    let (numeric_value, numeric_ty, string_value) = if *lhs_ty == PhpType::Str {
        (rhs, rhs_ty, lhs)
    } else {
        (lhs, lhs_ty, rhs)
    };
    load_numeric_to_float_reg(ctx, numeric_value, numeric_ty, abi::float_result_reg(ctx.emitter))?;
    abi::emit_push_float_reg(ctx.emitter, abi::float_result_reg(ctx.emitter));
    ctx.load_value_to_result(string_value)?;
    abi::emit_call_label(ctx.emitter, "__rt_str_to_number");
    let false_label = ctx.next_label("loose_numeric_string_false");
    let done_label = ctx.next_label("loose_numeric_string_done");
    let saved_float_reg = secondary_float_reg(ctx.emitter.target.arch);
    abi::emit_pop_float_reg(ctx.emitter, saved_float_reg);
    emit_branch_if_current_flag_false(ctx, &false_label);
    emit_compare_saved_float_with_parsed_string(ctx);
    emit_float_bool_from_flags(ctx, is_equal);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&false_label);
    emit_bool_literal(ctx, !is_equal);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Converts the current string result register pair to PHP truthiness in the integer result register.
pub(in crate::codegen::lower_inst) fn emit_string_truthiness_to_result(ctx: &mut FunctionContext<'_>) {
    let falsy_label = ctx.next_label("str_falsy");
    let truthy_label = ctx.next_label("str_truthy");
    let done_label = ctx.next_label("str_truth_done");
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(
                &format!("cbz {}, {}", len_reg, falsy_label)
            );                                                                  // empty strings are falsy
            ctx.emitter.instruction(&format!("cmp {}, #1", len_reg));           // check whether this can be the special string "0"
            ctx.emitter.instruction(&format!("b.ne {}", truthy_label));         // non-empty strings longer than one byte are truthy
            ctx.emitter.instruction(&format!("ldrb w9, [{}]", ptr_reg));        // load the only string byte for the PHP "0" exception
            ctx.emitter.instruction("cmp w9, #48");                             // compare the byte with ASCII '0'
            ctx.emitter.instruction(&format!("b.eq {}", falsy_label));          // the exact string "0" is falsy
            ctx.emitter.label(&truthy_label);
            ctx.emitter.instruction("mov x0, #1");                              // materialize string truthiness as true
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the falsy path
            ctx.emitter.label(&falsy_label);
            ctx.emitter.instruction("mov x0, #0");                              // materialize string truthiness as false
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            let scratch = abi::temp_int_reg(ctx.emitter.target);
            ctx.emitter.instruction(&format!("test {}, {}", len_reg, len_reg)); // empty strings are falsy
            ctx.emitter.instruction(&format!("je {}", falsy_label));            // branch to the falsy path for empty strings
            ctx.emitter.instruction(&format!("cmp {}, 1", len_reg));            // check whether this can be the special string "0"
            ctx.emitter.instruction(&format!("jne {}", truthy_label));          // non-empty strings longer than one byte are truthy
            ctx.emitter.instruction(
                &format!("movzx {}d, BYTE PTR [{}]", scratch, ptr_reg)
            );                                                                  // load the only string byte for the PHP "0" exception
            ctx.emitter.instruction(&format!("cmp {}d, 48", scratch));          // compare the byte with ASCII '0'
            ctx.emitter.instruction(&format!("je {}", falsy_label));            // the exact string "0" is falsy
            ctx.emitter.label(&truthy_label);
            ctx.emitter.instruction("mov rax, 1");                              // materialize string truthiness as true
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the falsy path
            ctx.emitter.label(&falsy_label);
            ctx.emitter.instruction("mov rax, 0");                              // materialize string truthiness as false
            ctx.emitter.label(&done_label);
        }
    }
}

/// Compares the current string length register against zero and materializes equality.
fn emit_compare_current_string_length_to_zero(ctx: &mut FunctionContext<'_>, is_equal: bool) {
    let (_, len_reg) = abi::string_result_regs(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #0", len_reg));           // compare the string length with the empty string for null loose equality
            ctx.emitter.instruction(
                &format!("cset x0, {}", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize the null/string loose comparison result
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, 0", len_reg));            // compare the string length with the empty string for null loose equality
            ctx.emitter.instruction(
                &format!("set{} al", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize the null/string loose comparison byte
            ctx.emitter.instruction("movzx rax, al");                           // widen the loose comparison byte into the integer result register
        }
    }
}

/// Branches to `label` when `__rt_str_to_number` reported a non-numeric string.
fn emit_branch_if_current_flag_false(ctx: &mut FunctionContext<'_>, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // test whether string-to-number parsing failed
            ctx.emitter.instruction(&format!("b.eq {}", label));                // branch when the string was not numeric
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // test whether string-to-number parsing failed
            ctx.emitter.instruction(&format!("je {}", label));                  // branch when the string was not numeric
        }
    }
}

/// Compares the saved numeric operand with the parsed string number.
fn emit_compare_saved_float_with_parsed_string(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fcmp d1, d0");                             // compare the numeric operand against the parsed numeric string
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("ucomisd xmm1, xmm0");                      // compare the numeric operand against the parsed numeric string
        }
    }
}

/// Materializes the current floating-point equality flags as a PHP boolean.
fn emit_float_bool_from_flags(ctx: &mut FunctionContext<'_>, is_equal: bool) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(
                &format!("cset x0, {}", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize numeric-string equality as boolean
        }
        Arch::X86_64 => {
            emit_x86_64_float_equality_result(ctx, is_equal);
            ctx.emitter.instruction("movzx rax, al");                           // widen the numeric-string equality byte into the integer result register
        }
    }
}

/// Materializes float equality from x86_64 flags, treating unordered as unequal.
fn emit_x86_64_float_equality_result(ctx: &mut FunctionContext<'_>, is_equal: bool) {
    if is_equal {
        ctx.emitter.instruction("sete al");                                     // materialize ordered float equality in the low byte
        ctx.emitter.instruction("setnp r10b");                                  // materialize whether the comparison was ordered
        ctx.emitter.instruction("and al, r10b");                                // clear equality for unordered NaN comparisons
    } else {
        ctx.emitter.instruction("setne al");                                    // materialize ordered float inequality in the low byte
        ctx.emitter.instruction("setp r10b");                                   // materialize unordered NaN comparison as true for !=
        ctx.emitter.instruction("or al, r10b");                                 // merge ordered inequality with unordered inequality
    }
}

/// Compares an integer register with the canonical integer result and materializes equality.
fn emit_compare_reg_with_result(ctx: &mut FunctionContext<'_>, lhs_reg: &str, is_equal: bool) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(
                &format!("cmp {}, {}", lhs_reg, result_reg)
            );                                                                  // compare scalar integer operands exactly
            ctx.emitter.instruction(
                &format!("cset x0, {}", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize integer equality as boolean
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(
                &format!("cmp {}, {}", lhs_reg, result_reg)
            );                                                                  // compare scalar integer operands exactly
            ctx.emitter.instruction(
                &format!("set{} al", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize integer equality in the low byte
            ctx.emitter.instruction("movzx rax, al");                           // widen the equality byte into the integer result register
        }
    }
}

/// Lowers the scalar spaceship operator, returning -1, 0, or 1.
pub(super) fn lower_spaceship(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    let lhs_ty = ctx.value_php_type(lhs)?;
    let rhs_ty = ctx.value_php_type(rhs)?;
    if needs_runtime_ordering_compare(&lhs_ty)
        || needs_runtime_ordering_compare(&rhs_ty)
        || is_string_ordering_pair(&lhs_ty, &rhs_ty)
        || has_nullable_pointer_operand(ctx, lhs, rhs)?
    {
        emit_runtime_ordering_compare(ctx, lhs, &lhs_ty, rhs, &rhs_ty)?;
        return store_if_result(ctx, inst);
    }
    let uses_float_compare = lhs_ty == PhpType::Float || rhs_ty == PhpType::Float;
    if uses_float_compare {
        emit_numeric_float_compare(ctx, lhs, &lhs_ty, rhs, &rhs_ty)?;
    } else if spaceship_static_intish(&lhs_ty) && spaceship_static_intish(&rhs_ty) {
        emit_numeric_int_compare(ctx, lhs, rhs)?;
    } else {
        emit_php_runtime_compare(ctx, lhs, &lhs_ty, rhs, &rhs_ty)?;
        return store_if_result(ctx, inst);
    }
    emit_spaceship_result(ctx, uses_float_compare);
    store_if_result(ctx, inst)
}

/// Returns whether spaceship can compare a statically integer-like payload without runtime tags.
fn spaceship_static_intish(ty: &PhpType) -> bool {
    matches!(
        ty,
        PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never | PhpType::TaggedScalar
    )
}

/// Compares arbitrary PHP runtime values through the shared unboxed comparison table.
fn emit_php_runtime_compare(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    lhs_ty: &PhpType,
    rhs: ValueId,
    rhs_ty: &PhpType,
) -> Result<()> {
    let left_box_temp = !is_mixed_like(lhs_ty);
    let right_box_temp = !is_mixed_like(rhs_ty);
    materialize_value_as_mixed(ctx, lhs, lhs_ty)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    materialize_value_as_mixed(ctx, rhs, rhs_ty)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));

    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 16);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_push_reg(ctx.emitter, "x1");
            abi::emit_push_reg(ctx.emitter, "x2");
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 48);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            ctx.emitter.instruction("mov x5, x2");                              // stage the right high payload word for PHP comparison
            ctx.emitter.instruction("mov x4, x1");                              // stage the right low payload word for PHP comparison
            ctx.emitter.instruction("mov x3, x0");                              // stage the right runtime tag for PHP comparison
            abi::emit_pop_reg(ctx.emitter, "x2");
            abi::emit_pop_reg(ctx.emitter, "x1");
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 16);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            abi::emit_push_reg(ctx.emitter, "rax");
            abi::emit_push_reg(ctx.emitter, "rdi");
            abi::emit_push_reg(ctx.emitter, "rdx");
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 48);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            ctx.emitter.instruction("mov r9, rdx");                             // stage the right high payload word for PHP comparison
            ctx.emitter.instruction("mov r8, rdi");                             // stage the right low payload word for PHP comparison
            ctx.emitter.instruction("mov rcx, rax");                            // stage the right runtime tag for PHP comparison
            abi::emit_pop_reg(ctx.emitter, "rdx");
            abi::emit_pop_reg(ctx.emitter, "rsi");
            abi::emit_pop_reg(ctx.emitter, "rdi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_php_compare");
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    if left_box_temp {
        decref_mixed_temp_at(ctx, 32);
    }
    if right_box_temp {
        decref_mixed_temp_at(ctx, 16);
    }
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    Ok(())
}

/// Lowers a PHP relational comparison whose operands require runtime tag dispatch.
///
/// The opcode is chosen while lowering the expression, from the types the operands have THEN.
/// A later EIR pass can narrow an operand and leave the opcode behind: a class constant whose
/// initializer is a nested expression (`16 * 1024 * 1024`) lowers as a runtime-tagged value, so
/// `strlen($b) > self::MAX` picks `php_rel_cmp`, and constant folding then replaces the operand
/// with `const_i64 16777216`. The instruction that arrives here has two statically typed
/// operands and no runtime tag to dispatch on, which is not a malformed module — it is the same
/// comparison with better types. Two statically integer operands take the ordinary signed
/// integer predicate, which is exactly PHP's rule for `int` against `int`; every other shape is
/// boxed into `Mixed` cells and ordered by PHP's runtime comparison table, the same path a
/// runtime-tagged operand takes (`emit_runtime_ordering_compare` already boxes whichever side is
/// not `Mixed`). Reducing those to a typed opcode instead would be wrong: `2 > true` compares as
/// booleans in PHP, `"10" > "9"` compares numerically, and every NaN predicate is `false`.
pub(super) fn lower_php_rel_cmp(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if crate::codegen::stack_numeric::numeric_comparison(&ctx.numeric_values, inst, |values| {
        ctx.proves_numeric(values)
    }) {
        return super::numeric_comparisons::lower(ctx, inst);
    }
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    let lhs_ty = ctx.value_php_type(lhs)?;
    let rhs_ty = ctx.value_php_type(rhs)?;
    if !needs_runtime_ordering_compare(&lhs_ty)
        && !needs_runtime_ordering_compare(&rhs_ty)
        && lhs_ty.codegen_repr() == PhpType::Int
        && rhs_ty.codegen_repr() == PhpType::Int
    {
        return super::local_loads::lower_int_compare(ctx, inst);
    }
    emit_runtime_ordering_compare(ctx, lhs, &lhs_ty, rhs, &rhs_ty)?;
    emit_runtime_relational_result(ctx, super::expect_cmp_predicate(inst)?)?;
    store_if_result(ctx, inst)
}

/// Returns true when PHP ordering must inspect an operand's runtime tag.
fn needs_runtime_ordering_compare(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::TaggedScalar)
}

/// Returns true when both operands are plain strings, which order through the same runtime
/// rule without either side carrying a tag.
///
/// `<` on two strings compares them NUMERICALLY when both are numeric strings and
/// byte-wise otherwise, so it cannot use `StrCmp`'s lexicographic `__rt_strcmp`. The
/// ordering helper implements that rule already; `emit_runtime_ordering_compare` boxes the
/// plain operands on the way in (issue #507).
fn is_string_ordering_pair(lhs_ty: &PhpType, rhs_ty: &PhpType) -> bool {
    matches!(lhs_ty.codegen_repr(), PhpType::Str)
        && matches!(rhs_ty.codegen_repr(), PhpType::Str)
}

/// Compares runtime-tagged operands through PHP's shared ordering table.
///
/// Leaves the normalized ordering result in the integer result register and an IEEE
/// unordered flag in the secondary scratch register. Spaceship ignores the flag; relational
/// consumers use it to map every NaN predicate to `false` as PHP requires.
fn emit_runtime_ordering_compare(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    lhs_ty: &PhpType,
    rhs: ValueId,
    rhs_ty: &PhpType,
) -> Result<()> {
    // A one-word scalar (or an inline `?int`) already IS its runtime triple: boxing it into a
    // heap cell only to unbox it again cost two allocations per comparison in a hot loop.
    let left_direct = direct_ordering_scalar(ctx, lhs, lhs_ty)?;
    let right_direct = direct_ordering_scalar(ctx, rhs, rhs_ty)?;
    let left_box_temp = !is_mixed_like(lhs_ty) && left_direct.is_none();
    let right_box_temp = !is_mixed_like(rhs_ty) && right_direct.is_none();
    stage_ordering_operand(ctx, lhs, lhs_ty, left_direct.is_some())?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    stage_ordering_operand(ctx, rhs, rhs_ty, right_direct.is_some())?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));

    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_ordering_triple(ctx, lhs, left_direct.as_ref(), "x0", 16)?;
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            load_ordering_triple(ctx, rhs, right_direct.as_ref(), "x0", 32)?;
            ctx.emitter.instruction("mov x3, x0");                              // pass the right runtime tag to PHP ordering
            ctx.emitter.instruction("mov x4, x1");                              // pass the right low payload word to PHP ordering
            ctx.emitter.instruction("mov x5, x2");                              // pass the right high payload word to PHP ordering
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", 8);
            abi::emit_call_label(ctx.emitter, "__rt_php_compare");
        }
        Arch::X86_64 => {
            load_ordering_triple(ctx, lhs, left_direct.as_ref(), "rax", 16)?;
            abi::emit_push_reg(ctx.emitter, "rax");
            abi::emit_push_reg_pair(ctx.emitter, "rdi", "rdx");
            load_ordering_triple(ctx, rhs, right_direct.as_ref(), "rax", 32)?;
            ctx.emitter.instruction("mov rcx, rax");                            // pass the right runtime tag to PHP ordering
            ctx.emitter.instruction("mov r8, rdi");                             // pass the right low payload word to PHP ordering
            ctx.emitter.instruction("mov r9, rdx");                             // pass the right high payload word to PHP ordering
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdx", 8);
            abi::emit_call_label(ctx.emitter, "__rt_php_compare");
        }
    }

    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match ctx.emitter.target.arch {
        Arch::AArch64 => abi::emit_push_reg(ctx.emitter, "x1"),
        Arch::X86_64 => abi::emit_push_reg(ctx.emitter, "rdx"),
    }
    if left_box_temp {
        decref_mixed_temp_at(ctx, 80);
    }
    if right_box_temp {
        decref_mixed_temp_at(ctx, 64);
    }
    abi::emit_pop_reg(ctx.emitter, abi::secondary_scratch_reg(ctx.emitter));
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    abi::emit_release_temporary_stack(ctx.emitter, 64);
    Ok(())
}

/// Returns the static shape of an operand whose runtime triple can be built in registers.
///
/// Only an `int`, a `bool`, a `float` and an inline `?int` qualify: their boxed cell would hold
/// exactly `(tag, payload, 0)`. Resources, nullable pointers, strings and every heap value keep
/// the boxed path, whose cell carries a tag or an owner these registers cannot express.
fn direct_ordering_scalar(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    ty: &PhpType,
) -> Result<Option<PhpType>> {
    let raw = ctx.raw_value_php_type(value)?;
    if crate::types::is_nullable_pointer_type(&raw) {
        return Ok(None);
    }
    Ok(match ty.codegen_repr() {
        PhpType::TaggedScalar => Some(PhpType::TaggedScalar),
        PhpType::Int if matches!(raw, PhpType::Int) => Some(PhpType::Int),
        PhpType::Bool if matches!(raw, PhpType::Bool | PhpType::False) => Some(PhpType::Bool),
        PhpType::Float if matches!(raw, PhpType::Float) => Some(PhpType::Float),
        _ => None,
    })
}

/// Pushes the operand's boxed cell, or a zero placeholder for a register-built scalar triple.
fn stage_ordering_operand(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    ty: &PhpType,
    direct: bool,
) -> Result<()> {
    if direct {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        return Ok(());
    }
    materialize_value_as_mixed(ctx, value, ty)
}

/// Leaves an operand's `(tag, lo, hi)` triple in the `__rt_mixed_unbox` result registers.
///
/// A boxed operand is reloaded from its temporary stack slot and unboxed; a direct scalar is
/// rebuilt from its own value, so no heap cell exists for it.
fn load_ordering_triple(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    direct: Option<&PhpType>,
    box_reg: &str,
    box_offset: usize,
) -> Result<()> {
    let Some(direct) = direct else {
        abi::emit_load_temporary_stack_slot(ctx.emitter, box_reg, box_offset);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        return Ok(());
    };
    ctx.load_value_to_result(value)?;
    match (ctx.emitter.target.arch, direct) {
        (Arch::AArch64, PhpType::TaggedScalar) => {
            ctx.emitter.instruction("mov x9, x0");                              // stage the inline scalar payload
            ctx.emitter.instruction("mov x0, x1");                              // the inline tag is already the runtime value tag
            ctx.emitter.instruction("mov x1, x9");                              // the payload becomes the triple's low word
            ctx.emitter.instruction("mov x2, xzr");                             // inline scalars never use the high word
        }
        (Arch::AArch64, PhpType::Float) => {
            ctx.emitter.instruction("fmov x1, d0");                             // the float bits become the triple's low word
            ctx.emitter.instruction("mov x2, xzr");                             // floats never use the high word
            ctx.emitter.instruction("mov x0, #2");                              // runtime tag 2 = float
        }
        (Arch::AArch64, scalar) => {
            ctx.emitter.instruction("mov x1, x0");                              // the scalar payload becomes the triple's low word
            ctx.emitter.instruction("mov x2, xzr");                             // one-word scalars never use the high word
            ctx.emitter.instruction(&format!(
                "mov x0, #{}",
                crate::codegen::runtime_value_tag(scalar)
            ));                                                                 // the static runtime tag of this scalar
        }
        (Arch::X86_64, PhpType::TaggedScalar) => {
            ctx.emitter.instruction("mov rdi, rax");                            // the payload becomes the triple's low word
            ctx.emitter.instruction("mov rax, rdx");                            // the inline tag is already the runtime value tag
            ctx.emitter.instruction("xor edx, edx");                            // inline scalars never use the high word
        }
        (Arch::X86_64, PhpType::Float) => {
            ctx.emitter.instruction("movq rdi, xmm0");                          // the float bits become the triple's low word
            ctx.emitter.instruction("xor edx, edx");                            // floats never use the high word
            ctx.emitter.instruction("mov eax, 2");                              // runtime tag 2 = float
        }
        (Arch::X86_64, scalar) => {
            ctx.emitter.instruction("mov rdi, rax");                            // the scalar payload becomes the triple's low word
            ctx.emitter.instruction("xor edx, edx");                            // one-word scalars never use the high word
            ctx.emitter.instruction(&format!(
                "mov eax, {}",
                crate::codegen::runtime_value_tag(scalar)
            ));                                                                 // the static runtime tag of this scalar
        }
    }
    Ok(())
}

/// Applies a signed relational predicate to a PHP ordering result, rejecting unordered NaN.
fn emit_runtime_relational_result(
    ctx: &mut FunctionContext<'_>,
    predicate: crate::ir::CmpPredicate,
) -> Result<()> {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let unordered_reg = abi::secondary_scratch_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, #0", result_reg));               // compare the normalized PHP ordering result against zero
            ctx.emitter.instruction(&format!(
                "cset {}, {}",
                result_reg,
                super::aarch64_condition(predicate)?
            ));                                                                 // materialize the requested signed relational predicate
            ctx.emitter
                .instruction(&format!("cmp {}, #0", unordered_reg));            // test whether numeric comparison encountered NaN
            ctx.emitter.instruction(&format!(
                "csel {}, xzr, {}, ne",
                result_reg, result_reg
            ));                                                                 // force every unordered PHP relational comparison to false
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, 0", result_reg));                // compare the normalized PHP ordering result against zero
            ctx.emitter.instruction(&format!(
                "set{} al",
                super::x86_64_condition(predicate)?
            ));                                                                 // materialize the requested signed relational predicate
            ctx.emitter
                .instruction(&format!("movzx {}, al", result_reg));             // widen the relational predicate byte to the result register
            ctx.emitter.instruction("xor r11d, r11d");                          // prepare the false value for unordered selection
            ctx.emitter.instruction(&format!(
                "test {}, {}",
                unordered_reg, unordered_reg
            ));                                                                 // test whether numeric comparison encountered NaN
            ctx.emitter.instruction(&format!("cmovne {}, r11", result_reg));    // force every unordered PHP relational comparison to false
        }
    }
    Ok(())
}

/// Returns true for scalar values whose loose comparison can use integer slots.
///
/// `Mixed` is deliberately excluded: it can hold a string, array, object, or float, each of
/// which requires PHP's runtime loose-comparison table rather than integer coercion.
fn intish_or_null(ty: &PhpType) -> bool {
    matches!(
        ty,
        PhpType::Int
            | PhpType::Bool
            | PhpType::Void
            | PhpType::Never
            | PhpType::TaggedScalar
    )
}

/// Returns true when both loose-equality operands have statically int-like representations.
fn loose_intish_comparable(lhs_ty: &PhpType, rhs_ty: &PhpType) -> bool {
    // Boxed runtime tags must select PHP's rule, not an integer coercion of every payload.
    !matches!(lhs_ty, PhpType::Mixed) && !matches!(rhs_ty, PhpType::Mixed)
        && intish_or_null(lhs_ty) && intish_or_null(rhs_ty)
}

/// Emits the target compare instruction for integer-like spaceship operands.
fn emit_numeric_int_compare(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    rhs: ValueId,
) -> Result<()> {
    let lhs_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "r10",
    };
    let rhs_reg = abi::int_result_reg(ctx.emitter);
    load_intish_value(ctx, lhs, lhs_reg, false)?;
    abi::emit_push_reg(ctx.emitter, lhs_reg);
    load_intish_value(ctx, rhs, rhs_reg, false)?;
    abi::emit_pop_reg(ctx.emitter, lhs_reg);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x1, x0");                              // compare left and right integer operands for spaceship ordering
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, {}", lhs_reg, rhs_reg));  // compare left and right integer operands for spaceship ordering
        }
    }
    Ok(())
}

/// Emits the target compare instruction for float-capable spaceship operands.
fn emit_numeric_float_compare(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    lhs_ty: &PhpType,
    rhs: ValueId,
    rhs_ty: &PhpType,
) -> Result<()> {
    load_numeric_to_float_reg(ctx, lhs, lhs_ty, secondary_float_reg(ctx.emitter.target.arch))?;
    load_numeric_to_float_reg(ctx, rhs, rhs_ty, abi::float_result_reg(ctx.emitter))?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fcmp d1, d0");                             // compare left and right float operands for spaceship ordering
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("ucomisd xmm1, xmm0");                      // compare left and right float operands for spaceship ordering
        }
    }
    Ok(())
}

/// Loads a numeric scalar into a selected floating-point register.
fn load_numeric_to_float_reg(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    ty: &PhpType,
    float_reg: &str,
) -> Result<()> {
    match ty {
        PhpType::Float => {
            ctx.load_value_to_reg(value, float_reg)?;
        }
        PhpType::Int | PhpType::Bool => {
            let int_reg = abi::int_result_reg(ctx.emitter);
            ctx.load_value_to_reg(value, int_reg)?;
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(
                        &format!("scvtf {}, {}", float_reg, int_reg)
                    );                                                          // promote integer spaceship operand to float
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(
                        &format!("cvtsi2sd {}, {}", float_reg, int_reg)
                    );                                                          // promote integer spaceship operand to float
                }
            }
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(
                        &format!("scvtf {}, x0", float_reg)
                    );                                                          // promote null spaceship operand to 0.0
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(
                        &format!("cvtsi2sd {}, rax", float_reg)
                    );                                                          // promote null spaceship operand to 0.0
                }
            }
        }
        PhpType::Mixed => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            move_float_result_to_reg(ctx, float_reg);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "float spaceship for PHP type {:?}",
                other
            )))
        }
    }
    Ok(())
}

/// Moves the current float result into the requested comparison register.
fn move_float_result_to_reg(ctx: &mut FunctionContext<'_>, reg: &str) {
    let result_reg = abi::float_result_reg(ctx.emitter);
    if reg == result_reg {
        return;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("fmov {}, {}", reg, result_reg));  // preserve the normalized mixed float comparison operand
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("movapd {}, {}", reg, result_reg)); // preserve the normalized mixed float comparison operand
        }
    }
}

/// Materializes the result of the most recent compare as a spaceship integer.
fn emit_spaceship_result(ctx: &mut FunctionContext<'_>, uses_float_compare: bool) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            if uses_float_compare {
                let unordered_label = ctx.next_label("spaceship_unordered");
                let done_label = ctx.next_label("spaceship_done");
                ctx.emitter.instruction(&format!("b.vs {}", unordered_label));  // PHP treats any NaN spaceship comparison as greater
                ctx.emitter.instruction("cset x0, gt");                         // set result to 1 when left is greater than right
                ctx.emitter.instruction("csinv x0, x0, xzr, ge");               // keep 1/0 for greater/equal, or produce -1 for less
                ctx.emitter.instruction(&format!("b {}", done_label));          // skip the unordered NaN result
                ctx.emitter.label(&unordered_label);
                ctx.emitter.instruction("mov x0, #1");                          // unordered float comparisons produce spaceship result 1
                ctx.emitter.label(&done_label);
                return;
            }
            ctx.emitter.instruction("cset x0, gt");                             // set result to 1 when left is greater than right
            ctx.emitter.instruction("csinv x0, x0, xzr, ge");                   // keep 1/0 for greater/equal, or produce -1 for less
        }
        Arch::X86_64 => {
            let greater_label = ctx.next_label("spaceship_gt");
            let less_label = ctx.next_label("spaceship_lt");
            let done_label = ctx.next_label("spaceship_done");
            let greater_jump = if uses_float_compare { "ja" } else { "jg" };
            let less_jump = if uses_float_compare { "jb" } else { "jl" };
            if uses_float_compare {
                ctx.emitter.instruction(&format!("jp {}", greater_label));      // PHP treats any NaN spaceship comparison as greater
            }
            ctx.emitter.instruction(
                &format!("{} {}", greater_jump, greater_label)
            );                                                                  // branch when the left operand is greater
            ctx.emitter.instruction(&format!("{} {}", less_jump, less_label));  // branch when the left operand is less
            ctx.emitter.instruction("mov rax, 0");                              // equal operands produce spaceship result 0
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the greater and less result branches
            ctx.emitter.label(&greater_label);
            ctx.emitter.instruction("mov rax, 1");                              // greater operands produce spaceship result 1
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the less result branch
            ctx.emitter.label(&less_label);
            ctx.emitter.instruction("mov rax, -1");                             // lesser operands produce spaceship result -1
            ctx.emitter.label(&done_label);
        }
    }
}

/// Emits an integer-like equality comparison into the integer result register.
fn emit_intish_compare(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    rhs: ValueId,
    is_equal: bool,
    compare_truthiness: bool,
) -> Result<()> {
    let lhs_reg = abi::secondary_scratch_reg(ctx.emitter);
    let rhs_reg = abi::tertiary_scratch_reg(ctx.emitter);
    // Loading a Mixed operand unboxes it through `__rt_mixed_cast_int`/`__rt_mixed_cast_bool`,
    // whose call clobbers the caller-saved scratch registers. Without saving the already-loaded
    // left operand across the right-operand load, an `Int == Mixed` comparison lost its left value
    // (while `Mixed == Int` happened to work, because the call ran before the int was loaded).
    load_intish_value(ctx, lhs, lhs_reg, compare_truthiness)?;
    abi::emit_push_reg(ctx.emitter, lhs_reg);
    load_intish_value(ctx, rhs, rhs_reg, compare_truthiness)?;
    abi::emit_pop_reg(ctx.emitter, lhs_reg);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, {}", lhs_reg, rhs_reg));  // compare scalar equality operands
            ctx.emitter.instruction(
                &format!("cset x0, {}", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize scalar equality as boolean
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, {}", lhs_reg, rhs_reg));  // compare scalar equality operands
            ctx.emitter.instruction(
                &format!("set{} al", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize scalar equality in the low byte
            ctx.emitter.instruction("movzx rax, al");                           // widen the equality byte into the integer result register
        }
    }
    Ok(())
}

/// Loads an int/bool/null value into `reg`, optionally coercing to PHP truthiness.
fn load_intish_value(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    reg: &str,
    truthy: bool,
) -> Result<()> {
    match ctx.value_php_type(value)? {
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, reg, 0);
        }
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_reg(value, reg)?;
            if truthy {
                emit_reg_nonzero_bool(ctx, reg);
            }
        }
        PhpType::TaggedScalar => {
            // A miss-capable read materializes as a TaggedScalar; narrow it to a plain int
            // (null sentinel → 0) exactly once so loose equality compares the int payload,
            // matching PHP's `null == 0` / `null == <nonzero>` semantics.
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
            move_int_result_to_reg(ctx, reg);
            if truthy {
                emit_reg_nonzero_bool(ctx, reg);
            }
        }
        PhpType::Mixed => {
            ctx.load_value_to_result(value)?;
            let helper = if truthy {
                "__rt_mixed_cast_bool"
            } else {
                "__rt_mixed_cast_int"
            };
            abi::emit_call_label(ctx.emitter, helper);
            move_int_result_to_reg(ctx, reg);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "integer equality for PHP type {:?}",
                other
            )))
        }
    }
    Ok(())
}

/// Moves the current integer result into the requested comparison register.
fn move_int_result_to_reg(ctx: &mut FunctionContext<'_>, reg: &str) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    if reg == result_reg {
        return;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("mov {}, {}", reg, result_reg));   // preserve the normalized mixed comparison operand
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {}, {}", reg, result_reg));   // preserve the normalized mixed comparison operand
        }
    }
}

/// Rewrites `reg` to 1 when nonzero and 0 otherwise.
fn emit_reg_nonzero_bool(ctx: &mut FunctionContext<'_>, reg: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #0", reg));               // compare scalar value against zero for truthiness
            ctx.emitter.instruction(&format!("cset {}, ne", reg));              // materialize nonzero truthiness in the same register
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {}, {}", reg, reg));         // compare scalar value against zero for truthiness
            ctx.emitter.instruction("setne al");                                // materialize nonzero truthiness in the low byte
            ctx.emitter.instruction(&format!("movzx {}, al", reg));             // widen truthiness into the requested register
        }
    }
}

/// Emits a floating-point equality comparison into the integer result register.
///
/// Each operand is promoted to a float register through [`load_numeric_to_float_reg`],
/// so a mixed int/float pair (`1.5 == 1`) compares numerically. Both operands are
/// `int`/`float` (see [`float_numeric_comparable`]), which take no runtime call, so
/// loading the right operand cannot clobber the left float register.
fn emit_float_compare(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    lhs_ty: &PhpType,
    rhs: ValueId,
    rhs_ty: &PhpType,
    is_equal: bool,
) -> Result<()> {
    let lhs_reg = secondary_float_reg(ctx.emitter.target.arch);
    let rhs_reg = abi::float_result_reg(ctx.emitter);
    load_numeric_to_float_reg(ctx, lhs, lhs_ty, lhs_reg)?;
    load_numeric_to_float_reg(ctx, rhs, rhs_ty, rhs_reg)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fcmp d1, d0");                             // compare strict float equality operands
            ctx.emitter.instruction(
                &format!("cset x0, {}", equality_cond(is_equal, ctx.emitter.target.arch))
            );                                                                  // materialize float equality as boolean
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("ucomisd xmm1, xmm0");                      // compare strict float equality operands
            emit_x86_64_float_equality_result(ctx, is_equal);
            ctx.emitter.instruction("movzx rax, al");                           // widen the equality byte into the integer result register
        }
    }
    Ok(())
}

/// Calls the selected runtime string equality helper and optionally inverts its boolean result.
fn emit_string_eq_call(
    ctx: &mut FunctionContext<'_>,
    lhs: ValueId,
    rhs: ValueId,
    is_equal: bool,
    helper: &str,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_string_value_to_regs(lhs, "x1", "x2")?;
            ctx.load_string_value_to_regs(rhs, "x3", "x4")?;
            abi::emit_call_label(ctx.emitter, helper);
            if !is_equal {
                ctx.emitter.instruction("eor x0, x0, #1");                      // invert string equality for inequality
            }
        }
        Arch::X86_64 => {
            ctx.load_string_value_to_regs(lhs, "rdi", "rsi")?;
            ctx.load_string_value_to_regs(rhs, "rdx", "rcx")?;
            abi::emit_call_label(ctx.emitter, helper);
            if !is_equal {
                ctx.emitter.instruction("xor rax, 1");                          // invert string equality for inequality
            }
        }
    }
    Ok(())
}

/// Emits a concrete boolean value into the integer result register.
fn emit_bool_literal(ctx: &mut FunctionContext<'_>, value: bool) {
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), i64::from(value));
}

/// Returns the target condition-code suffix for equality or inequality.
fn equality_cond(is_equal: bool, arch: Arch) -> &'static str {
    match (is_equal, arch) {
        (true, Arch::AArch64) => "eq",
        (false, Arch::AArch64) => "ne",
        (true, Arch::X86_64) => "e",
        (false, Arch::X86_64) => "ne",
    }
}
