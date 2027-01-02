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
    if let Some(closure) = reflection_closure_for_value(ctx, function_operand) {
        return reflection_closure_metadata(ctx, closure);
    }
    if let Some(target) = reflection_first_class_callable_target(ctx, function_operand) {
        if let Some((class_name, method_name)) = target.rsplit_once("::") {
            return reflection_method_metadata_for_names(ctx, class_name, method_name);
        }
        return reflection_function_metadata_for_name(ctx, target);
    }
    let function_name = const_required_string_operand(ctx, function_operand, "ReflectionFunction")?;
    reflection_function_metadata_for_name(ctx, &function_name)
}

/// Resolves `ReflectionFunction` metadata for one concrete function name.
pub(super) fn reflection_function_metadata_for_name(
    ctx: &FunctionContext<'_>,
    function_name: &str,
) -> Result<ReflectionOwnerMetadata> {
    let Some((function, reflected_name)) = reflection_function_by_name(ctx, function_name) else {
        if let Some((builtin_name, signature)) =
            reflection_builtin_function_signature(function_name)
        {
            return reflection_builtin_function_metadata(ctx, &builtin_name, &signature);
        }
        return Ok(empty_reflection_metadata());
    };
    if function.flags.is_closure {
        return reflection_closure_metadata(ctx, function);
    }
    let Some(signature) = function.signature.as_ref() else {
        return Ok(empty_reflection_metadata());
    };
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
    let builtin_contract = elephc_builtin_contract::lookup(&function_name);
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
    metadata.static_variables = function
        .static_variables
        .iter()
        .map(|variable| {
            let value = reflection_parameter_default_value(
                ctx,
                "",
                None,
                &variable.initializer,
            )?
            .unwrap_or(ReflectionParameterDefaultValue::Null);
            Ok(ReflectionDefaultPropertyMember {
                name: variable.name.clone(),
                value,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    metadata.type_metadata = type_metadata;
    metadata.is_deprecated = is_deprecated;
    metadata.is_generator = function.flags.is_generator;
    metadata.returns_reference = signature.by_ref_return;
    metadata.extension_name = reflection_builtin_extension_name(metadata.reflected_name.as_deref().unwrap_or_default());
    metadata.doc_comment = ctx
        .module
        .doc_comments
        .get(&format!("function:{}", php_symbol_key(metadata.reflected_name.as_deref().unwrap_or_default())))
        .cloned();
    Ok(metadata)
}

/// Resolves the closure literal backing a runtime `Closure` value.
///
/// Straight-line code stores a closure in a local and immediately reflects it. The EIR value
/// then loads that slot, so walking back to the dominating `StoreLocal` recovers the closure
/// descriptor without a runtime identity table.
pub(super) fn reflection_closure_for_value<'a>(
    ctx: &'a FunctionContext<'a>,
    value: ValueId,
) -> Option<&'a crate::ir::Function> {
    let mut seen = Vec::new();
    reflection_closure_for_value_seen(ctx, value, &mut seen)
}

/// Recursive worker for [`reflection_closure_for_value`].
fn reflection_closure_for_value_seen<'a>(
    ctx: &'a FunctionContext<'a>,
    value: ValueId,
    seen: &mut Vec<ValueId>,
) -> Option<&'a crate::ir::Function> {
    if seen.contains(&value) {
        return None;
    }
    seen.push(value);
    let value_ref = ctx.function.value(value)?;
    let crate::ir::ValueDef::Instruction { inst, .. } = value_ref.def else {
        return None;
    };
    let instruction = ctx.function.instruction(inst)?;
    match instruction.op {
        Op::ClosureNew => {
            let data = match instruction.immediate.as_ref()? {
                Immediate::Data(data) | Immediate::ProfiledData { data, .. } => *data,
                _ => return None,
            };
            let name = ctx.module.data.strings.get(data.as_raw() as usize)?;
            ctx.module
                .closures
                .iter()
                .find(|closure| closure.name == *name)
        }
        Op::LoadLocal => {
            let Immediate::LocalSlot(slot) = instruction.immediate.as_ref()? else {
                return None;
            };
            let slot = *slot;
            let current = ctx.current_instruction_id()?.as_raw() as usize;
            for earlier in ctx.function.instructions[..current].iter().rev() {
                if earlier.op == Op::StoreLocal
                    && earlier.immediate.as_ref() == Some(&Immediate::LocalSlot(slot))
                {
                    return reflection_closure_for_value_seen(
                        ctx,
                        *earlier.operands.first()?,
                        seen,
                    );
                }
            }
            None
        }
        Op::Acquire | Op::Move | Op::Borrow => reflection_closure_for_value_seen(
            ctx,
            *instruction.operands.first()?,
            seen,
        ),
        _ => None,
    }
}

/// Resolves the target string of a first-class callable stored in a runtime value.
fn reflection_first_class_callable_target<'a>(
    ctx: &'a FunctionContext<'a>,
    value: ValueId,
) -> Option<&'a str> {
    let mut seen = Vec::new();
    reflection_first_class_callable_target_seen(ctx, value, &mut seen)
}

/// Recursive worker for [`reflection_first_class_callable_target`].
fn reflection_first_class_callable_target_seen<'a>(
    ctx: &'a FunctionContext<'a>,
    value: ValueId,
    seen: &mut Vec<ValueId>,
) -> Option<&'a str> {
    if seen.contains(&value) {
        return None;
    }
    seen.push(value);
    let value_ref = ctx.function.value(value)?;
    let crate::ir::ValueDef::Instruction { inst, .. } = value_ref.def else {
        return None;
    };
    let instruction = ctx.function.instruction(inst)?;
    match instruction.op {
        Op::FirstClassCallableNew | Op::CallableValueNew => {
            let data = match instruction.immediate.as_ref()? {
                Immediate::Data(data) | Immediate::ProfiledData { data, .. } => *data,
                _ => return None,
            };
            ctx.module
                .data
                .strings
                .get(data.as_raw() as usize)
                .map(String::as_str)
        }
        Op::LoadLocal => {
            let Immediate::LocalSlot(slot) = instruction.immediate.as_ref()? else {
                return None;
            };
            let slot = *slot;
            let current = ctx.current_instruction_id()?.as_raw() as usize;
            for earlier in ctx.function.instructions[..current].iter().rev() {
                if earlier.op == Op::StoreLocal
                    && earlier.immediate.as_ref() == Some(&Immediate::LocalSlot(slot))
                {
                    return reflection_first_class_callable_target_seen(
                        ctx,
                        *earlier.operands.first()?,
                        seen,
                    );
                }
            }
            None
        }
        Op::Acquire | Op::Move | Op::Borrow => reflection_first_class_callable_target_seen(
            ctx,
            *instruction.operands.first()?,
            seen,
        ),
        _ => None,
    }
}

/// Builds `ReflectionFunction` metadata for one closure literal.
pub(super) fn reflection_closure_metadata(
    ctx: &FunctionContext<'_>,
    closure: &crate::ir::Function,
) -> Result<ReflectionOwnerMetadata> {
    let Some(signature) = closure.signature.as_ref() else {
        return Ok(empty_reflection_metadata());
    };
    let reflected_name = closure
        .display_name
        .clone()
        .unwrap_or_else(|| closure.name.clone());
    let declaring_function = ReflectionDeclaringFunctionMember::Function {
        name: reflected_name.clone(),
        attr_names: closure.attribute_names.clone(),
        attr_args: closure.attribute_args.clone(),
        required_parameter_count: reflection_required_parameter_count(signature),
        type_metadata: reflection_return_type_metadata(signature),
        is_deprecated: signature.deprecation.is_some(),
        is_generator: closure.flags.is_generator,
        returns_reference: signature.by_ref_return,
    };
    let mut metadata = empty_reflection_metadata();
    metadata.parameter_members = reflection_parameter_members_with_declaring_function(
        ctx,
        signature,
        closure.lexical_class.as_deref().unwrap_or(""),
        None,
        None,
        Some(declaring_function),
        &[],
        None,
    )?;
    metadata.required_parameter_count = reflection_required_parameter_count(signature);
    metadata.type_metadata = reflection_return_type_metadata(signature);
    metadata.is_deprecated = signature.deprecation.is_some();
    metadata.is_generator = closure.flags.is_generator;
    metadata.returns_reference = signature.by_ref_return;
    metadata.is_closure = true;
    metadata.is_anonymous = true;
    metadata.reflected_name = Some(reflected_name);
    metadata.static_variables = closure
        .static_variables
        .iter()
        .map(|variable| {
            let value = reflection_parameter_default_value(
                ctx,
                closure.lexical_class.as_deref().unwrap_or(""),
                closure
                    .lexical_class
                    .as_deref()
                    .and_then(|class| ctx.module.class_infos.get(class)),
                &variable.initializer,
            )?
            .unwrap_or(ReflectionParameterDefaultValue::Null);
            Ok(ReflectionDefaultPropertyMember {
                name: variable.name.clone(),
                value,
            })
        })
        .collect::<Result<Vec<_>>>()?;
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
    metadata.extension_name = reflection_builtin_extension_name(function_name);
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

/// Names the builtins a reflector can describe although a program cannot call them yet.
pub(super) fn reflection_only_internal_function_names() -> &'static [&'static str] {
    &["extract"]
}

/// Resolves a PHP function name, including include-variant mangled declarations.
pub(super) fn reflection_function_by_name<'a>(
    ctx: &'a FunctionContext<'a>,
    function_name: &str,
) -> Option<(&'a crate::ir::Function, String)> {
    if let Some(function) = ctx.function_by_name(function_name) {
        return Some((function, function.name.trim_start_matches('\\').to_string()));
    }
    let key = php_symbol_key(function_name.trim_start_matches('\\'));
    let suffix = format!("_{}", key);
    ctx.module
        .functions
        .iter()
        .find(|function| {
            function.name.starts_with("__elephc_include_variant_")
                && function.name.ends_with(&suffix)
        })
        .map(|function| (function, function_name.trim_start_matches('\\').to_string()))
}

/// Returns the PHP extension display name backing an internal function or method.
pub(super) fn reflection_builtin_extension_name(function_name: &str) -> Option<String> {
    elephc_builtin_contract::lookup(function_name.trim_start_matches('\\')).map(|contract| {
        match contract.module.php_name() {
            "core" => "Core".to_string(),
            "reflection" => "Reflection".to_string(),
            "spl" => "SPL".to_string(),
            other => other.to_string(),
        }
    })
}

/// Returns the canonical callable-builtin name and signature for ReflectionFunction.
pub(super) fn reflection_builtin_function_signature(function_name: &str) -> Option<(String, FunctionSig)> {
    let builtin_key = php_symbol_key(function_name.trim_start_matches('\\'));
    if let Some(signature) = crate::types::first_class_callable_builtin_sig(&builtin_key) {
        return Some((builtin_key, signature));
    }
    // php-src's reflection corpus names a handful of internal functions elephc does not
    // implement, only to assert their reflection metadata. Keep their identity visible
    // without claiming call support.
    let signature = match builtin_key.as_str() {
        "extract" => Some(FunctionSig {
            params: vec![("array".to_string(), PhpType::Array(Box::new(PhpType::Mixed)))],
            param_type_exprs: vec![Some(TypeExpr::Named(crate::names::Name::unqualified("array")))],
            param_attributes: vec![Vec::new()],
            defaults: vec![None],
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![true],
            declared_params: vec![true],
            variadic: None,
            deprecation: None,
            is_generator: false,
        }),
        _ => None,
    };
    signature.map(|signature| (builtin_key, signature))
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
    let reflected_class = const_string_or_object_class(ctx, class_operand, "ReflectionMethod")?;
    let method_name = const_required_string_operand(ctx, method_operand, "ReflectionMethod")?;
    reflection_method_metadata_for_names(ctx, &reflected_class, &method_name)
}

/// Resolves ReflectionMethod metadata for one class/interface/trait and method name.
pub(super) fn reflection_method_metadata_for_names(
    ctx: &FunctionContext<'_>,
    reflected_class: &str,
    method_name: &str,
) -> Result<ReflectionOwnerMetadata> {
    let method_key = php_symbol_key(method_name);
    if let Some((_, info)) = resolve_reflection_class(ctx, reflected_class) {
        if let Some(member) =
            reflection_class_method_member(ctx, reflected_class, info, &method_key)?
        {
            return reflection_method_owner_metadata_with_statics(ctx, member);
        }
    }
    if let Some(interface_name) = resolve_reflection_interface(ctx, reflected_class) {
        if let Some(info) = ctx.module.interface_infos.get(interface_name) {
            if let Some(member) =
                reflection_interface_method_member(ctx, info, interface_name, &method_key)?
            {
                return reflection_method_owner_metadata_with_statics(ctx, member);
            }
        }
    }
    if let Some(trait_name) = resolve_reflection_trait(ctx, reflected_class) {
        if let Some(methods) = ctx.module.declared_trait_methods.get(trait_name) {
            if let Some(member) =
                reflection_trait_method_member(ctx, methods, trait_name, &method_key)?
            {
                return reflection_method_owner_metadata_with_statics(ctx, member);
            }
        }
    }
    Ok(empty_reflection_metadata())
}

/// Returns the emitted body of `class_name::method_name`, matching both names without case.
///
/// The shared callable index resolves functions and closures only, so methods are looked up in
/// the module's own method table.
fn reflection_emitted_method<'a>(
    ctx: &FunctionContext<'a>,
    class_name: &str,
    method_name: &str,
) -> Option<&'a crate::ir::Function> {
    ctx.module.class_methods.iter().find(|function| {
        function
            .name
            .rsplit_once("::")
            .is_some_and(|(owner, name)| {
                name.eq_ignore_ascii_case(method_name) && owner.eq_ignore_ascii_case(class_name)
            })
    })
}

/// Builds method metadata and attaches the method's `static` variables for reflection.
pub(super) fn reflection_method_owner_metadata_with_statics(
    ctx: &FunctionContext<'_>,
    member: ReflectionListedMember,
) -> Result<ReflectionOwnerMetadata> {
    let mut metadata = reflection_method_owner_metadata(ctx, member);
    let (Some(declaring), Some(method_name)) = (
        metadata.parent_class_name.as_deref(),
        metadata.reflected_name.as_deref(),
    ) else {
        return Ok(metadata);
    };
    let Some(function) = reflection_emitted_method(ctx, declaring, method_name) else {
        return Ok(metadata);
    };
    let current_info = ctx.module.class_infos.get(declaring);
    metadata.static_variables = function
        .static_variables
        .iter()
        .map(|variable| {
            let value = reflection_parameter_default_value(
                ctx,
                declaring,
                current_info,
                &variable.initializer,
            )?
            .unwrap_or(ReflectionParameterDefaultValue::Null);
            Ok(ReflectionDefaultPropertyMember {
                name: variable.name.clone(),
                value,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(metadata)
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
    let doc_comment = member.declaring_class_name.as_deref().and_then(|declaring| {
        ctx.module
            .doc_comments
            .get(&format!(
                "method:{}::{}",
                php_symbol_key(declaring),
                php_symbol_key(&member.name)
            ))
            .cloned()
    });
    ReflectionOwnerMetadata {
        rendered_to_string: Some(rendered_to_string),
        doc_comment,
        reflected_name: Some(member.name.clone()),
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
        static_variables: Vec::new(),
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
        is_closure: false,
        extension: None,
        zend_extension: None,
        extension_name: None,
        is_instantiable: false,
        is_cloneable: false,
        is_iterable: false,
        modifiers: reflection_method_modifiers_from_flags(member.flags),
        member_flags: member.flags,
    }
}

