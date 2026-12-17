//! Purpose:
//! Lowers scalar comparisons and local or ref-cell loads.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.
//! - EIR construction and codegen share the local-storage compatibility predicate.

use super::*;

/// Lowers a signed integer comparison into a boolean result value.
pub(super) fn lower_int_compare(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let predicate = immediate_operands::emit_int_compare(ctx, inst)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!(                                   // materialize the predicate result as 0 or 1
                "cset {}, {}",
                result_reg,
                aarch64_condition(predicate)?
            ));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!(                                   // materialize the predicate result in the low byte
                "set{} al", x86_64_condition(predicate)?
            ));
            ctx.emitter.instruction(&format!(                                   // widen the predicate byte into the integer result register
                "movzx {}, al", result_reg
            ));
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers an addressable local load into the result register and SSA destination slot.
pub(super) fn lower_load_local(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("load_local missing result value"))?;
    ctx.load_local_to_result(slot)?;
    // The slot's box type, so a `?ptr<T>` slot boxed for a `mixed` result reads null for 0.
    let source_ty = ctx.local_mixed_box_type(slot)?;
    let result_ty = ctx.value_php_type(result)?;
    if pointer_slot_read_as_null(&source_ty, &result_ty)
        && ctx.current_load_reads_stored_null(slot)
    {
        // A pointer slot keeps its storage when `null` is stored into it, so it now holds a zero
        // pointer: `$o = new C; if ($c) { $o = null; }` followed by a tail DCE copied into both
        // arms reads it back typed `null`. The null store provably reaches this load, so it
        // materializes PHP's null sentinel. Without that proof the `null` view may be a stale
        // fact over a live pointer, and the coercion below keeps refusing it.
        abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            crate::codegen::NULL_SENTINEL,
        );
        return ctx.store_result_value(result);
    }
    // A by-value PARAMETER slot the prologue boxed (a store later widened it to `Mixed`) is read
    // here as a concrete heap value, and the generic coercion unboxes with a retained payload of
    // its own. Lowering treats a parameter read as a borrow -- parameters borrow their caller's
    // payload -- so it emits no release for that retain: `function expand(iterable $v) { $v =
    // new Bag($v); ... }` leaked the caller's array on every call. When nothing releases or takes
    // over the loaded value, borrow the box's payload instead, as the string case below does.
    // A boxed non-parameter local (eval widens every frame slot to boxed storage) read only as the
    // object operand of a `runtime_call` is the same: the box keeps the payload alive and IR never
    // releases that unretained read, so `$view['a'] = 'b'` before a computed `eval()` leaked the
    // receiver it retained.
    let is_by_value_param = ctx.function.params.get(slot.as_raw() as usize).is_some_and(|param| !param.by_ref);
    if (is_by_value_param || (matches!(result_ty.codegen_repr(), PhpType::Object(_))
            && ctx.value_uses().is_runtime_call_operand_only(result)))
        && matches!(source_ty.codegen_repr(), PhpType::Mixed)
        && matches!(
            result_ty.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_) | PhpType::Iterable
        )
        && !ctx.value_is_released_later(result)
        && !ctx.value_uses().is_consumed_beyond_box(result)
    {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        move_reg_to_int_result(ctx, mixed_unbox_low_payload_reg(ctx));
        return ctx.store_result_value(result);
    }
    coerce_loaded_local_for_value(ctx, &source_ty, &result_ty, result)?;
    ctx.store_result_value(result)
}

/// Coerces a raw local load to its result type, borrowing a boxed string nothing releases.
fn coerce_loaded_local_for_value(
    ctx: &mut FunctionContext<'_>,
    source_ty: &PhpType,
    result_ty: &PhpType,
    result: ValueId,
) -> Result<()> {
    if matches!(source_ty.codegen_repr(), PhpType::Mixed)
        && matches!(result_ty.codegen_repr(), PhpType::Str)
        && !ctx.value_is_released_later(result)
        // A value a `return`, a branch argument or a store takes over must own its payload: the
        // epilogue frees the box it was borrowed from, and Laravel's
        // `ComponentTagCompiler::compileTags()` returned the freed bytes (`return $value;` over a
        // boxed `$value`), which the caller freed again -- every Blade page died.
        //
        // A `mixed_box` is not such a consumer: it always retains a copy of its operand into a
        // cell of its own, so the boxed read stays borrowed. Reading it as an owned copy left that
        // copy with no owner: `f($class)` over a foreach value whose slot a later statement
        // widened to `mixed` leaked the string once per call.
        && !ctx.value_uses().is_consumed_beyond_box(result)
    {
        emit_mixed_local_to_borrowed_string(ctx);
        return Ok(());
    }
    coerce_loaded_local_to_result_type(ctx, source_ty, result_ty)
}

/// Reads a boxed local as a string BORROWED from its box, for a load nothing releases.
///
/// A `string` slot gets boxed `mixed` frame storage when a later statement can promote it to a
/// reference cell (`$ignore($key)` with an unknown callable): a cell holds one word, a string
/// two. A load lowered before that promotion was typed as a borrowed read of a plain string
/// slot, so the IR never releases it -- but `__rt_mixed_cast_string` hands back a fresh copy of
/// a string payload, and every such read leaked it (Laravel Prompts' key handler, once per
/// keystroke). The box owns its payload for as long as the slot keeps it, which is what a
/// borrowed read promises; any other tag still goes through the conversion, whose results are
/// scratch.
fn emit_mixed_local_to_borrowed_string(ctx: &mut FunctionContext<'_>) {
    let convert = ctx.next_label("mixed_local_string_convert");
    let done = ctx.next_label("mixed_local_string_done");
    let result_reg = abi::int_result_reg(ctx.emitter).to_string();
    abi::emit_push_reg(ctx.emitter, &result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #1");                              // runtime tag 1 is a string payload owned by the box
            ctx.emitter.instruction(&format!("b.ne {}", convert));              // any other payload needs the string conversion
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 1");                              // runtime tag 1 is a string payload owned by the box
            ctx.emitter.instruction(&format!("jne {}", convert));               // any other payload needs the string conversion
            ctx.emitter.instruction("mov rax, rdi");                            // borrow the payload pointer; rdx already holds its length
        }
    }
    ctx.emit_branch(&done);
    ctx.emitter.label(&convert);
    abi::emit_load_temporary_stack_slot(ctx.emitter, &result_reg, 0);
    move_int_result_to_first_arg(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Lowers `LoadLocalRefCellPtr`: reads the raw managed-cell pointer from a ref-cell owner slot.
///
/// The owner slot stores one pointer word regardless of the cell's payload type, so this load
/// must bypass the payload-typed coercion `LoadLocal` applies. The result is a borrowed address:
/// callers retain the cell themselves when they publish it into another owner.
pub(super) fn lower_load_local_ref_cell_ptr(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let result = inst.result.ok_or_else(|| {
        CodegenIrError::invalid_module("load_local_ref_cell_ptr missing result value")
    })?;
    let offset = ctx.local_offset(slot)?;
    abi::load_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), offset);
    ctx.store_int_result_value(result)
}

/// Returns whether a load reads pointer storage that can hold a zero pointer through a `null` view.
fn pointer_slot_read_as_null(source_ty: &PhpType, result_ty: &PhpType) -> bool {
    result_ty.codegen_repr() == PhpType::Void
        && matches!(
            source_ty.codegen_repr(),
            PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Object(_)
                | PhpType::Callable
                | PhpType::Iterable
                | PhpType::Packed(_)
                | PhpType::Buffer(_)
        )
}

/// Lowers an explicit local ref-cell load into the result register and SSA slot.
pub(super) fn lower_load_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_reference_read(ctx, inst, false)
}

/// Copies a reference value into owned Mixed storage without retyping its native payload ABI.
pub(super) fn lower_load_ref_cell_value(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_reference_read(ctx, inst, true)
}

/// Selects raw versus attached local storage and preserves the instruction's ownership contract.
fn lower_reference_read(ctx: &mut FunctionContext<'_>, inst: &Instruction, owned: bool) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("load_ref_cell missing result value"))?;
    let result_ty = ctx.value_php_type(result)?;
    emit_reference_read(ctx, slot, &result_ty, owned)?;
    ctx.store_result_value(result)
}

/// Materializes a reference slot's current payload into the result register.
///
/// The slot may be a raw box, an attached reference cell, or switch representation at run time;
/// each shape reads through its canonical-reference-aware path. The caller publishes the value.
/// A receiver reload after argument evaluation shares this reader so it observes the same
/// payload the original `load_ref_cell` did, rather than a raw first-word load of the cell.
pub(super) fn emit_reference_read(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, result_ty: &PhpType, owned: bool,
) -> Result<()> {
    if ctx.local_ref_cell_representation_is_definite(slot) {
        return load_reference_value(ctx, slot, result_ty, owned);
    }
    if !ctx.local_ref_cell_representation_is_dynamic(slot) {
        let source_ty = ctx.load_raw_local_to_result(slot)?;
        coerce_borrowed_ref_cell_local(ctx, &source_ty, result_ty)?;
        clone_raw_mixed_read(ctx, &source_ty, owned);
        return Ok(());
    }
    let state_offset = ctx.ref_cell_state_offset(slot).ok_or_else(|| {
        CodegenIrError::invalid_module(format!(
            "dynamic ref-cell slot {} has no representation flag",
            slot.as_raw()
        ))
    })?;
    let ref_cell = ctx.next_label("dynamic_load_ref_cell");
    let done = ctx.next_label("dynamic_load_ref_cell_done");
    let state_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, state_reg, state_offset);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(                                            // select the alias representation after runtime promotion
                &format!("cbnz {}, {}", state_reg, ref_cell)
            );
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(                                            // test the slot's runtime representation flag
                &format!("test {}, {}", state_reg, state_reg)
            );
            ctx.emitter.instruction(&format!("jne {}", ref_cell));              // select the alias representation after runtime promotion
        }
    }
    let source_ty = ctx.load_raw_local_to_result(slot)?;
    coerce_borrowed_ref_cell_local(ctx, &source_ty, result_ty)?;
    clone_raw_mixed_read(ctx, &source_ty, owned);
    ctx.emit_branch(&done);
    ctx.emitter.label(&ref_cell);
    load_reference_value(ctx, slot, result_ty, owned)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Concrete-to-Mixed boxing already owns its box; raw Mixed storage needs a detached copy.
fn clone_raw_mixed_read(ctx: &mut FunctionContext<'_>, source_ty: &PhpType, owned: bool) {
    if owned && source_ty.codegen_repr() == PhpType::Mixed {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
    }
}

/// Reads an attached reference with either borrowed projection or independent value semantics.
fn load_reference_value(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, ty: &PhpType, owned: bool,
) -> Result<()> {
    if !owned { return load_ref_cell_content_as(ctx, slot, ty); }
    let payload_ty = ctx.ref_cell_payload_type(slot)?.codegen_repr();
    let offset = ctx.local_offset(slot)?;
    let owner = retained_parameter_owner_offset(ctx, slot)?;
    let pointer = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, pointer, offset);
    super::reference_payloads::load_owned_mixed_with_owner(ctx, pointer, &payload_ty, owner)
}

/// Keeps a ref-cell read borrowed on the raw side of a conditional promotion.
/// The cell path already borrows its payload; a flow-proven heap view from an unpromoted
/// Mixed box must borrow the payload directly instead of adding a lease or string copy.
pub(super) fn coerce_borrowed_ref_cell_local(
    ctx: &mut FunctionContext<'_>,
    source_ty: &PhpType,
    result_ty: &PhpType,
) -> Result<()> {
    if source_ty.codegen_repr() == PhpType::Mixed
        && matches!(result_ty.codegen_repr(), PhpType::Str | PhpType::Array(_)
            | PhpType::AssocArray { .. } | PhpType::Object(_) | PhpType::Callable
            | PhpType::Iterable)
        // With the eval bridge a boxed callable may be an interpreted closure object, which must
        // go through the bridge-descriptor conversion instead of being borrowed as a descriptor.
        && !(result_ty.codegen_repr() == PhpType::Callable
            && ctx.module.required_runtime_features.eval_bridge)
    {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        move_reg_to_int_result(ctx, mixed_unbox_low_payload_reg(ctx));
        return Ok(());
    }
    coerce_loaded_local_to_result_type(ctx, source_ty, result_ty)
}

/// Loads a ref-cell local's content under the flow type `result_ty`.
///
/// A cell whose storage is a Mixed box can be read under a narrowed OBJECT flow type
/// (`function f(&$v) { if ($v instanceof \Stringable) { $v = (string) $v; } }`). The word in the
/// cell is then the box, and taking it for the object read the box's tag (6) as a class id:
/// `(string)` failed on "ArrayIterator" and Symfony's `UrlGenerator` `$caster` killed the demo's
/// login redirect. Borrow the box's object payload instead. A slot promoted at run time (an
/// element reference, `$v = &$a['k']`, then `$v instanceof C && $v->p`) takes the same path.
fn load_ref_cell_content_as(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    result_ty: &PhpType,
) -> Result<()> {
    // A cell that holds a raw object pointer (its owner is typed as that object) is read as the
    // object directly. Reading it as Mixed first boxed the pointer into a fresh owned box that
    // the unwrap below never released, which kept the payload alive for good.
    let cell_holds_raw_object = matches!(
        ctx.ref_cell_payload_type(slot)?.codegen_repr(),
        PhpType::Object(_)
    );
    if matches!(result_ty.codegen_repr(), PhpType::Object(_))
        && !cell_holds_raw_object
        && matches!(
            ctx.local_php_type(slot)?.codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        )
    {
        // The flow type can be stale: a by-reference callee may have stored a string over the
        // object the caller narrowed to (`relay(new Box(), $user)`), and only an object box is
        // unwrapped. Any other content keeps the box, which every gradual consumer reads.
        let keep_box = ctx.next_label("ref_cell_object_keep_box");
        let done = ctx.next_label("ref_cell_object_done");
        load_ref_cell_local_to_result_as(ctx, slot, &PhpType::Mixed)?;
        let result_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_push_reg(ctx.emitter, result_reg);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("cmp x0, #6");                          // runtime tag 6 = object
                ctx.emitter.instruction(&format!("b.ne {}", keep_box));
                ctx.emitter.instruction("mov x0, x1");                          // borrow the boxed object payload the cell's box keeps owning
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("cmp rax, 6");                          // runtime tag 6 = object
                ctx.emitter.instruction(&format!("jne {}", keep_box));
                ctx.emitter.instruction("mov rax, rdi");                        // borrow the boxed object payload the cell's box keeps owning
            }
        }
        abi::emit_release_temporary_stack(ctx.emitter, 16);
        abi::emit_jump(ctx.emitter, &done);
        ctx.emitter.label(&keep_box);
        abi::emit_pop_reg(ctx.emitter, result_reg);
        ctx.emitter.label(&done);
        return Ok(());
    }
    load_ref_cell_local_to_result_as(ctx, slot, result_ty)?;
    Ok(())
}

/// Loads a ref-cell's physical payload before exposing the requested borrowed logical view.
pub(super) fn load_ref_cell_local_to_result_as(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    ty: &PhpType,
) -> Result<PhpType> {
    let result_ty = ty.codegen_repr();
    let payload_ty = ctx.ref_cell_payload_type(slot)?.codegen_repr();
    reject_multiword_ref_param_local(&payload_ty, "load")?;
    let offset = ctx.local_offset(slot)?;
    let owner = retained_parameter_owner_offset(ctx, slot)?;
    let pointer_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, pointer_reg, offset);
    super::reference_payloads::load_as_with_owner(ctx, pointer_reg, &payload_ty, &result_ty, owner)?;
    Ok(result_ty)
}

/// Frame offset of the hidden owner slot an incoming by-reference parameter retained at entry.
///
/// While that slot holds the parameter's own cell pointer, the cell is an authenticated, live,
/// retained managed cell for the whole activation, so each read can skip the allocator lookup.
pub(super) fn retained_parameter_owner_offset(
    ctx: &FunctionContext<'_>, slot: LocalSlotId,
) -> Result<Option<usize>> {
    let is_parameter = ctx.function.params.get(slot.as_raw() as usize).is_some();
    if is_parameter && (!ctx.function.params[slot.as_raw() as usize].by_ref
        || ctx.function.params[slot.as_raw() as usize].variadic
        || ctx.function.flags.is_eager_parameter_validator)
    {
        return Ok(None);
    }
    // An incoming parameter retains its cell into a hidden owner slot at entry; a local this
    // frame promotes into a cell parks its own lease in the owner slot of the promotion.
    let wanted = if is_parameter { Op::RetainLocalRefCell } else { Op::PromoteLocalRefCell };
    let owner = ctx.function.instructions.iter().find_map(|inst| match (&inst.op, &inst.immediate) {
        (op, Some(Immediate::LocalSlotPair { first, second })) if *op == wanted && *first == slot => Some(*second),
        _ => None,
    });
    owner.map(|owner| ctx.local_offset(owner)).transpose()
}

/// Reads the boxed Mixed in the integer result register as an OWNED callable descriptor.
///
/// A box holding a compiled closure (tag 10) yields its descriptor, retained, exactly as the
/// plain unbox does. Anything else is an interpreted callable: `$v instanceof Closure ? $v() : …`
/// narrowed a slot holding an eval closure OBJECT to `callable`, and the call then jumped through
/// the object as if it were a descriptor. The invoker helper builds a bridge descriptor for it,
/// already owned by the caller.
pub(super) fn emit_mixed_local_to_owned_callable_descriptor(ctx: &mut FunctionContext<'_>) {
    let convert = ctx.next_label("mixed_local_callable_convert");
    let done = ctx.next_label("mixed_local_callable_done");
    let result_reg = abi::int_result_reg(ctx.emitter).to_string();
    abi::emit_push_reg(ctx.emitter, &result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #10");                             // runtime tag 10 already holds a compiled callable descriptor
            ctx.emitter.instruction(&format!("b.ne {}", convert));              // an interpreted callable needs a bridge descriptor
            ctx.emitter.instruction("mov x0, x1");                              // take the existing descriptor payload
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 10");                             // runtime tag 10 already holds a compiled callable descriptor
            ctx.emitter.instruction(&format!("jne {}", convert));               // an interpreted callable needs a bridge descriptor
            ctx.emitter.instruction("mov rax, rdi");                            // take the existing descriptor payload
        }
    }
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Callable);
    ctx.emit_branch(&done);
    ctx.emitter.label(&convert);
    abi::emit_load_temporary_stack_slot(ctx.emitter, &result_reg, 0);
    ctx.shared.require_callable_argument_normalizer();
    abi::emit_call_label(ctx.emitter, super::CALLABLE_ARGUMENT_NORMALIZER);
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Converts a loaded local slot value to the SSA result representation requested by EIR.
pub(in crate::codegen) fn coerce_loaded_local_to_result_type(
    ctx: &mut FunctionContext<'_>,
    source_ty: &PhpType,
    result_ty: &PhpType,
) -> Result<()> {
    let box_ty = crate::types::mixed_box_php_type(source_ty);
    let source_ty = source_ty.codegen_repr();
    let result_ty = result_ty.codegen_repr();
    if crate::ir::local_load_types_share_storage(&source_ty, &result_ty) {
        return Ok(());
    }
    match (&source_ty, &result_ty) {
        // A boxed pointer is an integer-like payload and a boxed null casts to 0, which is the
        // null of a `?ptr<T>` read (a `mixed` static local later holding a pointer).
        (PhpType::Mixed, PhpType::Int | PhpType::Pointer(_)) => {
            move_int_result_to_first_arg(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            Ok(())
        }
        (PhpType::Mixed, PhpType::Bool) => {
            move_int_result_to_first_arg(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            Ok(())
        }
        (PhpType::Mixed, PhpType::Float) => {
            move_int_result_to_first_arg(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            Ok(())
        }
        (PhpType::Mixed, PhpType::Str) => {
            move_int_result_to_first_arg(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
            Ok(())
        }
        (PhpType::Mixed, PhpType::Callable) if ctx.module.required_runtime_features.eval_bridge => {
            emit_mixed_local_to_owned_callable_descriptor(ctx);
            Ok(())
        }
        (PhpType::Mixed, PhpType::Array(_))
        | (PhpType::Mixed, PhpType::AssocArray { .. })
        | (PhpType::Mixed, PhpType::Callable)
        | (PhpType::Mixed, PhpType::Object(_)) => {
            emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
            Ok(())
        }
        (PhpType::Mixed, PhpType::Iterable) => {
            emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
            Ok(())
        }
        (PhpType::Callable, PhpType::Object(_)) => {
            let descriptor_reg = abi::int_result_reg(ctx.emitter).to_string();
            callable_descriptor::emit_load_runtime_capture_to_result(
                ctx.emitter,
                &descriptor_reg,
                0,
                &result_ty,
            );
            Ok(())
        }
        // A void binding holds one raw container word: zero before the first write, then the
        // container a loop iteration published. Reading it as a hash keeps that word for the
        // auto-vivifier, which reuses the existing table instead of allocating a fresh one.
        (PhpType::Void | PhpType::Never, PhpType::Array(_) | PhpType::AssocArray { .. }) => Ok(()),
        // Flow typing can prove null while the frame retains its earlier container or
        // pointer representation. Materialize PHP null instead of exposing its zero word.
        (PhpType::Mixed | PhpType::Pointer(_) | PhpType::Packed(_)
            | PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_)
            | PhpType::Iterable | PhpType::Buffer(_) | PhpType::Callable, PhpType::Void) => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                crate::codegen::sentinels::NULL_SENTINEL,
            );
            Ok(())
        }
        (PhpType::TaggedScalar, PhpType::Int) => {
            let null_label = ctx.next_label("narrowed_nullable_local_null");
            let accepted_label = ctx.next_label("narrowed_nullable_local_accepted");
            crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(
                ctx.emitter,
                &null_label,
            );
            abi::emit_jump(ctx.emitter, &accepted_label);
            ctx.emitter.label(&null_label);
            exceptions::emit_type_error(ctx, "Value must be of type int, null given");
            ctx.emitter.label(&accepted_label);
            Ok(())
        }
        (_, PhpType::TaggedScalar) => {
            coerce_loaded_value_to_tagged_scalar(ctx, &source_ty)?;
            Ok(())
        }
        // A `?ptr<T>` source keeps its union, so address 0 is PHP null.
        (_, PhpType::Mixed) => {
            emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
            Ok(())
        }
        _ => Err(CodegenIrError::unsupported(format!(
            "local load from PHP type {:?} as {:?}",
            source_ty, result_ty
        ))),
    }
}

