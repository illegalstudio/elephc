//! Purpose:
//! ReflectionFunction and ReflectionMethod metadata resolution.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::reflection`.
//!
//! Key details:
//! - Preserves compile-time metadata, target-aware object layout, and ownership.

use super::*;

/// Resolves `ReflectionFunction(function)` metadata.
pub(super) fn reflection_function_metadata(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Result<ReflectionOwnerMetadata> {
    let Some(function_operand) = inst.operands.first().copied() else {
        return Ok(empty_reflection_metadata());
    };
    let function_name = const_required_string_operand(ctx, function_operand, "ReflectionFunction")?;
    let Some(function) = ctx.function_by_name(&function_name) else {
        if let Some((builtin_name, signature)) =
            reflection_builtin_function_signature(&function_name)
        {
            return reflection_builtin_function_metadata(ctx, &builtin_name, &signature);
        }
        return Ok(empty_reflection_metadata());
    };
    reflection_function_owner_metadata(ctx, function)
}

/// Metadata of one compiled function or closure body, as `ReflectionFunction` shows it.
pub(super) fn reflection_function_owner_metadata(
    ctx: &FunctionContext<'_>,
    function: &crate::ir::Function,
) -> Result<ReflectionOwnerMetadata> {
    let Some(signature) = function.signature.as_ref() else {
        return Ok(empty_reflection_metadata());
    };
    let reflected_name = function.name.trim_start_matches('\\').to_string();
    let pgsql_contract = function.flags.is_internal
        .then(|| elephc_builtin_contract::pgsql_function(&reflected_name))
        .flatten()
        .map(|contract| {
            elephc_builtin_contract::pgsql_signature(
                contract,
                crate::codegen::compile_php_version().version_id(),
            )
        });
    let required_parameter_count = pgsql_contract.as_ref().map_or_else(
        || reflection_required_parameter_count(signature),
        |contract| contract.required_param_count() as i64,
    );
    let is_deprecated = pgsql_contract
        .as_ref()
        .map_or(signature.deprecation.is_some(), |decl| decl.is_deprecated);
    let builtin_contract = elephc_builtin_contract::lookup(&reflected_name);
    let mut type_metadata = match &pgsql_contract {
        Some(declaration) => pgsql::pgsql_type(declaration.returns),
        None => reflection_owner_return_type_metadata(&reflected_name)
            .or_else(|| reflection_return_type_metadata(signature)),
    };
    if pgsql_contract.is_none()
        && builtin_contract.is_some_and(|contract| type_spec_allows_null(&contract.returns))
    {
        allow_null_type_metadata(type_metadata.as_mut());
    }
    let declaring_function = ReflectionDeclaringFunctionMember::Function {
        name: reflected_name.clone(),
        attr_names: function.attribute_names.clone(),
        attr_args: function.attribute_args.clone(),
        required_parameter_count,
        type_metadata: type_metadata.clone(),
        is_deprecated,
        is_generator: function.flags.is_generator,
        returns_reference: signature.by_ref_return,
    };
    let mut metadata = empty_reflection_metadata();
    metadata.reflected_name = Some(reflected_name);
    metadata.attr_names = function.attribute_names.clone();
    metadata.attr_args = function.attribute_args.clone();
    metadata.parameter_members = if let Some(declaration) = pgsql_contract.as_ref() {
        pgsql::pgsql_parameters(declaration, Some(declaring_function))
    } else {
        let mut members = reflection_parameter_members_with_declaring_function(
            ctx,
            signature,
            "",
            None,
            None,
            Some(declaring_function),
            &[],
            Some(&function.source_defaults),
        )?;
        if let Some(contract) = builtin_contract {
            for member in &mut members {
                if let Some(param) = contract.params.iter().find(|param| param.name == member.name)
                {
                    if type_spec_allows_null(&param.ty) {
                        member.allows_null = true;
                        allow_null_type_metadata(member.type_metadata.as_mut());
                    }
                }
            }
        }
        members
    };
    metadata.required_parameter_count = required_parameter_count;
    metadata.type_metadata = type_metadata;
    metadata.is_deprecated = is_deprecated;
    metadata.is_generator = function.flags.is_generator;
    metadata.returns_reference = signature.by_ref_return;
    Ok(metadata)
}

/// Builds metadata for a supported builtin `ReflectionFunction`.
pub(super) fn reflection_builtin_function_metadata(
    ctx: &FunctionContext<'_>,
    function_name: &str,
    signature: &FunctionSig,
) -> Result<ReflectionOwnerMetadata> {
    let is_deprecated = elephc_builtin_contract::lookup(function_name)
        .map_or(signature.deprecation.is_some(), |contract| {
            contract.deprecation.is_some_and(|deprecation| {
                deprecation.is_active_for(crate::codegen::compile_php_version())
            })
        });
    let required_parameter_count = reflection_required_parameter_count(signature);
    let contract = elephc_builtin_contract::lookup(&function_name);
    let mut type_metadata = reflection_owner_return_type_metadata(function_name)
        .or_else(|| reflection_return_type_metadata(signature));
    if contract.is_some_and(|contract| type_spec_allows_null(&contract.returns)) {
        allow_null_type_metadata(type_metadata.as_mut());
    }
    let declaring_function = ReflectionDeclaringFunctionMember::Function {
        name: function_name.to_string(),
        attr_names: Vec::new(),
        attr_args: Vec::new(),
        required_parameter_count,
        type_metadata: type_metadata.clone(),
        is_deprecated,
        is_generator: false,
        returns_reference: false,
    };
    let mut metadata = empty_reflection_metadata();
    metadata.reflected_name = Some(function_name.to_string());
    metadata.parameter_members = reflection_parameter_members_with_declaring_function(
        ctx,
        signature,
        "",
        None,
        None,
        Some(declaring_function),
        &[],
        None,
    )?;
    if let Some(contract) = contract {
        for member in &mut metadata.parameter_members {
            if let Some(param) = contract.params.iter().find(|param| param.name == member.name) {
                if type_spec_allows_null(&param.ty) {
                    member.allows_null = true;
                    allow_null_type_metadata(member.type_metadata.as_mut());
                }
            }
        }
    }
    metadata.required_parameter_count = required_parameter_count;
    metadata.type_metadata = type_metadata;
    metadata.is_deprecated = is_deprecated;
    Ok(metadata)
}

/// Returns whether a shared contract type admits PHP null.
fn type_spec_allows_null(ty: &elephc_builtin_contract::TypeSpec) -> bool {
    match ty {
        elephc_builtin_contract::TypeSpec::Null
        | elephc_builtin_contract::TypeSpec::Nullable(_) => true,
        elephc_builtin_contract::TypeSpec::Union(members) => members.iter().any(|member| {
            matches!(
                member,
                elephc_builtin_contract::TypeSpec::Null
                    | elephc_builtin_contract::TypeSpec::Nullable(_)
            )
        }),
        _ => false,
    }
}

/// Marks retained named/union reflection metadata as nullable.
fn allow_null_type_metadata(metadata: Option<&mut ReflectionParameterTypeMetadata>) {
    match metadata {
        Some(ReflectionParameterTypeMetadata::Named(named)) => named.allows_null = true,
        Some(ReflectionParameterTypeMetadata::Union(union)) => union.allows_null = true,
        Some(ReflectionParameterTypeMetadata::Intersection(_)) | None => {}
    }
}

/// Returns the canonical callable-builtin name and signature for ReflectionFunction.
pub(super) fn reflection_builtin_function_signature(function_name: &str) -> Option<(String, FunctionSig)> {
    let builtin_key = php_symbol_key(function_name.trim_start_matches('\\'));
    crate::types::first_class_callable_builtin_sig(&builtin_key)
        .map(|signature| (builtin_key, signature))
}

/// Returns whether a reflected function or method represents compiler builtin metadata.
pub(super) fn reflection_function_or_method_is_internal(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    metadata: &ReflectionOwnerMetadata,
) -> bool {
    if class_name == "ReflectionFunction" {
        let Some(name) = metadata.reflected_name.as_deref() else {
            return false;
        };
        if let Some(function) = ctx.function_by_name(name) {
            return function.flags.is_internal && elephc_builtin_contract::pgsql_function(name).is_some();
        }
        return reflection_builtin_function_signature(name).is_some();
    }
    metadata
        .parent_class_name
        .as_deref()
        .is_some_and(reflection_class_like_is_internal)
}

/// Resolves `ReflectionMethod(class, method)` metadata.
pub(super) fn reflection_method_metadata(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Result<ReflectionOwnerMetadata> {
    let Some(class_operand) = inst.operands.first().copied() else {
        return Ok(empty_reflection_metadata());
    };
    let Some(method_operand) = inst.operands.get(1).copied() else {
        return Ok(empty_reflection_metadata());
    };
    let reflected_class = const_string_or_class_operand(ctx, class_operand, "ReflectionMethod")?;
    reflection_method_metadata_for_name(ctx, &reflected_class, method_operand)
}

/// Resolves ReflectionMethod metadata for a runtime-selected declaring class.
pub(super) fn reflection_method_metadata_for_name(
    ctx: &FunctionContext<'_>,
    reflected_class: &str,
    method_operand: ValueId,
) -> Result<ReflectionOwnerMetadata> {
    let method_name = const_required_string_operand(ctx, method_operand, "ReflectionMethod")?;
    let method_key = php_symbol_key(&method_name);
    if let Some((_, info)) = resolve_reflection_class(ctx, reflected_class) {
        if let Some(member) =
            reflection_class_method_member(ctx, reflected_class, info, &method_key)?
        {
            return Ok(reflection_method_owner_metadata(ctx, member));
        }
    }
    if let Some(interface_name) = resolve_reflection_interface(ctx, reflected_class) {
        if let Some(info) = ctx.module.interface_infos.get(interface_name) {
            if let Some(member) =
                reflection_interface_method_member(ctx, info, interface_name, &method_key)?
            {
                return Ok(reflection_method_owner_metadata(ctx, member));
            }
        }
    }
    if let Some(trait_name) = resolve_reflection_trait(ctx, reflected_class) {
        if let Some(methods) = ctx.module.declared_trait_methods.get(trait_name) {
            if let Some(member) =
                reflection_trait_method_member(ctx, methods, trait_name, &method_key)?
            {
                return Ok(reflection_method_owner_metadata(ctx, member));
            }
        }
    }
    Ok(empty_reflection_metadata())
}

/// Builds direct ReflectionMethod constructor metadata from one reflected method member.
///
/// The reflected name comes from the MEMBER, not from the constructor's argument. Lookup is
/// case-insensitive, so `new ReflectionMethod(Box::class, "mAtCh")` finds a method declared
/// `Match` — and used to report `mAtCh` back, the caller's own lookup text, where PHP reports
/// the declaration (issue #571). The member carries the declared spelling, which is also what
/// every listing path now reports, so the two agree by construction.
pub(super) fn reflection_method_owner_metadata(
    ctx: &FunctionContext<'_>,
    member: ReflectionListedMember,
) -> ReflectionOwnerMetadata {
    let rendered_to_string = reflection_listed_method_to_string(ctx, &member);
    ReflectionOwnerMetadata {
        rendered_to_string: Some(rendered_to_string),
        reflected_name: Some(member.name.clone()),
        doc_comment: None,
        attr_names: member.attr_names,
        attr_args: member.attr_args,
        interface_names: Vec::new(),
        trait_names: Vec::new(),
        trait_aliases: Vec::new(),
        parent_names: Vec::new(),
        method_names: Vec::new(),
        property_names: Vec::new(),
        constant_names: Vec::new(),
        constant_members: Vec::new(),
        default_property_members: Vec::new(),
        constant_reflection_members: Vec::new(),
        enum_case_members: Vec::new(),
        method_members: Vec::new(),
        property_members: Vec::new(),
        property_hook_members: Vec::new(),
        constructor_member: None,
        parent_class_name: member.declaring_class_name,
        constant_value: member.constant_value,
        backing_value: member.backing_value,
        is_enum_case: member.is_enum_case,
        parameter_members: member.parameters,
        type_metadata: member.type_metadata,
        property_default_value: None,
        required_parameter_count: member.required_parameter_count,
        is_deprecated: member.is_deprecated,
        is_generator: member.is_generator,
        returns_reference: member.returns_reference,
        prototype_member: member.prototype_member,
        is_final: false,
        is_abstract: false,
        is_interface: false,
        is_trait: false,
        is_enum: false,
        is_readonly: false,
        is_anonymous: false,
        is_instantiable: false,
        is_cloneable: false,
        is_iterable: false,
        modifiers: reflection_method_modifiers_from_flags(member.flags),
        member_flags: member.flags,
    }
}
