//! Purpose:
//! Lowers a reference to, or a reference stored in, a property an object keeps in its hash of
//! dynamic properties.
//!
//! Called from:
//! - `known_property_reads`, for the property-reference operations of every receiver shape.
//!
//! Key details:
//! - The entry owns a managed reference cell that holds a boxed value, like the element of an
//!   array a reference was taken of.
//! - PHP creates a missing property as null, and reports the deprecated creation first.

use super::*;

/// Returns where an object of `class_name` keeps the undeclared property `property`.
pub(super) fn dynamic_reference(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    property: &str,
) -> Result<Option<MixedClassHashArm>> {
    let class_name = class_name.trim_start_matches('\\');
    let Some(class_id) = ctx.module.class_infos.get(class_name).map(|info| info.class_id) else {
        return Ok(None);
    };
    Ok(dynamic_property_hash_offset_for_class(ctx, class_name, property)?.map(|hash_offset| {
        MixedClassHashArm { class_name: class_name.to_string(), class_id, hash_offset }
    }))
}

/// Returns the classes that keep `property` in their hash and have no arm in `declared` yet.
pub(super) fn dynamic_references(
    ctx: &FunctionContext<'_>,
    property: &str,
    declared: &[u64],
) -> Result<Vec<MixedClassHashArm>> {
    let mut arms = mixed_class_hash_arms(ctx, property, declared)?;
    arms.extend(dynamic_reference(ctx, "stdClass", property)?);
    Ok(arms)
}

/// Loads the reference cell of `property` for the object in the integer result register, creating
/// the property when it is missing, and leaves the cell in that register.
pub(super) fn emit_dynamic_reference_cell(
    ctx: &mut FunctionContext<'_>,
    reference: &MixedClassHashArm,
    property: &str,
    line: u32,
) -> Result<()> {
    emit_dynamic_reference_entry(ctx, reference, property, line)?;
    let target = ctx.emitter.target;
    abi::emit_reg_move(
        ctx.emitter,
        abi::int_arg_reg_name(target, 0),
        abi::int_result_reg(ctx.emitter),
    );
    abi::emit_call_label(ctx.emitter, "__rt_hash_entry_make_reference");
    Ok(())
}

/// Makes the cell on top of the temporary stack the storage of `property` for the object in the
/// integer result register, and removes the cell from the stack.
pub(super) fn emit_dynamic_reference_bind(
    ctx: &mut FunctionContext<'_>,
    reference: &MixedClassHashArm,
    property: &str,
    line: u32,
) -> Result<()> {
    emit_dynamic_reference_entry(ctx, reference, property, line)?;
    let target = ctx.emitter.target;
    abi::emit_reg_move(
        ctx.emitter,
        abi::int_arg_reg_name(target, 0),
        abi::int_result_reg(ctx.emitter),
    );
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 1));
    abi::emit_call_label(ctx.emitter, "__rt_hash_entry_bind_reference");
    Ok(())
}

/// Leaves the address of the entry that holds `property` in the integer result register, which
/// holds the object on entry.
fn emit_dynamic_reference_entry(
    ctx: &mut FunctionContext<'_>,
    reference: &MixedClassHashArm,
    property: &str,
    line: u32,
) -> Result<()> {
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let object = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    emit_stacked_named_dynamic_property_creation_deprecation(
        ctx, None, &reference.class_name, property, reference.hash_offset, 0, line,
    )?;
    abi::emit_pop_reg(ctx.emitter, object);
    let (key_label, key_len) = ctx.data.add_string(property.as_bytes());
    let slot = abi::int_arg_reg_name(target, 0);
    let offset = reference.hash_offset;
    match target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("add {slot}, {object}, #{offset}")), // address the slot that holds the dynamic properties
        Arch::X86_64 => ctx.emitter.instruction(&format!("lea {slot}, [{object} + {offset}]")), // address the slot that holds the dynamic properties
    }
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 1), &key_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), key_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_property_hash_entry");
    Ok(())
}
