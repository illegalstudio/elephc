//! Purpose:
//! Shares target-aware value conversions used by instance and static property stores.
//! Keeps storage compatibility and refcount behavior identical across both property paths.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects` for declared instance-property writes.
//! - `crate::codegen::lower_inst::static_properties` for static-property writes.
//!
//! Key details:
//! - Mixed object payloads are retained before entering a concrete object slot.
//! - Non-object Mixed payloads normalize to the null object sentinel.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::types::PhpType;

use super::super::context::FunctionContext;

/// Refuses null before a declared non-null object property loses the source's null tag.
pub(super) fn emit_nonnull_object_store_guard(
    ctx: &mut FunctionContext<'_>, value: crate::ir::ValueId,
    slot_ty: &PhpType, message: &str,
) -> crate::codegen::Result<()> {
    if !crate::types::builtin_classes::native_object_sink_needs_null_guard(
        slot_ty, &ctx.module.class_infos, &ctx.module.interface_infos,
    ) { return Ok(()); }
    super::predicates::emit_is_null_result(ctx, value)?;
    let accepted = ctx.next_label("object_property_nonnull");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &accepted);
    super::exceptions::emit_type_error(ctx, message);
    ctx.emitter.label(&accepted);
    Ok(())
}

/// Returns true when a boxed Mixed value can be unboxed into an object property slot.
pub(super) fn can_unbox_mixed_to_object_property(
    value_ty: &PhpType,
    slot_ty: &PhpType,
) -> bool {
    matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        && matches!(slot_ty.codegen_repr(), PhpType::Object(_))
}

/// Unboxes a Mixed property value into an independently retained object pointer.
///
/// Non-object payloads become the null object sentinel, matching the established
/// instance-property coercion. The caller remains responsible for releasing an
/// owning Mixed source after the retaining store has completed.
pub(super) fn emit_mixed_object_for_property_store(ctx: &mut FunctionContext<'_>) {
    let object_label = ctx.next_label("prop_store_mixed_value_object");
    let done = ctx.next_label("prop_store_mixed_value_done");
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            elephc_memoir::emit_compare_value_tag(ctx.emitter, "x0", elephc_memoir::ValueTag::OBJECT);                              // require the runtime object payload tag
            ctx.emitter.instruction(&format!("b.eq {}", object_label));         // store object payloads through the concrete slot path
            ctx.emitter.instruction("mov x0, #0");                              // normalize non-object payloads to the null sentinel
            ctx.emitter.instruction(&format!("b {}", done));                    // skip object-pointer promotion for non-object payloads
            ctx.emitter.label(&object_label);
            ctx.emitter.instruction("mov x0, x1");                              // promote the unboxed object pointer into the result register
        }
        Arch::X86_64 => {
            elephc_memoir::emit_compare_value_tag(ctx.emitter, "rax", elephc_memoir::ValueTag::OBJECT);                              // require the runtime object payload tag
            ctx.emitter.instruction(&format!("je {}", object_label));           // store object payloads through the concrete slot path
            ctx.emitter.instruction("xor eax, eax");                            // normalize non-object payloads to the null sentinel
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip object-pointer promotion for non-object payloads
            ctx.emitter.label(&object_label);
            ctx.emitter.instruction("mov rax, rdi");                            // promote the unboxed object pointer into the result register
        }
    }
    ctx.emitter.label(&done);
    abi::emit_incref_if_refcounted(
        ctx.emitter,
        &PhpType::Object(String::new()), // retain the object independently for property storage
    );
}
