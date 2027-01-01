//! Purpose:
//! Lowers fetch-for-write reads of fixed object-property container slots.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` through the object facade.
//!
//! Key details:
//! - Separates array/hash storage before by-reference iteration and writes the
//!   result back through either a direct property slot or its reference cell.
//! - Mixed roots detach their zval before nested writes, preserving other value copies.
//! - Unsupported slot shapes are hard errors because the EIR result is borrowed.

use super::*;

/// Lowers `PropGetForWrite`: separates the property's container before a by-reference
/// `foreach` iterates it, publishes the separated container back into the property slot, and
/// leaves it in the result register borrowed (issue #642).
///
/// This is the property-side counterpart of `ArrayGetForWrite`. `__rt_array_ensure_unique`
/// consumes one reference from a shared source when it splits and hands back a container at
/// refcount 1; storing that container into the property slot is therefore exactly balanced —
/// the reference the property already held is the one the split consumed. No extra retain is
/// emitted, which is the whole point: the loop must iterate storage the property owns, without
/// a second reference that would make `IterStart` copy it and the loop exit over-release it.
///
/// There is deliberately no fallback. A slot this function cannot split is an `unsupported`
/// codegen error, not a plain read: the frontend has already marked the result `Borrowed`, so
/// skipping the split leaves the loop borrowing a shared container whose split inside `IterStart`
/// consumes the reference the property holds. Failing loudly keeps the frontend and backend
/// slot classifiers coherent.
pub(in crate::codegen::lower_inst) fn lower_prop_get_for_write(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let property = property_name_immediate(ctx, inst)?.to_string();
    let slot = resolve_property_slot(ctx, object, &property, inst)?;
    let Some(split) = property_container_split(&slot) else {
        return Err(CodegenIrError::unsupported(format!(
            "{} for property {}::${} with PHP type {:?}",
            inst.op.name(),
            slot.class_name,
            slot.property,
            slot.php_type
        )));
    };
    let base_reg = abi::symbol_scratch_reg(ctx.emitter);
    let result_reg = abi::int_result_reg(ctx.emitter);
    let arg_reg = if split.boxed {
        result_reg
    } else {
        abi::int_arg_reg_name(ctx.emitter.target, 0)
    };
    ctx.load_value_to_reg(object, base_reg)?;
    emit_null_receiver_error(ctx, base_reg, &property);
    if slot_supports_untyped_unset_marker(&slot) {
        emit_recreate_removed_untyped_property_for_write(ctx, object, &slot, base_reg)?;
    } else if slot.is_declared {
        emit_uninitialized_typed_property_guard(ctx, &slot, base_reg);
    }
    if split.boxed && split.through_reference_cell {
        return lower_reference_mixed_property_split(ctx, inst, &slot, base_reg);
    }
    abi::emit_load_from_address(ctx.emitter, arg_reg, base_reg, slot.offset);
    if split.through_reference_cell {
        // A reference slot stores the ref-cell pointer, not the container. The container the
        // loop must iterate lives at offset 0 inside the cell, and that is also where the
        // separated one is published so every alias of the reference observes it.
        abi::emit_load_from_address(ctx.emitter, arg_reg, arg_reg, 0);
    }
    if split.boxed {
        abi::emit_push_reg(ctx.emitter, result_reg);
        abi::emit_call_label(ctx.emitter, split.helper);
        abi::emit_push_reg(ctx.emitter, result_reg);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 16);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        abi::emit_pop_reg(ctx.emitter, result_reg);
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    } else {
        abi::emit_call_label(ctx.emitter, split.helper);
    }
    // The split helper clobbers the scratch registers on both targets, so reload the receiver
    // before publishing the separated container into its slot.
    ctx.load_value_to_reg(object, base_reg)?;
    if split.through_reference_cell {
        let cell_reg = reference_pointer_reg(ctx, base_reg);
        abi::emit_load_from_address(ctx.emitter, cell_reg, base_reg, slot.offset);
        abi::emit_store_to_address(ctx.emitter, result_reg, cell_reg, 0);
    } else {
        abi::emit_store_to_address(ctx.emitter, result_reg, base_reg, slot.offset);
    }
    store_if_result(ctx, inst)
}

/// Splits a Mixed property's child while preserving an escaped PHPRef wrapper in its native cell.
fn lower_reference_mixed_property_split(
    ctx: &mut FunctionContext<'_>, inst: &Instruction, slot: &PropertySlot, base_reg: &str,
) -> Result<()> {
    let address = reference_pointer_reg(ctx, base_reg);
    let (value, marker) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x12", "x13"),
        Arch::X86_64 => ("r8", "rcx"),
    };
    let payload = ctx.next_label("mixed_property_split_phpref_payload");
    abi::emit_load_from_address(ctx.emitter, address, base_reg, slot.offset);
    crate::codegen_support::runtime::reference_cells::follow_mixed_reference_slot(
        ctx.emitter, address, value, marker, &payload,
    );
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, result, address, 0);
    abi::emit_push_reg(ctx.emitter, address);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
    abi::emit_load_temporary_stack_slot(ctx.emitter, address, 16);
    abi::emit_store_to_address(ctx.emitter, result, address, 0);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    store_if_result(ctx, inst)
}

/// Recreates an unset untyped property as boxed null before its mutable fetch, clearing the
/// removed-state marker so the property is present again, as it is in PHP.
///
/// PHP materializes null for a compound write through an unset untyped slot. The following
/// iterator operation then reports the ordinary non-array warning. Publishing the box first
/// keeps the slot valid while `__rt_mixed_clone` performs the normal fetch-for-write split.
fn emit_recreate_removed_untyped_property_for_write(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    slot: &PropertySlot,
    object_reg: &str,
) -> Result<()> {
    let initialized_label = ctx.next_label("untyped_prop_write_present");
    let marker_reg = abi::secondary_scratch_reg(ctx.emitter);
    let sentinel_reg = abi::tertiary_scratch_reg(ctx.emitter);
    if slot.is_reference {
        // The marker of a reference slot is the low word of its cell.
        abi::emit_load_from_address(ctx.emitter, marker_reg, object_reg, slot.offset);
        abi::emit_load_from_address(ctx.emitter, marker_reg, marker_reg, 0);
    } else {
        abi::emit_load_from_address(ctx.emitter, marker_reg, object_reg, slot.offset + 8);
    }
    abi::emit_load_int_immediate(
        ctx.emitter,
        sentinel_reg,
        UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", marker_reg, sentinel_reg)); // compare the untyped property marker with the removed-state sentinel
            ctx.emitter
                .instruction(&format!("b.ne {}", initialized_label)); // keep the present boxed value in the fixed property slot
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", marker_reg, sentinel_reg)); // compare the untyped property marker with the removed-state sentinel
            ctx.emitter
                .instruction(&format!("jne {}", initialized_label)); // keep the present boxed value in the fixed property slot
        }
    }
    emit_boxed_null(ctx);
    ctx.load_value_to_reg(object, object_reg)?;
    if slot.is_reference {
        // The new null goes into the cell, over the marker.
        let cell_reg = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_load_from_address(ctx.emitter, cell_reg, object_reg, slot.offset);
        abi::emit_store_to_address(ctx.emitter, abi::int_result_reg(ctx.emitter), cell_reg, 0);
    } else {
        abi::emit_store_to_address(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            object_reg,
            slot.offset,
        );
        // PHP's write fetch RECREATES the removed property as null, so the removed-state marker is
        // cleared too: a later read answers null without the undefined-property warning, and
        // `print_r()`/`get_object_vars()` list the property again.
        abi::emit_store_zero_to_address(ctx.emitter, object_reg, slot.offset + 8);
    }
    ctx.emitter.label(&initialized_label);
    Ok(())
}

/// Raises PHP's `Error` when the receiver of a fetch-for-write property read is null.
///
/// The receiver can be one at run time even where its static type says otherwise: an element
/// read that MISSES its container answers the null sentinel with the element's declared type
/// (`$arr[5]->x` on a one-element array). A plain read would go on to warn and produce null,
/// but this read is the source of a by-reference `foreach`, which PHP evaluates in a WRITE
/// context -- there a null receiver is a fatal `Error`, not a warning, and it is that Error
/// this raises rather than dereferencing the sentinel (issue #690).
///
/// It is also what lets the caller ask for the property's SLOT type instead of a nullable read
/// type: this path never answers null, so nothing downstream has to represent one.
fn emit_null_receiver_error(ctx: &mut FunctionContext<'_>, base_reg: &str, property: &str) {
    let null_label = ctx.next_label("prop_get_for_write_null_receiver");
    let ok_label = ctx.next_label("prop_get_for_write_receiver_ok");
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        base_reg,
        scratch_reg,
        &null_label,
    );
    abi::emit_jump(ctx.emitter, &ok_label);
    ctx.emitter.label(&null_label);
    super::super::exceptions::emit_error(
        ctx,
        &format!("Attempt to modify property \"{}\" on null", property),
    );
    ctx.emitter.label(&ok_label);
}

/// Describes how `PropGetForWrite` reaches and republishes one property's container.
struct PropertyContainerSplit {
    /// The copy-on-write helper that separates this container kind.
    helper: &'static str,
    /// Whether the property slot holds a reference cell containing the container pointer.
    through_reference_cell: bool,
    /// Mixed cloning acquires the payload but leaves the old zval owner for explicit release.
    boxed: bool,
}

/// Classifies a property slot as a container `PropGetForWrite` can split.
///
/// Indexed and associative containers are supported whether the property is typed or untyped.
/// Reference slots add one indirection through their cell. Packed fields and scalar properties
/// cannot be split by this operation.
fn property_container_split(slot: &PropertySlot) -> Option<PropertyContainerSplit> {
    if slot.is_packed {
        return None;
    }
    let helper = match slot.php_type.codegen_repr() {
        PhpType::Array(_) => "__rt_array_ensure_unique",
        PhpType::AssocArray { .. } => "__rt_hash_ensure_unique",
        PhpType::Mixed => "__rt_mixed_clone",
        _ => return None,
    };
    Some(PropertyContainerSplit {
        helper,
        through_reference_cell: slot.is_reference,
        boxed: slot.php_type.codegen_repr() == PhpType::Mixed,
    })
}

#[cfg(test)]
mod tests {
    use crate::codegen_support::platform::Target;

    /// Mixed write fetches preserve the wrapper and publish their new child before retiring the old box.
    #[test]
    fn native_mixed_property_split_preserves_reference_on_every_target() {
        let source = "<?php class NativeMixedSplitOwner { public mixed $value = []; \
            public function &valueRef(): mixed { return $this->value; } } \
            function splitNativeMixedProperty(NativeMixedSplitOwner $holder): void { \
                $holder->value['nested'][] = 1; } \
            $holder = new NativeMixedSplitOwner(); $alias =& $holder->valueRef(); \
            splitNativeMixedProperty($holder);";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = crate::ir_lower::tests::lower_source_at_for_target(source,
                std::path::Path::new("main.php"), std::path::Path::new("."), Target::parse(name).unwrap());
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
            let body = assembly.split_once("@fn name=splitNativeMixedProperty symbol=").unwrap().1
                .split_once("@endfn name=splitNativeMixedProperty").unwrap().0;
            let follow = body.find("mixed_property_split_phpref_payload").unwrap();
            let clone = body[follow..].find("__rt_mixed_clone").unwrap() + follow;
            let release = body[clone..].find("__rt_decref_mixed").unwrap() + clone;
            let store = if name == "linux-x86_64" { "mov QWORD PTR [r10], rax" } else { "str x0, [x10]" };
            assert!(body[clone..release].contains(store), "{name}: publish the new child before cleanup");
        }
    }
}
