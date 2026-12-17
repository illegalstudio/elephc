//! Purpose:
//! Lowers PHP `array_unshift()` calls for indexed arrays in the Phase 04 EIR backend.
//! Reuses the legacy scalar-slot runtime helper after copy-on-write preparation.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays::lower_array_unshift()`.
//!
//! Key details:
//! - Mutates the caller-visible array after copy-on-write splitting.
//! - Accepts PHP's full variadic argument list: `array_unshift($a)` (no values) reads the
//!   current length, and N values are prepended one at a time in REVERSE source order so the
//!   single-slot runtime helper reproduces PHP's `[v0, v1, …, old…]` result.
//! - Grows the payload before every prepend: `__rt_array_unshift` shifts slots and bumps the
//!   length without a capacity check, so a full array would write past its allocation.
//! - The possibly-relocated receiver is published back through `ReceiverPlace`, so a by-reference
//!   PARAMETER (read with `load_ref_cell`) reaches the caller's storage too. Without it the
//!   caller kept a pointer into the buffer `__rt_array_grow` had already freed, and a receiver
//!   with no writable slot at all is now refused instead of silently dropped.
//! - Returns the new indexed-array length as PHP `int`.
//! - Supports integer, boolean, boxed Mixed, and pointer-backed 8-byte indexed payloads; a
//!   Mixed prepend moves one independent box owner into the new slot, and newly inserted
//!   refcounted values are retained before the array takes ownership of its slot.
//! - The receiver is reloaded from its place before copy-on-write, because argument evaluation
//!   (a nested `array_shift`, a clone) may have republished the stored array after the EIR load.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::codegen::context::FunctionContext;
use crate::codegen::{emit_box_current_value_as_mixed, CodegenIrError, Result};
use crate::ir::{Instruction, ValueId};
use crate::types::PhpType;

use super::super::super::receiver_place::ReceiverPlace;
use super::super::super::{expect_operand, store_if_result};

/// Lowers `array_unshift()` by ensuring uniqueness, prepending every value, and returning count.
///
/// The operand list is `[array, value…]` with any number of trailing values, matching PHP's
/// `array_unshift(array &$array, mixed ...$values)`. Values are prepended last-to-first so the
/// one-slot `__rt_array_unshift` helper leaves them in source order at the front of the array.
pub(super) fn lower_array_unshift(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.is_empty() {
        return Err(CodegenIrError::invalid_module(
            "array_unshift expected at least 1 arg, got 0".to_string(),
        ));
    }
    let array = expect_operand(inst, 0)?;
    if ctx.value_php_type(array)?.codegen_repr() == PhpType::Mixed {
        require_array_unshift_result_type(&inst.result_php_type.codegen_repr())?;
        return super::boxed_unshift::lower_boxed_array_unshift(ctx, inst, array);
    }
    if matches!(ctx.value_php_type(array)?.codegen_repr(), PhpType::Union(_)) {
        return super::unshift_dynamic::lower_array_unshift_dynamic(ctx, inst, array);
    }
    // A concrete associative source: `array_unshift` renumbers the surviving integer keys from
    // zero, so it merges into a fresh hash rather than shifting indexed slots. The merge boxes
    // every value, so only a hash that already stores Mixed values keeps its representation.
    if let PhpType::AssocArray { value, .. } = ctx.value_php_type(array)?.codegen_repr() {
        require_array_unshift_result_type(&inst.result_php_type.codegen_repr())?;
        if inst.operands.len() == 1 {
            return super::boxed_unshift::lower_assoc_array_unshift_without_values(ctx, inst, array);
        }
        if value.codegen_repr() != PhpType::Mixed {
            return Err(CodegenIrError::unsupported(format!(
                "array_unshift for hash values of PHP type {:?}",
                value.codegen_repr()
            )));
        }
        return super::boxed_unshift::lower_assoc_array_unshift(ctx, inst, array);
    }
    // A sparse integer write can have promoted this `array<T>` to hash storage at runtime; the
    // packed prepend below would then shift slots of a table that has none (a segfault).
    super::misc_dispatch::lower_by_runtime_storage_kind(
        ctx,
        array,
        |ctx| lower_indexed_array_unshift(ctx, inst, array),
        |ctx| {
            require_array_unshift_result_type(&inst.result_php_type.codegen_repr())?;
            if inst.operands.len() == 1 {
                super::boxed_unshift::lower_assoc_array_unshift_without_values(ctx, inst, array)
            } else {
                super::boxed_unshift::lower_assoc_array_unshift(ctx, inst, array)
            }
        },
    )
}

/// Prepends to a packed indexed array (the indexed arm of `array_unshift()`).
fn lower_indexed_array_unshift(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
) -> Result<()> {
    if is_string_array(&ctx.value_php_type(array)?) {
        return lower_string_array_unshift(ctx, inst, array);
    }
    let elem_ty = array_unshift_element_type(ctx.value_php_type(array)?)?;
    for index in 1..inst.operands.len() {
        let value = expect_operand(inst, index)?;
        let value_ty = ctx.value_php_type(value)?.codegen_repr();
        require_array_unshift_value_type(&elem_ty, &value_ty)?;
    }
    require_array_unshift_result_type(&inst.result_php_type.codegen_repr())?;
    if inst.operands.len() > 1 {
        let receiver = ReceiverPlace::resolve(ctx, array)?;
        // Every prepend can reach `__rt_array_grow`, and a grown array lives somewhere else, so
        // a receiver with nowhere to publish the new pointer must be refused rather than left
        // pointing at freed storage.
        receiver.require_writable("array_unshift")?;
        // Argument evaluation may have replaced the stored array after this receiver's EIR load
        // (a nested shift, a clone, a callee write); the published place is authoritative.
        receiver.reload_local_value(ctx, array)?;
        // A reference-cell load borrows the stored array. Keep a separate helper owner so the
        // consuming COW split and the subsequent store-back each retire their own reference.
        if matches!(receiver, ReceiverPlace::RefCell(_)) {
            receiver.prepare_consuming_storeback(ctx, array)?;
        }
        ensure_unique_array_unshift_source(ctx, array)?;
        // Reverse source order: prepending v_last first and v_first last leaves the values in
        // PHP's `[v_first, …, v_last, old…]` layout. Growth is re-checked per element because
        // `__rt_array_grow` only guarantees room for one more slot at a time.
        for index in (1..inst.operands.len()).rev() {
            let value = expect_operand(inst, index)?;
            ensure_array_unshift_capacity(ctx, array)?;
            if elem_ty == PhpType::Mixed {
                lower_mixed_array_unshift(ctx, array, value)?;
                continue;
            }
            match ctx.emitter.target.arch {
                Arch::AArch64 => lower_array_unshift_aarch64(ctx, array, value, &elem_ty)?,
                Arch::X86_64 => lower_array_unshift_x86_64(ctx, array, value, &elem_ty)?,
            }
        }
        // The unique source and every growth already own the transition (see
        // `store_back_after_consuming_split`): a global must only publish the pointer.
        receiver.store_back_after_consuming_split(ctx, array)?;
    }
    // The helper already returns the running count, but the local-slot write-back above may
    // clobber the result register, and the value-less form never calls the helper at all.
    // Re-reading the logical length after every mutation covers both cases identically.
    load_array_unshift_length_to_result(ctx, array)?;
    store_if_result(ctx, inst)
}

/// Whether `ty` is an indexed array of 16-byte string slots.
fn is_string_array(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Array(elem) if elem.codegen_repr() == PhpType::Str)
}

/// Prepends strings: each value is appended by the machinery of `array_push()`, which owns
/// copy-on-write, persistence, growth and the store-back, then moved to the front. Values go last
/// to first, as in the scalar path, so they keep their source order.
fn lower_string_array_unshift(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
) -> Result<()> {
    require_array_unshift_result_type(&inst.result_php_type.codegen_repr())?;
    for index in (1..inst.operands.len()).rev() {
        let value = expect_operand(inst, index)?;
        let value_ty = ctx.value_php_type(value)?.codegen_repr();
        if value_ty != PhpType::Str {
            return Err(CodegenIrError::unsupported(format!(
                "array_unshift value PHP type {:?} for indexed-array element PHP type Str",
                value_ty
            )));
        }
        super::super::super::arrays::lower_array_push_value(ctx, inst, array, value)?;
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.load_value_to_reg(array, "x0")?;
            }
            Arch::X86_64 => {
                ctx.load_value_to_reg(array, "rdi")?;
            }
        }
        abi::emit_call_label(ctx.emitter, "__rt_array_rotate_last_string_to_front");
    }
    load_array_unshift_length_to_result(ctx, array)?;
    store_if_result(ctx, inst)
}

/// Materializes the indexed array's logical length into the result register.
///
/// The length lives in the first payload word, so this is the post-mutation `int` count PHP
/// returns from `array_unshift()`. It is read after every prepend and after the local-slot
/// write-back, so no earlier call's return register has to survive.
fn load_array_unshift_length_to_result(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
            ctx.emitter.instruction("ldr x0, [x0]");                            // read the indexed-array logical length as the int result
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rax")?;
            ctx.emitter.instruction("mov rax, QWORD PTR [rax]");                // read the indexed-array logical length as the int result
        }
    }
    Ok(())
}

/// Returns the supported element payload type for an indexed-array `array_unshift()`.
fn array_unshift_element_type(ty: PhpType) -> Result<PhpType> {
    match ty.codegen_repr() {
        PhpType::Array(elem) => {
            let elem = elem.codegen_repr();
            if matches!(
                elem,
                PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never | PhpType::Mixed
            ) || (elem.is_refcounted() && elem != PhpType::Str)
            {
                return Ok(elem);
            }
            Err(CodegenIrError::unsupported(format!(
                "array_unshift indexed-array element PHP type {:?}",
                elem
            )))
        }
        other => Err(CodegenIrError::unsupported(format!(
            "array_unshift for PHP type {:?}",
            other
        ))),
    }
}

/// Verifies the prepended value matches the runtime helper's scalar slot layout.
fn require_array_unshift_value_type(elem_ty: &PhpType, value_ty: &PhpType) -> Result<()> {
    // A boxed Mixed payload accepts any value through the canonical boxer.
    if *elem_ty == PhpType::Mixed {
        return Ok(());
    }
    let compatible_scalar = matches!(value_ty, PhpType::Int | PhpType::Bool)
        && (elem_ty == value_ty || matches!(elem_ty, PhpType::Void | PhpType::Never));
    let compatible_pointer =
        elem_ty == value_ty && value_ty.is_refcounted() && value_ty != &PhpType::Str;
    if compatible_scalar || compatible_pointer {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "array_unshift value PHP type {:?} for indexed-array element PHP type {:?}",
        value_ty,
        elem_ty
    )))
}

/// Transfers one independently owned boxed value into the packed Mixed payload.
///
/// The value is boxed (or its existing box retained) into a fresh owner parked on the stack;
/// `__rt_array_unshift` stores that pointer without retaining it, so the parking slot is
/// discarded without a decrement and its owner now belongs to the new array slot.
fn lower_mixed_array_unshift(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
) -> Result<()> {
    super::super::super::arrays::prepare_boxed_mixed_value_for_container(ctx, value)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    let array_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(array, array_reg)?;
    let value_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, value_reg, 0);
    abi::emit_call_label(ctx.emitter, "__rt_array_unshift");
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// Verifies the lowered `array_unshift()` result carries PHP's integer count metadata.
pub(super) fn require_array_unshift_result_type(result_ty: &PhpType) -> Result<()> {
    if result_ty == &PhpType::Int {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "array_unshift result PHP type {:?}",
        result_ty
    )))
}

/// Splits a shared indexed array before `array_unshift()` mutates its slots.
fn ensure_unique_array_unshift_source(ctx: &mut FunctionContext<'_>, array: ValueId) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_ensure_unique");
    ctx.store_result_value(array)
}

/// Guarantees the unique indexed array has room for the extra `array_unshift()` slot.
///
/// `__rt_array_unshift` shifts every live payload one slot to the right and increments the
/// logical length, but it never checks capacity. On a full array that wrote one element past
/// the payload into the neighbouring heap block and left `length > capacity`, so the next
/// copy-on-write split (`__rt_array_clone_shallow` allocates `capacity` slots and copies
/// `length` slots) both overflowed the clone and read back adjacent heap header words as PHP
/// values. `__rt_array_grow` at least doubles capacity, so one conditional growth is always
/// enough for the single prepended element — which is why a multi-value call re-runs this
/// check before every individual prepend. It returns a possibly-relocated pointer, which the
/// caller stores back into the array value before the local-slot write-back runs.
fn ensure_array_unshift_capacity(ctx: &mut FunctionContext<'_>, array: ValueId) -> Result<()> {
    let done_label = ctx.next_label("array_unshift_capacity_ok");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the current indexed-array logical length
            ctx.emitter.instruction("ldr x10, [x0, #8]");                       // load the current indexed-array slot capacity
            ctx.emitter.instruction("cmp x9, x10");                             // does the prepended element still fit inside the payload?
            ctx.emitter.instruction(&format!("b.lt {}", done_label));           // a spare slot means the shift stays inside the allocation
            abi::emit_call_label(ctx.emitter, "__rt_array_grow");
            ctx.store_result_value(array)?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.emitter.instruction("mov r10, QWORD PTR [rdi]");                // load the current indexed-array logical length
            ctx.emitter.instruction("mov r11, QWORD PTR [rdi + 8]");            // load the current indexed-array slot capacity
            ctx.emitter.instruction("cmp r10, r11");                            // does the prepended element still fit inside the payload?
            ctx.emitter.instruction(&format!("jb {}", done_label));             // a spare slot means the shift stays inside the allocation
            abi::emit_call_label(ctx.emitter, "__rt_array_grow");
            ctx.store_result_value(array)?;
        }
    }
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Emits the AArch64 `array_unshift()` runtime call for scalar indexed arrays.
fn lower_array_unshift_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
    elem_ty: &PhpType,
) -> Result<()> {
    load_array_unshift_value(ctx, value, elem_ty)?;
    ctx.emitter.instruction("mov x1, x0");                                      // transfer the retained 8-byte payload into the prepend argument
    ctx.load_value_to_reg(array, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_array_unshift");
    Ok(())
}

/// Emits the x86_64 `array_unshift()` runtime call for scalar indexed arrays.
fn lower_array_unshift_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
    elem_ty: &PhpType,
) -> Result<()> {
    load_array_unshift_value(ctx, value, elem_ty)?;
    ctx.emitter.instruction("mov rsi, rax");                                    // transfer the retained 8-byte payload into the prepend argument
    ctx.load_value_to_reg(array, "rdi")?;
    abi::emit_call_label(ctx.emitter, "__rt_array_unshift");
    Ok(())
}

/// Loads one prepended value in the indexed array's physical slot representation.
///
/// Concrete slots retain refcounted payloads directly. A generic `array<mixed>` slot instead
/// owns a boxed cell, so concrete scalar and heap values are boxed while an existing Mixed cell
/// is retained before the runtime helper takes ownership of the pointer.
pub(super) fn load_array_unshift_value(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    elem_ty: &PhpType,
) -> Result<()> {
    let value_ty = ctx.load_value_to_result(value)?.codegen_repr();
    if elem_ty == &PhpType::Mixed && value_ty != PhpType::Mixed {
        emit_box_current_value_as_mixed(ctx.emitter, &value_ty);
    } else {
        abi::emit_incref_if_refcounted(ctx.emitter, &value_ty);
    }
    Ok(())
}
