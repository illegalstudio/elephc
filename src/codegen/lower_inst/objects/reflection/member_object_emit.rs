//! Purpose:
//! Reflection method/property object allocation.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::reflection`.
//!
//! Key details:
//! - Preserves compile-time metadata, target-aware object layout, and ownership.

use super::*;

/// Allocates and populates one ReflectionMethod/ReflectionProperty object.
pub(super) fn emit_reflection_member_object(
    ctx: &mut FunctionContext<'_>,
    member_class_name: &str,
    member: &ReflectionListedMember,
) -> Result<()> {
    let (class_id, property_count, uninitialized_marker_offsets) = {
        let class_info = ctx
            .module
            .class_infos
            .get(member_class_name)
            .ok_or_else(|| {
                CodegenIrError::unsupported(format!("unknown class {}", member_class_name))
            })?;
        (
            class_info.class_id,
            class_info.properties.len(),
            super::super::uninitialized_property_marker_offsets(class_info),
        )
    };
    super::super::emit_object_allocation(
        ctx,
        class_id,
        property_count,
        false,
        &uninitialized_marker_offsets,
        &[],
    )?;
    let class_info = ctx
        .module
        .class_infos
        .get(member_class_name)
        .ok_or_else(|| CodegenIrError::missing_entry("class", 0))?;
    let name_offset = reflection_property_offset(class_info, "__name")?;
    emit_reflection_string_property(ctx, &member.name, name_offset, name_offset + 8);
    let public_name_offset = reflection_property_offset(class_info, "name")?;
    emit_reflection_literal_string_property(
        ctx,
        &member.name,
        public_name_offset,
        public_name_offset + 8,
    );
    emit_reflection_attrs_property(
        ctx,
        member_class_name,
        &member.attr_names,
        &member.attr_args,
    )?;
    emit_reflection_declaring_class_property(
        ctx,
        member_class_name,
        member.declaring_class_name.as_deref(),
    )?;
    if matches!(member_class_name, "ReflectionProperty" | "ReflectionClassConstant") {
        if let Some(declaring) = member.declaring_class_name.as_deref() {
            let kind = if member_class_name == "ReflectionProperty" {
                "property"
            } else {
                "constant"
            };
            let doc_key = format!(
                "{kind}:{}::{}",
                php_symbol_key(declaring),
                php_symbol_key(&member.name)
            );
            if let Some(doc_comment) = ctx.module.doc_comments.get(&doc_key).cloned() {
                emit_reflection_owner_string_property_by_name(ctx, member_class_name, "__doc_comment", &doc_comment)?;
            }
        }
    }
    if member_class_name == "ReflectionMethod" {
        // Internal methods such as `finfo::set_flags` carry a TENTATIVE return type: PHP's
        // `getReturnType()` answers null while `getTentativeReturnType()` exposes the contract.
        let tentative_return = member.declaring_class_name.as_deref().is_some_and(|class| {
            super::class_traits::reflection_class_like_is_internal(class)
                && elephc_builtin_contract::reflection_methods::has_tentative_return(
                    class,
                    &member.name,
                )
        });
        if let Some(declaring) = member.declaring_class_name.as_deref() {
            let (file, start_line, end_line, doc_comment) =
                reflection_method_source_metadata(ctx, declaring, &member.name);
            if let Some(file) = file {
                emit_reflection_owner_string_property_by_name(ctx, member_class_name, "__file", &file)?;
            }
            if let Some(start_line) = start_line {
                emit_reflection_owner_int_property(ctx, member_class_name, "__start_line", i64::from(start_line))?;
            }
            if let Some(end_line) = end_line {
                emit_reflection_owner_int_property(ctx, member_class_name, "__end_line", i64::from(end_line))?;
            }
            if let Some(doc_comment) = doc_comment {
                emit_reflection_owner_string_property_by_name(ctx, member_class_name, "__doc_comment", &doc_comment)?;
            }
        }
        // The same `__string` slot the standalone `new ReflectionMethod(...)` path fills, for the
        // entries `ReflectionClass::getMethods()` hands back (#1080).
        let method_string = reflection_listed_method_to_string(ctx, member);
        emit_reflection_owner_dump_property(
            ctx,
            member_class_name,
            &method_string,
        )?;
        emit_reflection_parameter_array_property_by_name(
            ctx,
            member_class_name,
            "__parameters",
            &member.parameters,
        )?;
        emit_reflection_owner_int_property(
            ctx,
            member_class_name,
            "__required_parameter_count",
            member.required_parameter_count,
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__has_return_type",
            member.type_metadata.is_some() && !tentative_return,
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__has_tentative_return_type",
            tentative_return,
        )?;
        emit_reflection_owner_type_property(ctx, member_class_name, member.type_metadata.as_ref())?;
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__is_deprecated",
            member.is_deprecated,
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__is_generator",
            member.is_generator,
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__returns_reference",
            member.returns_reference,
        )?;
        emit_reflection_owner_int_property(
            ctx,
            member_class_name,
            "__modifiers",
            member.modifiers,
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__has_prototype",
            member.prototype_member.is_some(),
        )?;
        emit_reflection_method_prototype_property(ctx, member.prototype_member.as_deref())?;
    }
    if member_class_name == "ReflectionProperty" {
        emit_reflection_owner_int_property(
            ctx,
            member_class_name,
            "__modifiers",
            member.modifiers,
        )?;
        emit_reflection_owner_type_property(ctx, member_class_name, member.type_metadata.as_ref())?;
        emit_reflection_owner_type_property_by_name(
            ctx,
            member_class_name,
            "__settable_type",
            member.type_metadata.as_ref(),
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__has_default_value",
            member.default_value.is_some(),
        )?;
        emit_reflection_owner_default_value_property(
            ctx,
            member_class_name,
            member.default_value.as_ref(),
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__has_hooks",
            !member.property_hook_members.is_empty(),
        )?;
        if !member.property_hook_members.is_empty() {
            emit_reflection_property_hook_array_property_by_name(
                ctx,
                member_class_name,
                "__hooks",
                &member.property_hook_members,
            )?;
        }
        let set_visibility = member
            .declaring_class_name
            .as_deref()
            .and_then(|declaring| ctx.module.class_infos.get(declaring))
            .and_then(|info| info.property_set_visibilities.get(&member.name));
        let property_string = reflection_property_to_string(
            &member.name,
            member.flags,
            member.type_metadata.as_ref(),
            member.default_value.as_ref(),
            set_visibility,
            &member.property_hook_members,
            true,
        );
        emit_reflection_owner_string_property_by_name(
            ctx,
            member_class_name,
            "__string",
            &property_string,
        )?;
    }
    if member_class_name == "ReflectionClassConstant" {
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__has_type",
            member.type_metadata.is_some(),
        )?;
        emit_reflection_owner_type_property(ctx, member_class_name, member.type_metadata.as_ref())?;
    }
    if matches!(
        member_class_name,
        "ReflectionClassConstant" | "ReflectionEnumUnitCase" | "ReflectionEnumBackedCase"
    ) {
        if let Some(value) = &member.constant_value {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            emit_reflection_constant_value_as_mixed(ctx, value);
            emit_reflection_owner_mixed_property_from_result(ctx, member_class_name, "__value")?;
        }
        emit_reflection_owner_bool_property(
            ctx,
            member_class_name,
            "__is_enum_case",
            member.is_enum_case,
        )?;
        emit_reflection_owner_int_property(
            ctx,
            member_class_name,
            "__modifiers",
            member.modifiers,
        )?;
    }
    if member_class_name == "ReflectionEnumBackedCase" {
        if let Some(value) = &member.backing_value {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            emit_reflection_constant_value_as_mixed(ctx, value);
            emit_reflection_owner_mixed_property_from_result(
                ctx,
                member_class_name,
                "__backing_value",
            )?;
        }
    }
    if matches!(
        member_class_name,
        "ReflectionEnumUnitCase" | "ReflectionEnumBackedCase"
    ) {
        emit_reflection_enum_property(ctx, member_class_name, member.declaring_class_name.as_deref())?;
    }
    emit_reflection_member_flag_properties(ctx, member_class_name, member.flags)?;
    Ok(())
}

/// Allocates and populates one ReflectionParameter object.
pub(super) fn emit_reflection_parameter_object(
    ctx: &mut FunctionContext<'_>,
    parameter: &ReflectionParameterMember,
) -> Result<()> {
    let (class_id, property_count, uninitialized_marker_offsets) = {
        let class_info = ctx
            .module
            .class_infos
            .get("ReflectionParameter")
            .ok_or_else(|| CodegenIrError::unsupported("unknown class ReflectionParameter"))?;
        (
            class_info.class_id,
            class_info.properties.len(),
            super::super::uninitialized_property_marker_offsets(class_info),
        )
    };
    super::super::emit_object_allocation(
        ctx,
        class_id,
        property_count,
        false,
        &uninitialized_marker_offsets,
        &[],
    )?;
    emit_reflection_parameter_properties(ctx, parameter)
}

