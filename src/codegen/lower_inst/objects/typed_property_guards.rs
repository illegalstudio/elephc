//! Purpose:
//! Emits uninitialized typed-property guards and fatal paths.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Catchable Error publication and uncaught diagnostics retain their existing behavior.

use super::*;

/// Returns whether an untyped fixed slot can carry the post-`unset()` marker.
///
/// Type checking widens only reachable untyped slots to boxed `Mixed`. Packed fields and
/// reference-cell slots keep their distinct layouts and must never be interpreted this way.
pub(super) fn slot_supports_untyped_unset_marker(slot: &PropertySlot) -> bool {
    !slot.is_declared
        && !slot.is_packed
        && !slot.is_reference
        && slot.php_type.codegen_repr() == PhpType::Mixed
}

/// Result representation one guarded property read must materialize on an absent slot.
pub(super) enum PropertyReadMissingResult<'a> {
    /// Match the EIR instruction's declared result registers.
    Instruction(&'a Instruction),
    /// Produce an owned boxed `Mixed` cell for runtime-class dispatch.
    Boxed,
}

/// Guards one fixed-slot read against both typed-uninitialized and untyped-removed states.
///
/// Typed value reads retain their catchable `Error`; probes yield null for an uninitialized slot.
/// A removed untyped slot warns for a value read, stays silent for a probe, and yields null. The
/// returned label must be emitted after the caller's initialized-value materialization so both
/// branches converge with the same `Mixed` result shape.
pub(super) fn emit_property_read_state_guard(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
    object_reg: &str,
    mode: PropertyFetchMode,
    missing_result: PropertyReadMissingResult<'_>,
) -> Result<Option<String>> {
    if slot.is_declared && mode.is_read() {
        if slot.is_reference {
            let cell_reg = reference_pointer_reg(ctx, object_reg);
            abi::emit_load_from_address(ctx.emitter, cell_reg, object_reg, slot.offset);
            emit_uninitialized_owned_ref_property_guard(ctx, slot, cell_reg);
        } else {
            emit_uninitialized_typed_property_guard(ctx, slot, object_reg);
        }
        return Ok(None);
    }
    if !slot.is_declared && !slot_supports_untyped_unset_marker(slot) {
        return Ok(None);
    }

    let initialized_label = ctx.next_label("property_present");
    let done_label = ctx.next_label("property_read_done");
    let marker_reg = abi::secondary_scratch_reg(ctx.emitter);
    let sentinel_reg = abi::tertiary_scratch_reg(ctx.emitter);
    if slot.is_reference {
        let cell_reg = reference_pointer_reg(ctx, object_reg);
        abi::emit_load_from_address(ctx.emitter, cell_reg, object_reg, slot.offset);
        abi::emit_load_from_address(ctx.emitter, marker_reg, cell_reg, 0);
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
            ctx.emitter.instruction(                                            // compare the property marker with the uninitialized sentinel
                &format!("cmp {}, {}", marker_reg, sentinel_reg)
            );
            ctx.emitter.instruction(                                            // read the fixed slot only while the property remains initialized
                &format!("b.ne {}", initialized_label)
            );
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(                                            // compare the property marker with the uninitialized sentinel
                &format!("cmp {}, {}", marker_reg, sentinel_reg)
            );
            ctx.emitter.instruction(                                            // read the fixed slot only while the property remains initialized
                &format!("jne {}", initialized_label)
            );
        }
    }
    if mode.is_read() {
        emit_undefined_property_warning(ctx, &slot.class_name, &slot.property);
    }
    match missing_result {
        PropertyReadMissingResult::Instruction(inst) => {
            ensure_dynamic_property_miss_supported(inst)?;
            emit_dynamic_property_miss_result(ctx, inst);
        }
        PropertyReadMissingResult::Boxed => emit_boxed_null(ctx),
    }
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&initialized_label);
    Ok(Some(done_label))
}

/// Emits a fatal guard for reads from uninitialized typed properties.
pub(super) fn emit_uninitialized_typed_property_guard(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
    object_reg: &str,
) {
    let initialized_label = ctx.next_label("typed_prop_initialized");
    let marker_reg = abi::secondary_scratch_reg(ctx.emitter);
    let sentinel_reg = abi::tertiary_scratch_reg(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, marker_reg, object_reg, slot.offset + 8);
    abi::emit_load_int_immediate(
        ctx.emitter,
        sentinel_reg,
        UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", marker_reg, sentinel_reg)); // compare the property marker against the uninitialized sentinel
            ctx.emitter
                .instruction(&format!("b.ne {}", initialized_label)); // continue the property read once the slot has been initialized
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", marker_reg, sentinel_reg)); // compare the property marker against the uninitialized sentinel
            ctx.emitter
                .instruction(&format!("jne {}", initialized_label)); // continue the property read once the slot has been initialized
        }
    }
    emit_uninitialized_typed_property_fatal(ctx, slot);
    ctx.emitter.label(&initialized_label);
}

/// Guards an object-owned reference property whose initialization marker lives in cell[0].
pub(super) fn emit_uninitialized_owned_ref_property_guard(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
    cell_reg: &str,
) {
    let initialized_label = ctx.next_label("typed_ref_prop_initialized");
    let marker_reg = abi::secondary_scratch_reg(ctx.emitter);
    let sentinel_reg = abi::tertiary_scratch_reg(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, marker_reg, cell_reg, 0);
    abi::emit_load_int_immediate(
        ctx.emitter,
        sentinel_reg,
        UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", marker_reg, sentinel_reg)); // compare the owned reference payload against the uninitialized sentinel
            ctx.emitter
                .instruction(&format!("b.ne {}", initialized_label)); // continue once the reference property has been initialized
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", marker_reg, sentinel_reg)); // compare the owned reference payload against the uninitialized sentinel
            ctx.emitter
                .instruction(&format!("jne {}", initialized_label)); // continue once the reference property has been initialized
        }
    }
    emit_uninitialized_typed_property_fatal(ctx, slot);
    ctx.emitter.label(&initialized_label);
}

/// Prepares an uninitialized typed property for a by-reference fetch of its cell.
///
/// PHP initializes a nullable property to null when a reference to it is taken, and raises an
/// `Error` for any other type. The cell pointer in the integer result register survives.
pub(super) fn emit_reference_fetch_initialization(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
    cell_reg: &str,
) {
    let initialized_label = ctx.next_label("ref_fetch_prop_initialized");
    let marker_reg = abi::secondary_scratch_reg(ctx.emitter);
    let sentinel_reg = abi::tertiary_scratch_reg(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, marker_reg, cell_reg, 0);
    abi::emit_load_int_immediate(
        ctx.emitter,
        sentinel_reg,
        UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
    );
    let branch = match ctx.emitter.target.arch {
        Arch::AArch64 => "b.ne",
        Arch::X86_64 => "jne",
    };
    ctx.emitter.instruction(&format!("cmp {}, {}", marker_reg, sentinel_reg));  // compare the cell payload against the uninitialized sentinel
    ctx.emitter.instruction(&format!("{} {}", branch, initialized_label));      // publish the cell unchanged once the property has a value
    let storage = slot.php_type.codegen_repr();
    let becomes_null = storage == PhpType::TaggedScalar
        || (storage == PhpType::Mixed
            && crate::types::checker::Checker::declared_type_accepts_null(&slot.php_type));
    if becomes_null {
        // -- a nullable property becomes null before its cell is shared --
        abi::emit_push_reg(ctx.emitter, cell_reg);
        if storage == PhpType::TaggedScalar {
            crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
        } else {
            emit_boxed_null(ctx);
        }
        let address_reg = abi::symbol_scratch_reg(ctx.emitter);
        abi::emit_pop_reg(ctx.emitter, address_reg);
        abi::emit_store_to_address(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            address_reg,
            0,
        );
        if storage == PhpType::TaggedScalar {
            let tag_reg = crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter);
            abi::emit_store_to_address(ctx.emitter, tag_reg, address_reg, 8);
        }
        abi::emit_reg_move(ctx.emitter, cell_reg, address_reg);
    } else {
        super::super::exceptions::emit_error(
            ctx,
            &format!(
                "Cannot access uninitialized non-nullable property {}::${} by reference",
                slot.class_name, slot.property
            ),
        );
    }
    ctx.emitter.label(&initialized_label);
}

/// Compares a typed instance-property marker with the uninitialized sentinel.
pub(super) fn emit_typed_property_initialized_bool(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
    object_reg: &str,
) {
    let marker_reg = abi::secondary_scratch_reg(ctx.emitter);
    let sentinel_reg = abi::tertiary_scratch_reg(ctx.emitter);
    if slot.is_reference {
        let cell_reg = reference_pointer_reg(ctx, object_reg);
        abi::emit_load_from_address(ctx.emitter, cell_reg, object_reg, slot.offset);
        abi::emit_load_from_address(ctx.emitter, marker_reg, cell_reg, 0);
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
            ctx.emitter.instruction(                                            // compare the property marker against the uninitialized sentinel
                &format!("cmp {}, {}", marker_reg, sentinel_reg)
            );
            ctx.emitter.instruction("cset x0, ne");                             // materialize true when the instance property is initialized
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(                                            // compare the property marker against the uninitialized sentinel
                &format!("cmp {}, {}", marker_reg, sentinel_reg)
            );
            ctx.emitter.instruction("setne al");                                // materialize true when the instance property is initialized
            ctx.emitter.instruction("movzx rax, al");                           // widen the initialization flag into the integer result register
        }
    }
}

/// Returns the class PHP names in messages about `slot`: the one that declares it, which for a
/// private property of an ancestor is found by its place in the object.
fn slot_declaring_class<'a>(ctx: &'a FunctionContext<'_>, slot: &'a PropertySlot) -> &'a str {
    let index = slot.offset.saturating_sub(8) / 16;
    let classes = &ctx.module.class_infos;
    let mut class = slot.class_name.trim_start_matches('\\');
    while let Some(info) = classes.get(class) {
        if info.visible_property_index(&slot.property) == Some(index) {
            return info.property_declaring_classes.get(&slot.property).map_or(class, String::as_str);
        }
        let Some(parent) = info.parent.as_deref() else { break };
        class = parent.trim_start_matches('\\');
    }
    &slot.class_name
}

/// Emits the runtime throw for an uninitialized typed-property read.
///
/// Constructs an `Error` object with the diagnostic message, publishes it to
/// `_exc_value`, and branches to `__rt_throw_current` so surrounding try/catch
/// blocks can observe and catch it. When no handler is registered, the uncaught
/// fast path prints the specific fatal diagnostic and exits, preserving the old behavior.
pub(super) fn emit_uninitialized_typed_property_fatal(
    ctx: &mut FunctionContext<'_>,
    slot: &PropertySlot,
) {
    // A reflector whose constructor never ran has empty private slots, which PHP reports its way.
    let message = if ctx.module.reflection_prelude
        && slot.property.starts_with("__")
        && slot.class_name.starts_with("Reflection")
    {
        "Internal error: Failed to retrieve the reflection object".to_string()
    } else {
        let declaring = slot_declaring_class(ctx, slot);
        format!("Typed property {declaring}::${} must not be accessed before initialization", slot.property)
    };
    let fatal_message = format!("Fatal error: {}\n", message);
    let (fatal_label, fatal_len) = ctx.data.add_string(fatal_message.as_bytes());
    emit_uninitialized_typed_property_uncaught_fatal_if_no_handler(
        ctx,
        &fatal_label,
        fatal_len,
    );
    super::super::exceptions::emit_error(ctx, &message);
}

/// Emits a no-handler fast path that preserves the specific typed-property fatal text.
pub(super) fn emit_uninitialized_typed_property_uncaught_fatal_if_no_handler(
    ctx: &mut FunctionContext<'_>,
    fatal_label: &str,
    fatal_len: usize,
) {
    let throw_label = ctx.next_label("typed_property_throw");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x9", "_exc_handler_top", 0);
            ctx.emitter.instruction(&format!("cbnz x9, {}", throw_label));      // keep typed-property errors catchable when a handler is active
            abi::emit_symbol_address(ctx.emitter, "x1", fatal_label);          // load the specific uninitialized typed-property fatal text
            ctx.emitter.instruction(&format!("mov x2, #{}", fatal_len));        // pass the fatal diagnostic byte length to write()
            ctx.emitter.instruction("mov x0, #2");                              // select stderr for the uninitialized typed-property fatal
            ctx.emitter.syscall(4);
            abi::emit_exit(ctx.emitter, 1);
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_exc_handler_top", 0);
            ctx.emitter.instruction("test r10, r10");                           // is there an active handler that can catch the Error?
            ctx.emitter.instruction(&format!("jne {}", throw_label));           // keep typed-property errors catchable when a handler is active
            abi::emit_symbol_address(ctx.emitter, "rsi", fatal_label);          // load the specific uninitialized typed-property fatal text
            ctx.emitter.instruction(&format!("mov edx, {}", fatal_len));        // pass the fatal diagnostic byte length to write()
            ctx.emitter.instruction("mov edi, 2");                              // select stderr for the uninitialized typed-property fatal
            ctx.emitter.instruction("mov eax, 1");                              // select Linux write syscall
            ctx.emitter.instruction("syscall");                                 // write the specific uninitialized typed-property fatal diagnostic
            abi::emit_exit(ctx.emitter, 1);
        }
    }
    ctx.emitter.label(&throw_label);
}
