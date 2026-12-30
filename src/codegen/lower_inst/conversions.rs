//! Purpose:
//! Lowers scalar EIR conversion opcodes, including explicit PHP casts.
//! Bridges direct coercion opcodes and `Cast` immediates to existing runtime helpers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Proven numeric frame casts inline integer payloads; other Mixed casts use runtime helpers.
//! - String numeric parsing delegates to shared runtime routines.
//! - A string-to-string cast replaces the missing typed-array sentinel with the
//!   canonical empty string and leaves every other string payload unchanged.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::ir::{Immediate, Instruction, IrHeapKind, IrType, ValueId};
use crate::names::label_fragment;
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::{
    direct_call_stack_pad_bytes, emit_mixed_method_class_dispatch, emit_resolved_method_call,
    expect_operand,
    load_value_to_first_int_arg,
    lower_runtime_object_method_call, materialize_method_call_args_with_receiver_reg_and_refs,
    mixed_method_candidates, predicates, store_if_result, strings,
};
use crate::codegen::{CodegenIrError, Result};

/// Lowers a string-to-integer conversion through PHP string cast rules.
pub(super) fn lower_str_to_int(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let ty = ctx.load_value_to_result(value)?;
    if ty != PhpType::Str {
        return Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            inst.op.name(),
            ty
        )));
    }
    abi::emit_call_label(ctx.emitter, "__rt_str_to_int");
    store_if_result(ctx, inst)
}

/// Lowers a string-to-float conversion through PHP numeric string parsing.
pub(super) fn lower_str_to_float(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let ty = ctx.load_value_to_result(value)?;
    if ty != PhpType::Str {
        return Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            inst.op.name(),
            ty
        )));
    }
    abi::emit_call_label(ctx.emitter, "__rt_str_to_number");
    store_if_result(ctx, inst)
}

/// Lowers explicit scalar casts based on the target storage immediate and result PHP type.
pub(super) fn lower_cast(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.immediate == Some(Immediate::ImplicitIntCast) {
        return super::implicit_int_cast::lower(ctx, inst);
    }
    match expect_cast_target(inst)? {
        IrType::I64 if inst.result_php_type == PhpType::Bool => predicates::lower_is_truthy(ctx, inst),
        IrType::I64 => lower_cast_to_int(ctx, inst),
        IrType::F64 => lower_cast_to_float(ctx, inst),
        IrType::Str => lower_cast_to_string(ctx, inst),
        IrType::Heap(IrHeapKind::Hash) => {
            super::builtins::types::lower_object_array_cast(ctx, inst)
        }
        IrType::Heap(IrHeapKind::Mixed) if inst.result_php_type.codegen_repr() == PhpType::Mixed => {
            lower_mixed_array_cast(ctx, inst)
        }
        target => Err(CodegenIrError::unsupported(format!(
            "cast to EIR type {:?}",
            target
        ))),
    }
}

/// Lowers a runtime-typed PHP array cast through the tag-dispatch helper.
fn lower_mixed_array_cast(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_array");
    store_if_result(ctx, inst)
}

/// Lowers an explicit cast to PHP int for concrete scalar operands.
fn lower_cast_to_int(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let raw_ty = ctx.raw_value_php_type(value)?;
    if matches!(raw_ty, PhpType::Resource(_)) {
        ctx.load_value_to_result(value)?;
        emit_resource_display_id_to_int(ctx);
        return store_if_result(ctx, inst);
    }
    // A `?ptr<T>` converts like the PHP value it stands for: null is 0, a live address is the
    // integer it boxes to.
    if crate::types::is_nullable_pointer_type(&raw_ty) {
        ctx.load_value_to_result(value)?;
        return store_if_result(ctx, inst);
    }
    match raw_ty.codegen_repr() {
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_result(value)?;
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
            super::builtins::strings::emit_explicit_float_result_to_int(ctx);
        }
        PhpType::Str => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_str_to_int");
        }
        PhpType::Mixed | PhpType::Union(_) => {
            if matches!(inst.immediate, Some(Immediate::StringOffsetCast)) {
                load_value_to_first_int_arg(ctx, value)?;
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
                abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
                let no_warning = ctx.next_label("string_offset_no_cast_warning");
                predicates::emit_mixed_tag_eq(ctx, value, 2)?;
                abi::emit_branch_if_int_result_zero(ctx.emitter, &no_warning);
                super::floats::emit_string_offset_cast_warning(ctx);
                ctx.emitter.label(&no_warning);
                abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
                return store_if_result(ctx, inst);
            }
            if super::numeric_cast::try_lower_int(ctx, inst, value)? {
                return Ok(());
            }
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            predicates::emit_array_truthiness(ctx, value)?;
        }
        // php WARNS and answers 1 for an ordinary object (enums included), but its
        // `CurlHandle` and `CurlMultiHandle` install a cast handler that answers the OBJECT
        // HANDLE with no warning (php-src's `curl_int_cast.phpt` pins it; measured on
        // 8.5.10). `CurlShareHandle` does not — it warns and answers 1 like any other.
        PhpType::Object(class) => {
            if int_cast_yields_the_object_handle(&class) {
                ctx.load_value_to_result(value)?;
                abi::emit_call_label(ctx.emitter, "__rt_object_handle_of");
            } else {
                emit_object_to_number_warning(ctx, value, 0)?;
                abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
            }
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "int cast for PHP type {:?}",
                other
            )))
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers an explicit cast to PHP float for concrete scalar operands.
fn lower_cast_to_float(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let raw_ty = ctx.raw_value_php_type(value)?;
    if matches!(raw_ty, PhpType::Resource(_)) {
        ctx.load_value_to_result(value)?;
        emit_resource_display_id_to_int(ctx);
        abi::emit_int_result_to_float_result(ctx.emitter);
        return store_if_result(ctx, inst);
    }
    // A `?ptr<T>` converts like the PHP value it stands for: null is 0.0, a live address the
    // integer it boxes to.
    if crate::types::is_nullable_pointer_type(&raw_ty) {
        ctx.load_value_to_result(value)?;
        abi::emit_int_result_to_float_result(ctx.emitter);
        return store_if_result(ctx, inst);
    }
    match raw_ty.codegen_repr() {
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
        }
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_result(value)?;
            abi::emit_int_result_to_float_result(ctx.emitter);
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
            abi::emit_int_result_to_float_result(ctx.emitter);
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            abi::emit_int_result_to_float_result(ctx.emitter);
        }
        PhpType::Str => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_str_to_number");
        }
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            predicates::emit_array_truthiness(ctx, value)?;
            abi::emit_int_result_to_float_result(ctx.emitter);
        }
        // See the int arm: php warns and answers 1.0 for every ordinary object.
        PhpType::Object(_) => {
            emit_object_to_number_warning(ctx, value, 1)?;
            let one = ctx.data.add_float(1.0);
            abi::emit_load_symbol_to_reg(
                ctx.emitter,
                abi::float_result_reg(ctx.emitter),
                &one,
                0,
            );
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "float cast for PHP type {:?}",
                other
            )))
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers an explicit cast to PHP string for concrete scalar operands.
pub(super) fn lower_cast_to_string(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let raw_ty = ctx.raw_value_php_type(value)?;
    if matches!(raw_ty, PhpType::Resource(_)) {
        ctx.load_value_to_result(value)?;
        abi::emit_call_label(ctx.emitter, "__rt_resource_to_string");
        return store_if_result(ctx, inst);
    }
    match raw_ty.codegen_repr() {
        PhpType::Str => {
            ctx.load_value_to_result(value)?;
            normalize_missing_string_cast(ctx);
            store_if_result(ctx, inst)
        }
        PhpType::Float => strings::lower_float_to_string(ctx, inst),
        PhpType::Int
        | PhpType::Bool
        | PhpType::Void
        | PhpType::Never
        | PhpType::TaggedScalar
        | PhpType::Pointer(_)
        // A packed record address stringifies like the `ptr<T>` the checker types it as.
        | PhpType::Packed(_) => strings::lower_int_like_to_string(ctx, inst),
        PhpType::Mixed | PhpType::Union(_) => {
            emit_mixed_string_context_result(ctx, value)?;
            if let Some(result) = inst.result {
                ctx.store_runtime_return_ownership(result);
            }
            store_if_result(ctx, inst)
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            lower_array_like_to_string(ctx, inst)
        }
        PhpType::Object(class_name) => lower_object_to_string(ctx, inst, &class_name),
        other => Err(CodegenIrError::unsupported(format!(
            "string cast for PHP type {:?}",
            other
        ))),
    }
}

/// Converts the runtime's in-band missing-string marker into a real empty string.
///
/// A missing element of a concrete typed array reaches a `(string)` cast as the
/// shared null sentinel with zero length, including after that value has been
/// stored in a variable. The cast publishes the canonical empty string instead.
/// A bare read keeps the sentinel, so `var_dump` and `is_null` still see null.
/// A zero pointer is not that empty string: on x86_64 the sentinel already
/// occupies the string pointer register, and later readers must not treat it as null.
fn normalize_missing_string_cast(ctx: &mut FunctionContext<'_>) {
    let (ptr_reg, _) = abi::string_result_regs(ctx.emitter);
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    let keep = ctx.next_label("str_cast_keep");
    abi::emit_load_int_immediate(ctx.emitter, scratch, crate::codegen::sentinels::NULL_SENTINEL);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, {}", ptr_reg, scratch));  // is the cast source the missing-string marker?
            ctx.emitter.instruction(&format!("b.ne {}", keep));                 // real strings keep their original payload
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, {}", ptr_reg, scratch));  // is the cast source the missing-string marker?
            ctx.emitter.instruction(&format!("jne {}", keep));                  // real strings keep their original payload
        }
    }
    strings::emit_canonical_empty_string(ctx);
    ctx.emitter.label(&keep);
}

/// Leaves a string result for a boxed Mixed value, dispatching objects through `__toString()`.
pub(super) fn emit_mixed_string_context_result(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
) -> Result<()> {
    emit_mixed_string_context(ctx, value, MixedStringContextMode::Result)
}

/// Writes a boxed Mixed value to stdout, dispatching objects through `__toString()`.
pub(super) fn emit_mixed_string_context_stdout(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
) -> Result<()> {
    emit_mixed_string_context(ctx, value, MixedStringContextMode::Stdout)
}

/// Describes whether a Mixed string context should leave a string result or write it.
pub(in crate::codegen) enum MixedStringContextMode {
    Result,
    Stdout,
}

/// Handles PHP string contexts for boxed Mixed values with an object-aware branch.
///
/// The dispatch below carries one arm per class publishing `__toString`, so a program
/// with several string contexts used to emit the same ladder once per site. When the
/// module shares it, the site keeps only the load and calls the shared helper; the
/// helper's own body takes the inline path, which is what terminates the recursion.
fn emit_mixed_string_context(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    mode: MixedStringContextMode,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    if let Some(label) = crate::codegen::shared_mixed_string::shared_ladder_label(ctx, &mode) {
        abi::emit_call_label(ctx.emitter, label);
        return Ok(());
    }
    emit_mixed_string_dispatch_from_result(ctx, value, mode)
}

/// Emits the object-aware string dispatch for a boxed Mixed already in the result register.
///
/// Split out so the shared helper can emit the SAME arms rather than a reimplementation of
/// them: what moves is where the ladder lives, not what it does.
pub(in crate::codegen) fn emit_mixed_string_dispatch_from_result(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    mode: MixedStringContextMode,
) -> Result<()> {
    let candidates = mixed_method_candidates(ctx, "__toString", 1)?;
    let receiver_reg = abi::nested_call_reg(ctx.emitter);
    let object_label = ctx.next_label("mixed_string_object");
    let no_match_label = ctx.next_label("mixed_string_no_match");
    let done_label = ctx.next_label("mixed_string_done");
    let match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "mixed_string_{}",
                label_fragment(&candidate.class_name)
            ))
        })
        .collect::<Vec<_>>();

    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_if_unboxed_mixed_object(ctx, &object_label);
    emit_mixed_string_scalar_fallback(ctx, &mode)?;
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&object_label);
    discard_preserved_mixed_pointer(ctx);
    move_unboxed_mixed_object_payload(ctx, receiver_reg);
    emit_eval_declared_object_string(ctx, receiver_reg, &mode, &done_label)?;
    emit_mixed_method_class_dispatch(
        ctx,
        receiver_reg,
        &candidates,
        &match_labels,
        &no_match_label,
    );

    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        let return_ty = emit_mixed_tostring_candidate_call(ctx, value, receiver_reg, candidate)?;
        coerce_tostring_return_to_string_result(ctx, &return_ty)?;
        if matches!(mode, MixedStringContextMode::Stdout) {
            super::output_values::emit_owned_tostring_result_to_stdout(ctx, &PhpType::Str)?;
        }
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&no_match_label);
    if ctx.module.required_runtime_features.eval_bridge {
        // Eval-declared classes have no static candidate arm. Reuse the existing
        // bounded string-context bridge, which recovers an escaped object's context.
        emit_erased_object_string(ctx, receiver_reg, &mode)?;
    } else { emit_mixed_missing_tostring_error(ctx, receiver_reg); }
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Converts the object in `receiver` through the eval bridge when its class was declared by
/// `eval()`, then jumps to `done_label`; a native object falls through.
///
/// An eval class that extends a compiled one keeps the parent's class id, so this must run
/// before any dispatch on that id. `receiver` must survive a C call. Emits nothing when the
/// program does not link the bridge.
fn emit_eval_declared_object_string(
    ctx: &mut FunctionContext<'_>,
    receiver: &str,
    mode: &MixedStringContextMode,
    done_label: &str,
) -> Result<()> {
    if !ctx.module.required_runtime_features.eval_bridge {
        return Ok(());
    }
    let native_label = ctx.next_label("object_string_native");
    abi::emit_eval_object_has_to_string(ctx.emitter, receiver);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &native_label);
    emit_erased_object_string(ctx, receiver, mode)?;
    abi::emit_jump(ctx.emitter, done_label);
    ctx.emitter.label(&native_label);
    Ok(())
}

/// Converts `value`, whose static class has `__toString()`, through the eval bridge when its
/// runtime class was declared by `eval()`; a native object falls through.
///
/// Returns the label the bridge path jumps to with the converted string, or `None` when no
/// probe is needed: the program has no eval bridge, or the class is final.
pub(super) fn emit_eval_declared_value_string(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    class_name: &str,
    mode: MixedStringContextMode,
) -> Result<Option<String>> {
    if !ctx.module.required_runtime_features.eval_bridge
        || !object_class_dispatches_tostring(ctx, class_name)
    {
        return Ok(None);
    }
    let receiver_reg = abi::nested_call_reg(ctx.emitter);
    let done_label = ctx.next_label("object_string_eval_done");
    ctx.load_value_to_reg(value, receiver_reg)?;
    emit_eval_declared_object_string(ctx, receiver_reg, &mode, &done_label)?;
    Ok(Some(done_label))
}

/// Converts an erased object through the shared formatter's owned, exception-safe string ABI.
fn emit_erased_object_string(
    ctx: &mut FunctionContext<'_>, receiver: &str, mode: &MixedStringContextMode,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("mov x1, {receiver}"));            // pass the borrowed raw object payload
            ctx.emitter.instruction("mov x0, #6");                              // select the formatter's raw object record
            ctx.emitter.instruction("mov x2, #0");                              // recover an escaped eval object's owning context when necessary
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov rsi, {receiver}"));           // pass the borrowed raw object payload
            ctx.emitter.instruction("mov edi, 6");                              // select the formatter's raw object record
            ctx.emitter.instruction("xor edx, edx");                            // recover an escaped eval object's owning context when necessary
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_sprintf_mixed_to_string");
    crate::codegen::return_ownership::emit_status(ctx.emitter, true);
    if matches!(mode, MixedStringContextMode::Stdout) {
        super::output_values::emit_owned_tostring_result_to_stdout(ctx, &PhpType::Str)?;
    }
    Ok(())
}

/// Branches to the object path when `__rt_mixed_unbox` returned an object tag.
fn emit_branch_if_unboxed_mixed_object(ctx: &mut FunctionContext<'_>, object_label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #6");                              // check whether the boxed Mixed value contains an object
            ctx.emitter.instruction(&format!("b.eq {}", object_label));         // dispatch object string contexts through __toString
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 6");                              // check whether the boxed Mixed value contains an object
            ctx.emitter.instruction(&format!("je {}", object_label));           // dispatch object string contexts through __toString
        }
    }
}

/// Runs the existing scalar Mixed string behavior after restoring the original box.
fn emit_mixed_string_scalar_fallback(
    ctx: &mut FunctionContext<'_>,
    mode: &MixedStringContextMode,
) -> Result<()> {
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match mode {
        MixedStringContextMode::Result => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
        }
        MixedStringContextMode::Stdout => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_write_stdout");
        }
    }
    Ok(())
}

/// Discards the saved boxed Mixed pointer once the object branch no longer needs it.
fn discard_preserved_mixed_pointer(ctx: &mut FunctionContext<'_>) {
    abi::emit_pop_reg(ctx.emitter, abi::temp_int_reg(ctx.emitter.target));
}

/// Moves the unboxed object payload into the callee-saved receiver dispatch register.
fn move_unboxed_mixed_object_payload(ctx: &mut FunctionContext<'_>, receiver_reg: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("mov {}, x1", receiver_reg));      // preserve the unboxed object pointer for __toString dispatch
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {}, rdi", receiver_reg));     // preserve the unboxed object pointer for __toString dispatch
        }
    }
}

/// Emits one concrete `__toString()` candidate call for a boxed Mixed object.
fn emit_mixed_tostring_candidate_call(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    receiver_reg: &str,
    candidate: &super::MixedMethodCandidate,
) -> Result<PhpType> {
    let receiver_ty = PhpType::Object(candidate.class_name.clone());
    let mut param_types = Vec::with_capacity(candidate.target.params.len() + 1);
    param_types.push(receiver_ty.clone());
    param_types.extend(candidate.target.params.iter().map(|param| param.codegen_repr()));
    let mut ref_params = Vec::with_capacity(candidate.target.ref_params.len() + 1);
    ref_params.push(false);
    ref_params.extend(candidate.target.ref_params.iter().copied());
    let operands = [value];
    let call_args = materialize_method_call_args_with_receiver_reg_and_refs(
        ctx,
        receiver_reg,
        &receiver_ty,
        &operands,
        &param_types,
        &ref_params,
        crate::codegen::lower_inst::RefArgCellLifetime::CallOnly,
    )?;
    let caller_stack_pad_bytes = direct_call_stack_pad_bytes(ctx, call_args.overflow_bytes);
    abi::emit_reserve_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    emit_resolved_method_call(ctx, &candidate.target)?;
    abi::emit_release_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    abi::emit_release_temporary_stack(ctx.emitter, call_args.overflow_bytes);
    Ok(candidate.target.return_ty.clone())
}

/// Normalizes a `__toString()` return into a string result pair.
fn coerce_tostring_return_to_string_result(
    ctx: &mut FunctionContext<'_>,
    return_ty: &PhpType,
) -> Result<()> {
    match return_ty.codegen_repr() {
        PhpType::Str => Ok(()),
        PhpType::Mixed | PhpType::Union(_) => {
            super::cast_loaded_mixed_pointer_to_result(ctx, &PhpType::Str)
        }
        other => Err(CodegenIrError::unsupported(format!(
            "__toString return value for PHP type {:?}",
            other
        ))),
    }
}

/// Writes a raw object payload through its `__toString()`, or raises `exit()`'s TypeError.
///
/// The caller reaches this from the weak-mode object branch of `exit()`/`die()`: a stringable
/// object prints and exits, while a class without `__toString()` keeps PHP's `string|int`
/// argument type error.
pub(in crate::codegen) fn emit_object_tostring_or_exit_error(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    receiver_reg: &str,
) -> Result<()> {
    let candidates = mixed_method_candidates(ctx, "__toString", 1)?;
    let no_match_label = ctx.next_label("exit_object_no_tostring");
    let done_label = ctx.next_label("exit_object_done");
    let receiver_reg = if ctx.module.required_runtime_features.eval_bridge {
        // The caller passes a caller-saved register, which the bridge probe would destroy.
        let preserved_reg = abi::nested_call_reg(ctx.emitter);
        abi::emit_reg_move(ctx.emitter, preserved_reg, receiver_reg);
        let mode = MixedStringContextMode::Stdout;
        emit_eval_declared_object_string(ctx, preserved_reg, &mode, &done_label)?;
        preserved_reg
    } else {
        receiver_reg
    };
    let match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "exit_object_{}",
                label_fragment(&candidate.class_name)
            ))
        })
        .collect::<Vec<_>>();
    emit_mixed_method_class_dispatch(
        ctx,
        receiver_reg,
        &candidates,
        &match_labels,
        &no_match_label,
    );
    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        let return_ty = emit_mixed_tostring_candidate_call(ctx, value, receiver_reg, candidate)?;
        coerce_tostring_return_to_string_result(ctx, &return_ty)?;
        super::output_values::emit_owned_tostring_result_to_stdout(ctx, &PhpType::Str)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }
    ctx.emitter.label(&no_match_label);
    crate::codegen::lower_inst::runtime_class_messages::emit_runtime_class_name_to_string_result(
        ctx,
        receiver_reg,
        "object",
    );
    crate::codegen::lower_inst::runtime_class_messages::emit_concat_static_prefix(
        ctx,
        "exit(): Argument #1 ($status) must be of type string|int, ",
    );
    crate::codegen::lower_inst::runtime_class_messages::emit_concat_static_suffix(ctx, " given");
    super::exceptions::emit_type_error_from_string_result(ctx);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Throws PHP's catchable object-to-string `Error`, including the runtime class name.
fn emit_mixed_missing_tostring_error(ctx: &mut FunctionContext<'_>, receiver_reg: &str) {
    let (message_ptr, message_len) = abi::string_result_regs(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr x9, [{}]", receiver_reg));    // load the receiver class id
            abi::emit_symbol_address(ctx.emitter, "x10", "_class_name_entries");
            ctx.emitter.instruction("add x10, x10, x9, lsl #4");                // address the receiver class-name row
            ctx.emitter.instruction(&format!("ldr {}, [x10]", message_ptr));    // borrow the receiver class-name pointer
            ctx.emitter.instruction(&format!("ldr {}, [x10, #8]", message_len)); // borrow the receiver class-name length
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov r9, QWORD PTR [{}]", receiver_reg)); // load the receiver class id
            abi::emit_symbol_address(ctx.emitter, "r10", "_class_name_entries");
            ctx.emitter.instruction("shl r9, 4");                               // scale the class id to its metadata row
            ctx.emitter.instruction(&format!("mov {}, QWORD PTR [r10 + r9]", message_ptr)); // borrow the receiver class-name pointer
            ctx.emitter.instruction(&format!("mov {}, QWORD PTR [r10 + r9 + 8]", message_len)); // borrow the receiver class-name length
        }
    }
    emit_string_result_concat_prefix(ctx, "Object of class ");
    emit_string_result_concat_suffix(ctx, " could not be converted to string");
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    super::exceptions::emit_error_from_string_result(ctx);
}

/// Prepends a static fragment to the active string result.
fn emit_string_result_concat_prefix(ctx: &mut FunctionContext<'_>, prefix: &str) {
    let (text_ptr, text_len) = abi::string_result_regs(ctx.emitter);
    let (right_ptr, right_len) = concat_right_operand_regs(ctx);
    let (prefix_label, prefix_len) = ctx.data.add_string(prefix.as_bytes());
    ctx.emitter.instruction(&format!("mov {}, {}", right_ptr, text_ptr));       // move the runtime class name into concat's right operand
    ctx.emitter.instruction(&format!("mov {}, {}", right_len, text_len));       // preserve the runtime class-name length
    abi::emit_symbol_address(ctx.emitter, text_ptr, &prefix_label);
    abi::emit_load_int_immediate(ctx.emitter, text_len, prefix_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
}

/// Appends a static fragment to the active string result.
fn emit_string_result_concat_suffix(ctx: &mut FunctionContext<'_>, suffix: &str) {
    let (right_ptr, right_len) = concat_right_operand_regs(ctx);
    let (suffix_label, suffix_len) = ctx.data.add_string(suffix.as_bytes());
    abi::emit_symbol_address(ctx.emitter, right_ptr, &suffix_label);
    abi::emit_load_int_immediate(ctx.emitter, right_len, suffix_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
}

/// Returns the register pair used by the right operand of `__rt_concat`.
fn concat_right_operand_regs(ctx: &FunctionContext<'_>) -> (&'static str, &'static str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => ("x3", "x4"),
        Arch::X86_64 => ("rdi", "rsi"),
    }
}

/// Lowers an object string cast through `__toString()` or PHP's conversion fatal.
fn lower_object_to_string(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    class_name: &str,
) -> Result<()> {
    let normalized = class_name.trim_start_matches('\\');
    if normalized.is_empty() {
        ctx.load_value_to_result(expect_operand(inst, 0)?)?;
        let receiver = abi::int_result_reg(ctx.emitter);
        emit_erased_object_string(ctx, receiver, &MixedStringContextMode::Result)?;
        if let Some(result) = inst.result {
            ctx.store_runtime_return_ownership(result);
        }
        return store_if_result(ctx, inst);
    }
    if object_class_has_tostring(ctx, normalized) {
        let value = expect_operand(inst, 0)?;
        let mode = MixedStringContextMode::Result;
        let Some(eval_label) = emit_eval_declared_value_string(ctx, value, normalized, mode)?
        else {
            return lower_runtime_object_method_call(ctx, inst, normalized, "__toString");
        };
        let done_label = ctx.next_label("object_string_stored");
        lower_runtime_object_method_call(ctx, inst, normalized, "__toString")?;
        abi::emit_jump(ctx.emitter, &done_label);
        ctx.emitter.label(&eval_label);
        if let Some(result) = inst.result {
            ctx.store_runtime_return_ownership(result);
        }
        store_if_result(ctx, inst)?;
        ctx.emitter.label(&done_label);
        return Ok(());
    }
    if object_class_dispatches_tostring(ctx, normalized) {
        let value = *inst.operands.first().ok_or_else(|| {
            CodegenIrError::unsupported("object string cast without operand".to_string())
        })?;
        emit_object_tostring_dispatch(ctx, value, MixedStringContextMode::Result)?;
        if let Some(result) = inst.result {
            ctx.store_runtime_return_ownership(result);
        }
        return store_if_result(ctx, inst);
    }
    emit_missing_tostring_fatal(ctx, normalized);
    Ok(())
}

/// Returns whether `(int)` on this class answers the object handle instead of warning.
///
/// Only php's two curl handle classes install a `cast_object` handler for the integer cast;
/// `CurlShareHandle` and every userland object warn and answer 1.
fn int_cast_yields_the_object_handle(class_name: &str) -> bool {
    let name = class_name.trim_start_matches('\\');
    name.eq_ignore_ascii_case("CurlHandle") || name.eq_ignore_ascii_case("CurlMultiHandle")
}

/// Emits php's "Object of class X could not be converted to int|float" warning for a cast.
///
/// Reuses the runtime warning the printf family already emits: it resolves the object's
/// RUNTIME class name (so a subclass is named correctly) and formats it between the shared
/// prefix and the int/float suffix. `kind` is 0 for int and non-zero for float.
fn emit_object_to_number_warning(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
    kind: i64,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    let target = ctx.emitter.target;
    let object = abi::int_arg_reg_name(target, 0);
    let result = abi::int_result_reg(ctx.emitter);
    if object != result {
        abi::emit_reg_move(ctx.emitter, object, result);
    }
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 1), kind);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), 0);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 3), 0);
    abi::emit_call_label(ctx.emitter, "__rt_sprintf_warn_object_numeric");
    Ok(())
}

/// Returns true when the static type names no `__toString()` itself but the runtime class
/// may: an interface such as `Stringable`, which a class satisfies implicitly, or a class
/// that is not final, whose subclass may declare the method.
pub(super) fn object_class_dispatches_tostring(ctx: &FunctionContext<'_>, class_name: &str) -> bool {
    ctx.module
        .class_infos
        .get(class_name)
        .is_none_or(|class_info| !class_info.is_final)
}

/// Converts the object `value` to a string through the `__toString()` of its RUNTIME class,
/// or throws PHP's catchable object-to-string `Error` naming that class when it has none.
pub(in crate::codegen) fn emit_object_tostring_dispatch(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    mode: MixedStringContextMode,
) -> Result<()> {
    let candidates = mixed_method_candidates(ctx, "__toString", 1)?;
    let receiver_reg = abi::nested_call_reg(ctx.emitter);
    let no_match_label = ctx.next_label("object_string_no_match");
    let done_label = ctx.next_label("object_string_done");
    let match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!("object_string_{}", label_fragment(&candidate.class_name)))
        })
        .collect::<Vec<_>>();
    ctx.load_value_to_result(value)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, receiver_reg, result_reg);
    emit_eval_declared_object_string(ctx, receiver_reg, &mode, &done_label)?;
    emit_mixed_method_class_dispatch(
        ctx,
        receiver_reg,
        &candidates,
        &match_labels,
        &no_match_label,
    );
    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        let return_ty = emit_mixed_tostring_candidate_call(ctx, value, receiver_reg, candidate)?;
        coerce_tostring_return_to_string_result(ctx, &return_ty)?;
        if matches!(mode, MixedStringContextMode::Stdout) {
            super::output_values::emit_owned_tostring_result_to_stdout(ctx, &PhpType::Str)?;
        }
        abi::emit_jump(ctx.emitter, &done_label);
    }
    ctx.emitter.label(&no_match_label);
    if ctx.module.required_runtime_features.eval_bridge {
        // The bridge names the eval class in the conversion error, not its compiled parent.
        emit_erased_object_string(ctx, receiver_reg, &mode)?;
    } else {
        emit_mixed_missing_tostring_error(ctx, receiver_reg);
    }
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Returns true when class metadata exposes a `__toString()` method.
fn object_class_has_tostring(ctx: &FunctionContext<'_>, class_name: &str) -> bool {
    ctx.module
        .class_infos
        .get(class_name)
        .is_some_and(|class_info| class_info.methods.contains_key("__tostring"))
}

/// Emits PHP's fatal diagnostic for object-to-string casts without `__toString()`.
fn emit_missing_tostring_fatal(ctx: &mut FunctionContext<'_>, class_name: &str) {
    let message = format!(
        "Fatal error: Object of class {} could not be converted to string\n",
        class_name
    );
    let (label, len) = ctx.data.add_string(message.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #2");                              // write the object string-cast fatal to stderr
            ctx.emitter.adrp("x1", &label);
            ctx.emitter.add_lo12("x1", "x1", &label);
            ctx.emitter.instruction(&format!("mov x2, #{}", len));              // pass the object string-cast fatal byte length
            ctx.emitter.syscall(4);
            abi::emit_exit(ctx.emitter, 1);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov edi, 2");                              // write the object string-cast fatal to Linux stderr
            abi::emit_symbol_address(ctx.emitter, "rsi", &label);
            ctx.emitter.instruction(&format!("mov edx, {}", len));              // pass the object string-cast fatal byte length
            ctx.emitter.instruction("mov eax, 1");                              // Linux x86_64 syscall 1 = write
            ctx.emitter.instruction("syscall");                                 // emit the object string-cast fatal before exiting
            abi::emit_exit(ctx.emitter, 1);
        }
    }
}

/// Lowers array-like PHP values to the literal string used by PHP casts, and a null word to `""`.
fn lower_array_like_to_string(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let null_case = ctx.next_label("array_to_string_null");
    let done = ctx.next_label("array_to_string_done");
    ctx.load_value_to_result(expect_operand(inst, 0)?)?;
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        abi::secondary_scratch_reg(ctx.emitter),
        &null_case,
    );
    emit_array_like_string_result(ctx);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&null_case);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, ptr_reg, 0);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Materializes PHP's array-to-string placeholder in the active string result registers.
pub(super) fn emit_array_like_string_result(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => abi::emit_call_label(ctx.emitter, "__rt_sprintf_warn_array_to_string"),
        Arch::X86_64 => {
            abi::emit_call_label(ctx.emitter, "__rt_sprintf_warn_array_to_string_x64")
        }
    }
    let (label, len) = ctx.data.add_string(b"Array");
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
}

/// Converts the loaded native resource payload into PHP's resource id.
///
/// This used to be `payload + 1`, which only ever worked for descriptor-backed
/// resources; a `HashContext` handle is a malloc'd address, so `(int)` on one
/// produced a raw pointer. `__rt_resource_id_of` answers from the resource-id
/// registry instead, which is small, creation-ordered and stable across runs for
/// every resource kind.
fn emit_resource_display_id_to_int(ctx: &mut FunctionContext<'_>) {
    abi::emit_call_label(ctx.emitter, "__rt_resource_id_of");
}

/// Returns the cast target immediate attached to a `Cast` instruction.
fn expect_cast_target(inst: &Instruction) -> Result<IrType> {
    match inst.immediate {
        Some(Immediate::CastTarget(target)) => Ok(target),
        Some(Immediate::StringOffsetCast) => Ok(IrType::I64),
        _ => Err(CodegenIrError::invalid_module(format!(
            "{} missing cast target immediate",
            inst.op.name()
        ))),
    }
}
