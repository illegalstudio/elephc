//! Purpose:
//! Reflection owner object allocation and core property population.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::reflection`.
//!
//! Key details:
//! - Preserves compile-time metadata, target-aware object layout, and ownership.
//! - Class-default Errors are retained until getDefaultProperties requests their values.

use super::*;

/// Releases generic defaults in the builtin Reflection prefix before metadata replaces them.
///
/// A user subclass is allocated through the ordinary object path, which initializes inherited
/// strings, arrays, objects, and boxed values. Reflection metadata writers expect the zeroed
/// builtin allocation shape, so every inherited owner slot is retired by its declared storage
/// type and reset before those writers run. User-declared suffix slots remain untouched.
pub(super) fn clear_reflection_owner_prefix(
    ctx: &mut FunctionContext<'_>,
    owner_class_name: &str,
    object: ValueId,
) -> Result<()> {
    let class_info = ctx
        .module
        .class_infos
        .get(owner_class_name)
        .ok_or_else(|| CodegenIrError::unsupported(format!("unknown class {}", owner_class_name)))?;
    let slots = class_info
        .properties
        .iter()
        .enumerate()
        .map(|(index, (_name, ty))| {
            let owned_reference = class_info.property_slot_owns_reference(index);
            (8 + index * 16, ty.codegen_repr(), owned_reference)
        })
        .collect::<Vec<_>>();
    for (offset, ty, owned_reference) in slots {
        ctx.load_value_to_result(object)?;
        let result_reg = abi::int_result_reg(ctx.emitter);
        let object_reg = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_push_reg(ctx.emitter, result_reg);
        abi::emit_load_from_address(ctx.emitter, result_reg, result_reg, offset);
        if owned_reference {
            abi::emit_call_label(ctx.emitter, "__rt_reference_cell_release");
        } else if ty == PhpType::Str {
            abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
        } else {
            abi::emit_decref_if_refcounted(ctx.emitter, &ty);
        }
        abi::emit_pop_reg(ctx.emitter, object_reg);
        abi::emit_store_zero_to_address(ctx.emitter, object_reg, offset);
        abi::emit_store_zero_to_address(ctx.emitter, object_reg, offset + 8);
        abi::emit_reg_move(ctx.emitter, result_reg, object_reg);
    }
    Ok(())
}

/// Allocates and populates one builtin Reflection owner object from metadata.
pub(super) fn emit_reflection_owner_object(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    metadata: &ReflectionOwnerMetadata,
) -> Result<()> {
    let (class_id, property_count, uninitialized_marker_offsets) = {
        let class_info = ctx
            .module
            .class_infos
            .get(class_name)
            .ok_or_else(|| CodegenIrError::unsupported(format!("unknown class {}", class_name)))?;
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
    // Nested reflector allocation (for example a parameter's declaring function) changes the
    // result register. Preserve the owner object this call just allocated and restore it after
    // populating its slots, so the caller stores the requested reflector, not a nested one.
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result_reg);
    let emitted = emit_reflection_owner_metadata(ctx, class_name, metadata);
    abi::emit_pop_reg(ctx.emitter, result_reg);
    emitted
}

/// Allocates and populates a reflector, saving its pointer in the EIR result slot first.
///
/// Nested reflector construction (for example a parameter's declaring function) can leave the
/// machine result register pointing at the nested object. Saving the freshly allocated owner in
/// its EIR slot before populating metadata and reloading it afterwards keeps the caller's object.
pub(super) fn emit_reflection_owner_object_saved(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    metadata: &ReflectionOwnerMetadata,
    result: ValueId,
) -> Result<()> {
    let (class_id, property_count, uninitialized_marker_offsets) = {
        let class_info = ctx
            .module
            .class_infos
            .get(class_name)
            .ok_or_else(|| CodegenIrError::unsupported(format!("unknown class {}", class_name)))?;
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
    ctx.store_result_value(result)?;
    let emitted = emit_reflection_owner_metadata(ctx, class_name, metadata);
    ctx.load_value_to_result(result)?;
    emitted
}

/// Returns php's file/line/doc-comment metadata for one reflected declaration.
///
/// Internal declarations carry no physical span, so their getters keep the empty/zero
/// sentinels and report `false`, matching php.
pub(super) fn reflection_source_metadata(
    ctx: &FunctionContext<'_>,
    owner_class_name: &str,
    metadata: &ReflectionOwnerMetadata,
) -> (Option<String>, Option<u32>, Option<u32>, Option<String>) {
    let (span, doc_key) = match owner_class_name {
        "ReflectionClass" | "ReflectionObject" | "ReflectionEnum" => {
            let Some(name) = metadata.reflected_name.as_deref() else {
                return (None, None, None, None);
            };
            let span = resolve_reflection_class(ctx, name)
                .filter(|(_, info)| !info.is_internal)
                .map(|(_, info)| info.declaration_span)
                .or_else(|| {
                    resolve_reflection_interface(ctx, name)
                        .and_then(|interface| ctx.module.interface_infos.get(interface))
                        .map(|info| info.declaration_span)
                })
                .or_else(|| {
                    resolve_reflection_trait(ctx, name)
                        .and_then(|trait_name| ctx.module.declared_trait_spans.get(trait_name).copied())
                });
            (span, format!("class:{}", php_symbol_key(name)))
        }
        "ReflectionFunction" => {
            let Some(name) = metadata.reflected_name.as_deref() else {
                return (None, None, None, None);
            };
            let span = reflection_function_by_name(ctx, name)
                .map(|(function, _)| function)
                .filter(|function| !function.flags.is_internal)
                .and_then(|function| function.declaration_span);
            (span, format!("function:{}", php_symbol_key(name)))
        }
        "ReflectionMethod" => {
            let (Some(name), Some(declaring)) =
                (metadata.reflected_name.as_deref(), metadata.parent_class_name.as_deref())
            else {
                return (None, None, None, None);
            };
            let (file, start, end, doc) =
                reflection_method_source_metadata(ctx, declaring, name);
            return (file, start, end, doc);
        }
        _ => return (None, None, None, None),
    };
    let Some(span) = span.filter(|span| *span != crate::span::Span::dummy()) else {
        return (None, None, None, None);
    };
    let file = ctx
        .module
        .source_paths
        .get(&span.source_id())
        .cloned();
    let doc = ctx.module.doc_comments.get(&doc_key).cloned();
    (file, Some(span.line), Some(span.end_line), doc)
}

/// Returns file/line/doc-comment metadata for one user method declaration.
pub(super) fn reflection_method_source_metadata(
    ctx: &FunctionContext<'_>,
    declaring: &str,
    method_name: &str,
) -> (Option<String>, Option<u32>, Option<u32>, Option<String>) {
    let Some(span) = reflection_method_declaration_span(ctx, declaring, method_name)
        .filter(|span| *span != crate::span::Span::dummy())
    else {
        return (None, None, None, None);
    };
    let file = ctx.module.source_paths.get(&span.source_id()).cloned();
    let doc = ctx
        .module
        .doc_comments
        .get(&format!(
            "method:{}::{}",
            php_symbol_key(declaring),
            php_symbol_key(method_name)
        ))
        .cloned();
    (file, Some(span.line), Some(span.end_line), doc)
}

/// Returns the source span of one user method declaration, if the compile retained it.
fn reflection_method_declaration_span(
    ctx: &FunctionContext<'_>,
    declaring: &str,
    method_name: &str,
) -> Option<crate::span::Span> {
    let key = php_symbol_key(method_name);
    if let Some(info) = ctx.module.class_infos.get(declaring) {
        if let Some(method) = info
            .method_decls
            .iter()
            .find(|method| php_symbol_key(&method.name) == key)
        {
            return Some(method.span);
        }
    }
    if let Some(method) = ctx
        .module
        .interface_infos
        .get(declaring)
        .and_then(|info| {
            info.method_decls
                .iter()
                .find(|method| php_symbol_key(&method.name) == key)
        })
    {
        return Some(method.span);
    }
    ctx.module
        .declared_trait_methods
        .get(declaring)
        .or_else(|| {
            resolve_reflection_trait(ctx, declaring)
                .and_then(|trait_name| ctx.module.declared_trait_methods.get(trait_name))
        })
        .and_then(|methods| methods.get(&key))
        .map(|method| method.span)
}

/// Populates Reflection metadata on an object already held in the integer result register.
/// Builtin-owner offsets keep same-named private properties declared by a user subclass intact.
pub(super) fn emit_reflection_owner_metadata(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    metadata: &ReflectionOwnerMetadata,
) -> Result<()> {
    let object_class_name = class_name;
    let owner_class_name = reflection_owner_base_class(ctx, object_class_name)
        .unwrap_or_else(|| object_class_name.to_string());
    let class_name = owner_class_name.as_str();
    let is_reflection_class_owner =
        matches!(class_name, "ReflectionClass" | "ReflectionObject" | "ReflectionEnum");
    if let Some(reflected_name) = metadata.reflected_name.as_deref() {
        emit_reflection_owner_string_property_by_name(ctx, class_name, "__name", reflected_name)?;
        let module = if is_reflection_class_owner {
            elephc_builtin_contract::lookup_class(reflected_name).map(|contract| contract.module)
        } else if class_name == "ReflectionFunction" && reflection_function_or_method_is_internal(ctx, class_name, metadata) {
            elephc_builtin_contract::lookup(reflected_name).map(|contract| contract.module)
        } else if class_name == "ReflectionMethod" {
            metadata.parent_class_name.as_deref().and_then(elephc_builtin_contract::lookup_class)
                .map(|contract| contract.module)
        } else {
            None
        };
        if let Some(module) = module.filter(|module| module.is_php()) {
            emit_reflection_owner_string_property_by_name(ctx, class_name, "__extension_name", module.registered_name())?;
        }
        let public_name_offset = ctx
            .module
            .class_infos
            .get(object_class_name)
            .and_then(|info| info.property_offsets.get("name").copied());
        if let Some(offset) = public_name_offset {
            if owner_class_name != "ReflectionParameter" {
                emit_reflection_literal_string_property(ctx, reflected_name, offset, offset + 8);
            }
        }
        if is_reflection_class_owner || owner_class_name == "ReflectionEnum" {
            emit_reflection_class_name_parts(ctx, class_name, reflected_name)?;
        }
        let (file, start_line, end_line, doc_comment) =
            reflection_source_metadata(ctx, class_name, metadata);
        if let Some(file) = file {
            emit_reflection_owner_string_property_by_name(ctx, class_name, "__file", &file)?;
        }
        if let Some(start_line) = start_line {
            emit_reflection_owner_int_property(
                ctx,
                class_name,
                "__start_line",
                i64::from(start_line),
            )?;
        }
        if let Some(end_line) = end_line {
            emit_reflection_owner_int_property(
                ctx,
                class_name,
                "__end_line",
                i64::from(end_line),
            )?;
        }
        let doc_comment = metadata.doc_comment.clone().or(doc_comment);
        if let Some(doc_comment) = doc_comment {
            let has_doc_slot = ctx
                .module
                .class_infos
                .get(class_name)
                .is_some_and(|info| info.property_offsets.contains_key("__doc_comment"));
            if has_doc_slot {
                emit_reflection_owner_string_property_by_name(
                    ctx,
                    class_name,
                    "__doc_comment",
                    &doc_comment,
                )?;
            }
        }
        if owner_class_name == "ReflectionZendExtension" {
            if let Some(extension) = metadata.zend_extension.as_ref() {
                emit_reflection_owner_string_property_by_name(
                    ctx,
                    class_name,
                    "__author",
                    &extension.author,
                )?;
                emit_reflection_owner_string_property_by_name(
                    ctx,
                    class_name,
                    "__copyright",
                    &extension.copyright,
                )?;
                emit_reflection_owner_string_property_by_name(
                    ctx,
                    class_name,
                    "__url",
                    &extension.url,
                )?;
                emit_reflection_owner_string_property_by_name(
                    ctx,
                    class_name,
                    "__version",
                    &extension.version,
                )?;
            }
        }
        if owner_class_name == "ReflectionExtension" {
            if let Some(extension) = metadata.extension.as_ref() {
                emit_reflection_owner_string_property_by_name(
                    ctx,
                    class_name,
                    "__version",
                    &extension.version,
                )?;
                emit_reflection_owner_string_array_property_by_name(
                    ctx,
                    class_name,
                    "__class_names",
                    &extension.class_names,
                )?;
                emit_reflection_class_array_property_by_name(
                    ctx,
                    class_name,
                    "__classes",
                    &extension.class_names,
                )?;
                emit_reflection_function_array_property_by_name(
                    ctx,
                    class_name,
                    "__functions",
                    &extension.function_names,
                )?;
                let _ = &extension.dependencies;
                emit_reflection_owner_bool_property(
                    ctx,
                    class_name,
                    "__is_persistent",
                    extension.is_persistent,
                )?;
                emit_reflection_owner_bool_property(
                    ctx,
                    class_name,
                    "__is_temporary",
                    extension.is_temporary,
                )?;
            }
        }
        if is_reflection_class_owner {
            emit_reflection_owner_string_array_property_by_name(
                ctx,
                class_name,
                "__interface_names",
                &metadata.interface_names,
            )?;
            emit_reflection_class_array_property_by_name(
                ctx,
                class_name,
                "__interfaces",
                &metadata.interface_names,
            )?;
            emit_reflection_owner_string_array_property_by_name(
                ctx,
                class_name,
                "__trait_names",
                &metadata.trait_names,
            )?;
            emit_reflection_class_array_property_by_name(
                ctx,
                class_name,
                "__traits",
                &metadata.trait_names,
            )?;
            emit_reflection_string_assoc_property_by_name(
                ctx,
                class_name,
                "__trait_aliases",
                &metadata.trait_aliases,
            )?;
            emit_reflection_owner_string_array_property_by_name(
                ctx,
                class_name,
                "__parent_names",
                &metadata.parent_names,
            )?;
            emit_reflection_owner_string_array_property_by_name(
                ctx,
                class_name,
                "__method_names",
                &metadata.method_names,
            )?;
            emit_reflection_owner_string_array_property_by_name(
                ctx,
                class_name,
                "__property_names",
                &metadata.property_names,
            )?;
            emit_reflection_owner_string_array_property_by_name(
                ctx,
                class_name,
                "__constant_names",
                &metadata.constant_names,
            )?;
            emit_reflection_constant_array_property_by_name(
                ctx,
                class_name,
                "__constants",
                &metadata.constant_members,
            )?;
            emit_reflection_default_property_array_property_by_name(
                ctx,
                class_name,
                "__default_properties",
                &metadata.default_property_members,
            )?;
            if let Some(message) = metadata.default_property_members.iter().find_map(|member| {
                if let ReflectionParameterDefaultValue::DeferredError(message) = &member.value {
                    Some(message.as_str())
                } else {
                    None
                }
            }) {
                emit_reflection_owner_string_property_by_name(ctx, class_name, "__default_error", message)?;
            }
            emit_reflection_member_array_property_by_name(
                ctx,
                class_name,
                "__reflection_constants",
                "ReflectionClassConstant",
                &metadata.constant_reflection_members,
            )?;
            emit_reflection_member_array_property_by_name(
                ctx,
                class_name,
                "__methods",
                "ReflectionMethod",
                &metadata.method_members,
            )?;
            emit_reflection_constructor_property(
                ctx,
                class_name,
                metadata.constructor_member.as_ref(),
            )?;
            emit_reflection_parent_class_property(
                ctx,
                class_name,
                metadata.parent_class_name.as_deref(),
            )?;
            emit_reflection_member_array_property_by_name(
                ctx,
                class_name,
                "__properties",
                "ReflectionProperty",
                &metadata.property_members,
            )?;
        } else if owner_class_name == "ReflectionFunction" {
            let (_, short_name) = reflection_name_parts(reflected_name);
            emit_reflection_owner_string_property_by_name(ctx, class_name, "__short_name", short_name)?;
        }
        if owner_class_name == "ReflectionEnum" {
            let case_names = metadata
                .enum_case_members
                .iter()
                .map(|member| member.name.clone())
                .collect::<Vec<_>>();
            let case_class = if metadata.type_metadata.is_some() {
                "ReflectionEnumBackedCase"
            } else {
                "ReflectionEnumUnitCase"
            };
            emit_reflection_owner_string_array_property_by_name(
                ctx,
                class_name,
                "__case_names",
                &case_names,
            )?;
            emit_reflection_member_array_property_by_name(
                ctx,
                class_name,
                "__cases",
                case_class,
                &metadata.enum_case_members,
            )?;
            emit_reflection_owner_bool_property(
                ctx,
                class_name,
                "__is_backed",
                metadata.type_metadata.is_some(),
            )?;
            emit_reflection_owner_type_property_by_name(
                ctx,
                class_name,
                "__backing_type",
                metadata.type_metadata.as_ref(),
            )?;
        }
        if owner_class_name == "ReflectionFunction" {
            emit_reflection_function_name_parts(ctx, reflected_name)?;
        }
        if owner_class_name == "ReflectionMethod" {
            emit_reflection_method_name_parts(ctx, reflected_name)?;
        }
    }
    if matches!(owner_class_name.as_str(), "ReflectionFunction" | "ReflectionMethod")
        && ctx.module.class_infos.get(class_name).is_some_and(|info| {
            info.properties
                .iter()
                .any(|(property_name, _)| property_name == "__static_variables")
        })
    {
        emit_reflection_default_property_array_property_by_name(
            ctx,
            class_name,
            "__static_variables",
            &metadata.static_variables,
        )?;
    }
    emit_reflection_attrs_property(ctx, class_name, &metadata.attr_names, &metadata.attr_args)?;
    if is_reflection_class_owner || owner_class_name == "ReflectionEnum" {
        let rendered = reflection_class_to_string(ctx, metadata);
        emit_reflection_owner_dump_property(ctx, class_name, &rendered)?;
    }
    if is_reflection_class_owner || owner_class_name == "ReflectionEnum" {
        emit_reflection_owner_bool_property(ctx, class_name, "__is_final", metadata.is_final)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_abstract", metadata.is_abstract)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_interface", metadata.is_interface)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_trait", metadata.is_trait)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_enum", metadata.is_enum)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_readonly", metadata.is_readonly)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_anonymous", metadata.is_anonymous)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_instantiable", metadata.is_instantiable)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_cloneable", metadata.is_cloneable)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_iterable", metadata.is_iterable)?;
        let is_internal = metadata
            .reflected_name
            .as_deref()
            .is_some_and(reflection_class_like_is_internal);
        emit_reflection_owner_bool_property(ctx, class_name, "__is_internal", is_internal)?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__is_user_defined",
            metadata.reflected_name.is_some() && !is_internal,
        )?;
        emit_reflection_owner_int_property(ctx, class_name, "__modifiers", metadata.modifiers)?;
    }
    if matches!(
        owner_class_name.as_str(),
        "ReflectionMethod"
            | "ReflectionProperty"
            | "ReflectionClassConstant"
            | "ReflectionEnumUnitCase"
            | "ReflectionEnumBackedCase"
    ) {
        emit_reflection_declaring_class_property(
            ctx,
            class_name,
            metadata.parent_class_name.as_deref(),
        )?;
        if matches!(owner_class_name.as_str(), "ReflectionEnumUnitCase" | "ReflectionEnumBackedCase") {
            emit_reflection_enum_property(ctx, class_name, metadata.parent_class_name.as_deref())?;
        }
    }
    if matches!(owner_class_name.as_str(), "ReflectionFunction" | "ReflectionMethod") {
        // The `__string` slot backs `__toString()`. Both owners declared it and nothing ever
        // filled it, so `(string) $method` answered the empty string (#1080).
        let is_internal =
            reflection_function_or_method_is_internal(ctx, &owner_class_name, metadata);
        let reflected_name = metadata.reflected_name.as_deref().unwrap_or("");
        let tentative_return = owner_class_name == "ReflectionMethod"
            && is_internal
            && metadata.parent_class_name.as_deref().is_some_and(|class| {
                elephc_builtin_contract::reflection_methods::has_tentative_return(
                    class,
                    reflected_name,
                )
            });
        let dump_source = if owner_class_name == "ReflectionMethod" {
            metadata.parent_class_name.as_deref().and_then(|declaring| {
                let (file, start, end, _) =
                    reflection_method_source_metadata(ctx, declaring, reflected_name);
                file.map(|file| (file, start.unwrap_or(0), end.unwrap_or(0)))
            })
        } else {
            ctx.module
                .functions
                .iter()
                .find(|function| {
                    php_symbol_key(function.display_name()) == php_symbol_key(reflected_name)
                })
                .and_then(|function| function.declaration_span)
                .and_then(|span| {
                    ctx.module.source_paths.get(&span.source_id()).map(|file| {
                        (file.clone(), span.line, span.end_line)
                    })
                })
        };
        let dump_source = dump_source
            .as_ref()
            .map(|(file, start, end)| (file.as_str(), *start, *end));
        let rendered = if let Some(rendered) = metadata.rendered_to_string.clone() {
            rendered
        } else if owner_class_name == "ReflectionMethod" {
            reflection_method_to_string(
                reflected_name,
                metadata.parent_class_name.as_deref(),
                metadata.member_flags,
                metadata
                    .prototype_member
                    .as_deref()
                    .and_then(|prototype| prototype.declaring_class_name.as_deref()),
                None,
                None,
                is_internal,
                metadata.is_deprecated,
                metadata.returns_reference,
                &metadata.parameter_members,
                metadata.type_metadata.as_ref(),
                dump_source,
            )
        } else {
            reflection_function_to_string(
                reflected_name,
                is_internal,
                metadata.is_deprecated,
                metadata.returns_reference,
                &metadata.parameter_members,
                metadata.type_metadata.as_ref(),
                dump_source,
            )
        };
        let rendered = match metadata.doc_comment.as_deref() {
            Some(doc) => format!("{doc}\n{rendered}"),
            None => rendered,
        };
        emit_reflection_owner_dump_property(ctx, class_name, &rendered)?;
        emit_reflection_owner_bool_property(ctx, class_name, "__is_internal", is_internal)?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__is_user_defined",
            metadata.reflected_name.is_some() && !is_internal,
        )?;
        let has_closure_slot = ctx
            .module
            .class_infos
            .get(class_name)
            .is_some_and(|info| info.property_offsets.contains_key("__is_closure"));
        let has_anonymous_slot = ctx
            .module
            .class_infos
            .get(class_name)
            .is_some_and(|info| info.property_offsets.contains_key("__is_anonymous"));
        if has_closure_slot {
            emit_reflection_owner_bool_property(
                ctx,
                class_name,
                "__is_closure",
                metadata.is_closure,
            )?;
        }
        if has_anonymous_slot {
            emit_reflection_owner_bool_property(
                ctx,
                class_name,
                "__is_anonymous",
                metadata.is_anonymous,
            )?;
        }
        emit_reflection_parameter_array_property_by_name(
            ctx,
            class_name,
            "__parameters",
            &metadata.parameter_members,
        )?;
        emit_reflection_owner_int_property(
            ctx,
            class_name,
            "__required_parameter_count",
            metadata.required_parameter_count,
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__has_return_type",
            metadata.type_metadata.is_some() && !tentative_return,
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__has_tentative_return_type",
            tentative_return,
        )?;
        emit_reflection_owner_type_property(ctx, class_name, metadata.type_metadata.as_ref())?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__is_deprecated",
            metadata.is_deprecated,
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__is_generator",
            metadata.is_generator,
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__returns_reference",
            metadata.returns_reference,
        )?;
        if let Some(extension_name) = metadata.extension_name.as_deref() {
            emit_reflection_owner_string_property_by_name(
                ctx,
                class_name,
                "__extension_name",
                extension_name,
            )?;
        }
    }
    if matches!(
        owner_class_name.as_str(),
        "ReflectionClassConstant" | "ReflectionEnumUnitCase" | "ReflectionEnumBackedCase"
    ) {
        if let Some(value) = &metadata.constant_value {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            emit_reflection_constant_value_as_mixed(ctx, value);
            emit_reflection_owner_mixed_property_from_result(ctx, class_name, "__value")?;
        }
    }
    if owner_class_name == "ReflectionClassConstant" {
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__has_type",
            metadata.type_metadata.is_some(),
        )?;
        emit_reflection_owner_type_property(ctx, class_name, metadata.type_metadata.as_ref())?;
    }
    if owner_class_name == "ReflectionEnumBackedCase" {
        if let Some(value) = &metadata.backing_value {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            emit_reflection_constant_value_as_mixed(ctx, value);
            emit_reflection_owner_mixed_property_from_result(ctx, class_name, "__backing_value")?;
        }
    }
    if matches!(
        owner_class_name.as_str(),
        "ReflectionClassConstant" | "ReflectionEnumUnitCase" | "ReflectionEnumBackedCase"
    ) {
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__is_enum_case",
            metadata.is_enum_case,
        )?;
        emit_reflection_owner_int_property(ctx, class_name, "__modifiers", metadata.modifiers)?;
    }
    if owner_class_name == "ReflectionMethod" {
        emit_reflection_owner_int_property(ctx, class_name, "__modifiers", metadata.modifiers)?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__has_prototype",
            metadata.prototype_member.is_some(),
        )?;
        emit_reflection_method_prototype_property(ctx, metadata.prototype_member.as_deref())?;
    }
    if owner_class_name == "ReflectionProperty" {
        emit_reflection_owner_int_property(ctx, class_name, "__modifiers", metadata.modifiers)?;
        emit_reflection_owner_type_property(ctx, class_name, metadata.type_metadata.as_ref())?;
        emit_reflection_owner_type_property_by_name(
            ctx,
            class_name,
            "__settable_type",
            metadata.type_metadata.as_ref(),
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__has_default_value",
            metadata.property_default_value.is_some(),
        )?;
        emit_reflection_owner_default_value_property(
            ctx,
            class_name,
            metadata.property_default_value.as_ref(),
        )?;
        emit_reflection_owner_bool_property(
            ctx,
            class_name,
            "__has_hooks",
            !metadata.property_hook_members.is_empty(),
        )?;
        emit_reflection_property_hook_array_property_by_name(
            ctx,
            class_name,
            "__hooks",
            &metadata.property_hook_members,
        )?;
        let set_visibility = metadata
            .parent_class_name
            .as_deref()
            .and_then(|declaring| ctx.module.class_infos.get(declaring))
            .and_then(|info| {
                info.property_set_visibilities
                    .get(metadata.reflected_name.as_deref().unwrap_or(""))
            });
        let property_string = reflection_property_to_string(
            metadata.reflected_name.as_deref().unwrap_or(""),
            metadata.member_flags,
            metadata.type_metadata.as_ref(),
            metadata.property_default_value.as_ref(),
            set_visibility,
            &metadata.property_hook_members,
            true,
        );
        emit_reflection_owner_string_property_by_name(
            ctx,
            class_name,
            "__string",
            &property_string,
        )?;
    }
    if owner_class_name == "ReflectionParameter" {
        if let Some(parameter) = metadata.parameter_members.first() {
            emit_reflection_parameter_properties(ctx, parameter)?;
        }
    }
    emit_reflection_member_flag_properties(ctx, class_name, metadata.member_flags)?;
    Ok(())
}

/// Stores an integer immediate into a Reflection object's property slot.
pub(super) fn emit_reflection_int_property(
    ctx: &mut FunctionContext<'_>,
    value: i64,
    low_offset: usize,
    high_offset: usize,
) {
    let object_reg = abi::int_result_reg(ctx.emitter);
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, scratch, value);
    abi::emit_store_to_address(ctx.emitter, scratch, object_reg, low_offset);
    abi::emit_load_int_immediate(ctx.emitter, scratch, 0);
    abi::emit_store_to_address(ctx.emitter, scratch, object_reg, high_offset);
}

/// Stores namespace-aware name parts for a statically materialized class-like reflector.
pub(super) fn emit_reflection_class_name_parts(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    reflected_name: &str,
) -> Result<()> {
    let (namespace_name, short_name) = reflection_name_parts(reflected_name);
    emit_reflection_owner_string_property_by_name(ctx, class_name, "__short_name", short_name)?;
    emit_reflection_owner_string_property_by_name(
        ctx,
        class_name,
        "__namespace_name",
        namespace_name,
    )?;
    emit_reflection_owner_bool_property(
        ctx,
        class_name,
        "__in_namespace",
        !namespace_name.is_empty(),
    )?;
    Ok(())
}

/// Stores namespace-aware name parts for a statically materialized ReflectionFunction.
pub(super) fn emit_reflection_function_name_parts(
    ctx: &mut FunctionContext<'_>,
    reflected_name: &str,
) -> Result<()> {
    let (namespace_name, short_name) = reflection_name_parts(reflected_name);
    emit_reflection_owner_string_property_by_name(
        ctx,
        "ReflectionFunction",
        "__short_name",
        short_name,
    )?;
    emit_reflection_owner_string_property_by_name(
        ctx,
        "ReflectionFunction",
        "__namespace_name",
        namespace_name,
    )?;
    emit_reflection_owner_bool_property(
        ctx,
        "ReflectionFunction",
        "__in_namespace",
        !namespace_name.is_empty(),
    )?;
    Ok(())
}

/// Stores PHP's method reflection name parts for a statically materialized method.
pub(super) fn emit_reflection_method_name_parts(
    ctx: &mut FunctionContext<'_>,
    reflected_name: &str,
) -> Result<()> {
    emit_reflection_owner_string_property_by_name(
        ctx,
        "ReflectionMethod",
        "__short_name",
        reflected_name,
    )?;
    emit_reflection_owner_string_property_by_name(
        ctx,
        "ReflectionMethod",
        "__namespace_name",
        "",
    )?;
    emit_reflection_owner_bool_property(ctx, "ReflectionMethod", "__in_namespace", false)?;
    Ok(())
}

/// Splits a canonical PHP class-like name into namespace and short-name parts.
pub(super) fn reflection_name_parts(reflected_name: &str) -> (&str, &str) {
    match reflected_name.rfind('\\') {
        Some(separator) => (
            &reflected_name[..separator],
            &reflected_name[separator + 1..],
        ),
        None => ("", reflected_name),
    }
}
