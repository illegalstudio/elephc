//! Purpose:
//! Lowers the arm of a Mixed-receiver property read or write that serves a packed record reached
//! through a boxed buffer (`$holder->untypedBuffer[$i]->field`).
//!
//! Called from:
//! - `mixed_property_reads::lower_mixed_prop_get` and
//!   `runtime_property_writes::lower_const_dynamic_prop_set`.
//!
//! Key details:
//! - `__rt_mixed_buffer_get` boxes a record element as Mixed tag 16 (record address plus the
//!   class's field table); the field is then resolved by name at run time by
//!   `__rt_packed_ref_get` / `__rt_packed_ref_set`, like a Zend property handler.
//! - The arm exists only in programs that declare a packed class, and costs one tag compare per
//!   Mixed-receiver access there; every other program emits nothing.

use super::*;

/// Emits the tag-16 arm of a Mixed-receiver property read. Returns the label the caller binds
/// after the ordinary lowering, or `None` when the program has no packed class or the result is
/// not a boxed value.
pub(super) fn emit_packed_ref_prop_get_arm(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    property: &str,
) -> Result<Option<String>> {
    if ctx.module.packed_class_infos.is_empty() {
        return Ok(None);
    }
    let skip = ctx.next_label("packed_ref_get_skip");
    let done = ctx.next_label("packed_ref_get_done");
    let (label, len) = ctx.data.add_string(property.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(object, "x0")?;
            ctx.emitter.instruction(&format!("cbz x0, {skip}"));                // a null receiver takes the ordinary path
            ctx.emitter.instruction("ldr x9, [x0]");                            // the receiver's Mixed tag
            ctx.emitter.instruction("cmp x9, #16");                             // a reference to a packed record?
            ctx.emitter.instruction(&format!("b.ne {skip}"));                   // no: the ordinary path
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(object, "rdi")?;
            ctx.emitter.instruction("test rdi, rdi");                           // a null receiver takes the ordinary path
            ctx.emitter.instruction(&format!("je {skip}"));                     // skip the record arm
            ctx.emitter.instruction("cmp QWORD PTR [rdi], 16");                 // a reference to a packed record?
            ctx.emitter.instruction(&format!("jne {skip}"));                    // no: the ordinary path
            abi::emit_symbol_address(ctx.emitter, "rsi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", len as i64);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_packed_ref_get");
    cast_loaded_mixed_pointer_to_result(ctx, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&skip);
    Ok(Some(done))
}

/// The property name of a Mixed-receiver write: a literal, or a string value computed at run time.
pub(super) enum PackedFieldName<'a> {
    Literal(&'a str),
    Value(ValueId),
}

/// Emits the tag-16 arm of a Mixed-receiver property write whose value is already boxed. Returns
/// the label the caller binds after the ordinary lowering, or `None` when no arm applies.
pub(super) fn emit_packed_ref_prop_set_arm(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    value: ValueId,
    property: PackedFieldName<'_>,
) -> Result<Option<String>> {
    if ctx.module.packed_class_infos.is_empty()
        || matches!(property, PackedFieldName::Value(name) if ctx.value_php_type(name)? != PhpType::Str)
        || !matches!(
            ctx.value_php_type(value)?.codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        )
    {
        return Ok(None);
    }
    let skip = ctx.next_label("packed_ref_set_skip");
    let done = ctx.next_label("packed_ref_set_done");
    let literal = match property {
        PackedFieldName::Literal(name) => Some(ctx.data.add_string(name.as_bytes())),
        PackedFieldName::Value(_) => None,
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(value, "x3")?;
            ctx.load_value_to_reg(object, "x0")?;
            ctx.emitter.instruction(&format!("cbz x0, {skip}"));                // a null receiver takes the ordinary path
            ctx.emitter.instruction("ldr x9, [x0]");                            // the receiver's Mixed tag
            ctx.emitter.instruction("cmp x9, #16");                             // a reference to a packed record?
            ctx.emitter.instruction(&format!("b.ne {skip}"));                   // no: the ordinary path
            match (&literal, &property) {
                (Some((label, len)), _) => {
                    abi::emit_symbol_address(ctx.emitter, "x1", label);
                    abi::emit_load_int_immediate(ctx.emitter, "x2", *len as i64);
                }
                (None, PackedFieldName::Value(name)) => ctx.load_string_value_to_regs(*name, "x1", "x2")?,
                (None, PackedFieldName::Literal(_)) => unreachable!("a literal name was interned above"),
            }
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(value, "rcx")?;
            ctx.load_value_to_reg(object, "rdi")?;
            ctx.emitter.instruction("test rdi, rdi");                           // a null receiver takes the ordinary path
            ctx.emitter.instruction(&format!("je {skip}"));                     // skip the record arm
            ctx.emitter.instruction("cmp QWORD PTR [rdi], 16");                 // a reference to a packed record?
            ctx.emitter.instruction(&format!("jne {skip}"));                    // no: the ordinary path
            match (&literal, &property) {
                (Some((label, len)), _) => {
                    abi::emit_symbol_address(ctx.emitter, "rsi", label);
                    abi::emit_load_int_immediate(ctx.emitter, "rdx", *len as i64);
                }
                (None, PackedFieldName::Value(name)) => ctx.load_string_value_to_regs(*name, "rsi", "rdx")?,
                (None, PackedFieldName::Literal(_)) => unreachable!("a literal name was interned above"),
            }
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_packed_ref_set");
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&skip);
    Ok(Some(done))
}
