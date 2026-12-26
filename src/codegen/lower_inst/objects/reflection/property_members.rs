//! Purpose:
//! ReflectionProperty members, hooks, defaults, and string formatting.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::reflection`.
//!
//! Key details:
//! - Preserves compile-time metadata, target-aware object layout, and ownership.

use super::*;

/// Builds ReflectionProperty array entries for the properties visible on one class.
pub(super) fn reflection_class_property_members(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    info: &crate::types::ClassInfo,
    property_names: &[String],
) -> Vec<ReflectionListedMember> {
    property_names
        .iter()
        .filter_map(|property_name| {
            reflection_class_property_member(ctx, class_name, info, property_name)
        })
        .collect()
}

/// Builds one ReflectionProperty array entry from class or enum metadata.
pub(super) fn reflection_class_property_member(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    info: &crate::types::ClassInfo,
    property_name: &str,
) -> Option<ReflectionListedMember> {
    let flags = reflection_property_member_flags(info, property_name).or_else(|| {
        (is_reflection_enum(ctx, class_name) && property_name == "name").then_some(
            reflection_member_flags(false, &Visibility::Public, false, false, true, false),
        )
    })?;
    let type_metadata = reflection_property_type_metadata(info, property_name);
    let default_value = reflection_property_default_value(ctx, info, property_name);
    let declaring_class_name = reflection_property_declaring_class_name(info, property_name)
        .or_else(|| {
            (is_reflection_enum(ctx, class_name) && property_name == "name")
                .then(|| class_name.to_string())
        });
    let property_hook_members = reflection_property_hook_members(
        info,
        property_name,
        declaring_class_name.as_deref(),
        flags,
        type_metadata.as_ref(),
    );
    Some(ReflectionListedMember {
        name: property_name.to_string(),
        declaring_class_name,
        attr_names: info
            .property_attribute_names
            .get(property_name)
            .cloned()
            .unwrap_or_default(),
        attr_args: info
            .property_attribute_args
            .get(property_name)
            .cloned()
            .unwrap_or_default(),
        constant_value: None,
        backing_value: None,
        is_enum_case: false,
        flags,
        modifiers: reflection_property_modifiers_for_info(info, property_name)
            .unwrap_or_else(|| reflection_property_modifiers_from_flags(flags)),
        type_metadata,
        default_value,
        property_hook_members,
        required_parameter_count: 0,
        is_deprecated: false,
        is_generator: false,
        returns_reference: false,
        prototype_member: None,
        parameters: Vec::new(),
    })
}

/// Returns reflection type metadata for one typed property visible on a class.
pub(super) fn reflection_property_type_metadata(
    info: &crate::types::ClassInfo,
    property_name: &str,
) -> Option<ReflectionParameterTypeMetadata> {
    if info.visible_property_is_declared(property_name) {
        let (_, (_, property_type)) = info.visible_property(property_name)?;
        return reflection_parameter_type_metadata(None, property_type);
    }
    if !info.declared_static_properties.contains(property_name) {
        return None;
    }
    let (_, property_type) = info
        .static_properties
        .iter()
        .find(|(name, _)| name == property_name)?;
    reflection_parameter_type_metadata(None, property_type)
}

/// Builds concrete or abstract property-hook ReflectionMethod metadata for one property.
pub(super) fn reflection_property_hook_members(
    info: &crate::types::ClassInfo,
    property_name: &str,
    declaring_class_name: Option<&str>,
    property_flags: ReflectionMemberFlags,
    property_type_metadata: Option<&ReflectionParameterTypeMetadata>,
) -> Vec<(String, ReflectionListedMember)> {
    let mut members = Vec::new();
    let declaring_class_name = declaring_class_name.map(str::to_string).or_else(|| {
        info.abstract_property_hooks
            .get(property_name)
            .map(|contract| contract.declaring_type.clone())
    });
    let has_concrete_get = info
        .methods
        .contains_key(&php_symbol_key(&property_hook_get_method(property_name)));
    let has_concrete_set = info
        .methods
        .contains_key(&php_symbol_key(&property_hook_set_method(property_name)));
    let contract = info.abstract_property_hooks.get(property_name);
    if has_concrete_get || contract.and_then(|contract| contract.get_type.as_ref()).is_some() {
        let return_type = contract
            .and_then(|contract| contract.get_type.as_ref())
            .and_then(|ty| reflection_parameter_type_metadata(None, ty))
            .or_else(|| property_type_metadata.cloned());
        // `&get` is the only hook PHP lets return by reference, declared on a concrete body
        // or on an abstract contract.
        let get_by_ref = if has_concrete_get {
            info.property_hooks
                .get(property_name)
                .is_some_and(|hooks| hooks.get_by_ref)
        } else {
            contract.is_some_and(|contract| contract.get_by_ref)
        };
        members.push((
            String::from("get"),
            reflection_property_hook_method_member(
                property_name,
                "get",
                declaring_class_name.clone(),
                property_flags,
                !has_concrete_get,
                get_by_ref,
                return_type,
                None,
                info.method_attribute_names
                    .get(&php_symbol_key(&property_hook_get_method(property_name)))
                    .cloned()
                    .unwrap_or_default(),
                info.method_attribute_args
                    .get(&php_symbol_key(&property_hook_get_method(property_name)))
                    .cloned()
                    .unwrap_or_default(),
            ),
        ));
    }
    if has_concrete_set || contract.and_then(|contract| contract.set_type.as_ref()).is_some() {
        let parameter_type = contract
            .and_then(|contract| contract.set_type.as_ref())
            .and_then(|ty| reflection_parameter_type_metadata(None, ty))
            .or_else(|| property_type_metadata.cloned());
        members.push((
            String::from("set"),
            reflection_property_hook_method_member(
                property_name,
                "set",
                if has_concrete_set { declaring_class_name } else {
                    contract.map(|contract| contract.declaring_type.clone()).or(declaring_class_name)
                },
                property_flags,
                !has_concrete_set,
                false,
                Some(ReflectionParameterTypeMetadata::Named(
                    reflection_builtin_named_type("void", false),
                )),
                parameter_type,
                info.method_attribute_names
                    .get(&php_symbol_key(&property_hook_set_method(property_name)))
                    .cloned()
                    .unwrap_or_default(),
                info.method_attribute_args
                    .get(&php_symbol_key(&property_hook_set_method(property_name)))
                    .cloned()
                    .unwrap_or_default(),
            ),
        ));
    }
    members
}

/// Builds one ReflectionMethod metadata record for a property hook. `returns_reference` is the
/// hook's `&get` declaration, which `ReflectionMethod::returnsReference()` reports.
#[allow(clippy::too_many_arguments)]
pub(super) fn reflection_property_hook_method_member(
    property_name: &str,
    hook_name: &str,
    declaring_class_name: Option<String>,
    property_flags: ReflectionMemberFlags,
    is_abstract: bool,
    returns_reference: bool,
    return_type: Option<ReflectionParameterTypeMetadata>,
    parameter_type: Option<ReflectionParameterTypeMetadata>,
    attr_names: Vec<String>,
    attr_args: Vec<Option<Vec<crate::types::AttrArgEntry>>>,
) -> ReflectionListedMember {
    let visibility = reflection_visibility_from_member_flags(property_flags);
    let flags = reflection_member_flags(false, &visibility, false, is_abstract, false, false);
    let name = format!("${property_name}::{hook_name}");
    let required_parameter_count = i64::from(hook_name == "set");
    let declaring_function = ReflectionDeclaringFunctionMember::Method {
        name: name.clone(),
        declaring_class_name: declaring_class_name.clone(),
        attr_names: attr_names.clone(),
        attr_args: attr_args.clone(),
        flags,
        required_parameter_count,
        type_metadata: return_type.clone(),
        is_deprecated: false,
        is_generator: false,
        returns_reference,
    };
    let parameters = if hook_name == "set" {
        vec![reflection_property_hook_parameter_member(
            declaring_class_name.clone(),
            declaring_function.clone(),
            parameter_type,
        )]
    } else {
        Vec::new()
    };
    ReflectionListedMember {
        name,
        declaring_class_name,
        attr_names,
        attr_args,
        constant_value: None,
        backing_value: None,
        is_enum_case: false,
        flags,
        modifiers: reflection_method_modifiers_from_flags(flags),
        type_metadata: return_type,
        default_value: None,
        property_hook_members: Vec::new(),
        required_parameter_count,
        is_deprecated: false,
        is_generator: false,
        returns_reference,
        prototype_member: None,
        parameters,
    }
}

/// Builds the synthetic `value` parameter exposed by set-hook ReflectionMethod objects.
pub(super) fn reflection_property_hook_parameter_member(
    declaring_class_name: Option<String>,
    declaring_function: ReflectionDeclaringFunctionMember,
    type_metadata: Option<ReflectionParameterTypeMetadata>,
) -> ReflectionParameterMember {
    let has_type = type_metadata.is_some();
    let allows_null = type_metadata.as_ref().is_some_and(reflection_type_allows_null);
    let is_array_type = reflection_parameter_has_named_type(type_metadata.as_ref(), "array");
    let is_callable_type = reflection_parameter_has_named_type(type_metadata.as_ref(), "callable");
    ReflectionParameterMember {
        name: String::from("value"),
        declaring_class_name,
        declaring_function: Some(declaring_function),
        attr_names: Vec::new(),
        attr_args: Vec::new(),
        position: 0,
        is_optional: false,
        is_variadic: false,
        is_passed_by_reference: false,
        is_promoted: false,
        has_type,
        allows_null,
        is_array_type,
        is_callable_type,
        type_metadata,
        default_value: None,
        default_value_constant_name: None,
        default_value_export: None,
    }
}

/// Returns supported default metadata for one reflected property.
pub(super) fn reflection_property_default_value(
    ctx: &FunctionContext<'_>,
    info: &crate::types::ClassInfo,
    property_name: &str,
) -> Option<ReflectionParameterDefaultValue> {
    if let Some((index, (name, ty))) = info.visible_property(property_name) {
        return reflection_property_slot_default_value(
            ctx, reflection_property_declaring_class_name(info, property_name).as_deref(),
            info.property_slot_is_declared(index, name),
            info.defaults.get(index).and_then(Option::as_ref),
            ty,
        );
    }
    info.static_properties
        .iter()
        .position(|(name, _)| name == property_name)
        .and_then(|index| {
            reflection_property_slot_default_value(
                ctx, reflection_property_declaring_class_name(info, property_name).as_deref(),
                info.declared_static_properties.contains(property_name),
                info.static_defaults.get(index).and_then(Option::as_ref),
                &info.static_properties[index].1,
            )
        })
}

/// Converts one physical property slot default into PHP Reflection metadata.
pub(super) fn reflection_property_slot_default_value(
    ctx: &FunctionContext<'_>,
    declaring_class: Option<&str>,
    is_declared: bool,
    default: Option<&Expr>,
    php_type: &PhpType,
) -> Option<ReflectionParameterDefaultValue> {
    match default {
        Some(default) => reflection_deferred_default_value(default)
            .or_else(|| crate::types::deferred_defaults::unconditional_error_message(default)
                .map(|message| ReflectionParameterDefaultValue::DeferredError(message.to_string())))
            .or_else(|| reflection_folded_property_default(ctx, declaring_class, default))
            .or_else(|| reflection_literal_parameter_default_value(default)),
        None if !is_declared => Some(ReflectionParameterDefaultValue::Null),
        None => None,
    }
    .map(|value| coerce_reflection_property_default(value, php_type))
}

/// Applies a float slot's integer coercion, including beneath retained enum reads.
fn coerce_reflection_property_default(
    value: ReflectionParameterDefaultValue, php_type: &PhpType,
) -> ReflectionParameterDefaultValue {
    match value {
        ReflectionParameterDefaultValue::Int(value) if php_type.coerces_integer_to_float() => {
            ReflectionParameterDefaultValue::Float(value as f64)
        }
        ReflectionParameterDefaultValue::Evaluated { value, enum_cases } => {
            ReflectionParameterDefaultValue::Evaluated {
                value: Box::new(coerce_reflection_property_default(*value, php_type)), enum_cases,
            }
        }
        value => value,
    }
}

/// Formats retained generated property metadata for `ReflectionProperty::__toString()`.
pub(super) fn reflection_property_to_string(
    property_name: &str,
    flags: ReflectionMemberFlags,
    type_metadata: Option<&ReflectionParameterTypeMetadata>,
    default_value: Option<&ReflectionParameterDefaultValue>,
    set_visibility: Option<&Visibility>,
    hook_members: &[(String, ReflectionListedMember)],
    show_default: bool,
) -> String {
    let mut parts = Vec::new();
    if flags.is_abstract {
        parts.push(String::from("abstract"));
    }
    if flags.is_final {
        parts.push(String::from("final"));
    }
    parts.push(reflection_property_visibility_label(flags).to_string());
    if let Some(visibility) = set_visibility {
        match visibility {
            Visibility::Protected => parts.push("protected(set)".to_string()),
            Visibility::Private => parts.push("private(set)".to_string()),
            Visibility::Public => {}
        }
    }
    if flags.is_static {
        parts.push(String::from("static"));
    }
    if flags.is_virtual {
        parts.push(String::from("virtual"));
    }
    if flags.is_readonly {
        parts.push(String::from("readonly"));
    }
    if let Some(type_name) = type_metadata.map(reflection_type_metadata_to_string) {
        parts.push(type_name);
    }
    parts.push(format!("${property_name}"));

    let default = if flags.is_virtual || !show_default {
        String::new()
    } else {
        match default_value.and_then(reflection_default_value_to_string) {
            Some(value) => format!(" = {value}"),
            None if type_metadata.is_none() => " = NULL".to_string(),
            None => String::new(),
        }
    };
    let hooks = if hook_members.is_empty() {
        String::new()
    } else {
        let rendered = hook_members
            .iter()
            .map(|(name, member)| {
                if member.flags.is_final {
                    format!("final {name};")
                } else {
                    format!("{name};")
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        format!(" {{ {rendered} }}")
    };
    format!("Property [ {}{}{} ]\n", parts.join(" "), default, hooks)
}

/// Returns PHP's lowercase visibility label for one reflected property.
pub(super) fn reflection_property_visibility_label(flags: ReflectionMemberFlags) -> &'static str {
    if flags.is_private {
        "private"
    } else if flags.is_protected {
        "protected"
    } else {
        "public"
    }
}

/// Formats retained ReflectionType metadata for property string output.
pub(super) fn reflection_type_metadata_to_string(type_metadata: &ReflectionParameterTypeMetadata) -> String {
    match type_metadata {
        ReflectionParameterTypeMetadata::Named(named) => {
            elephc_builtin_contract::reflection_format::named_type(&named.name, named.allows_null)
        }
        ReflectionParameterTypeMetadata::Union(union) => {
            elephc_builtin_contract::reflection_format::union(
                union.types.iter().map(|ty| ty.name.clone()).collect(), union.allows_null,
            )
        }
        ReflectionParameterTypeMetadata::Intersection(intersection) => intersection
            .types
            .iter()
            .map(|type_metadata| type_metadata.name.clone())
            .collect::<Vec<_>>()
            .join("&"),
    }
}

/// Formats retained scalar defaults for property string output.
pub(super) fn reflection_default_value_to_string(
    default: &ReflectionParameterDefaultValue,
) -> Option<String> {
    match default {
        ReflectionParameterDefaultValue::EnumCase(_) => Some(reflection_dump_default_value(default)),
        ReflectionParameterDefaultValue::Evaluated { value, .. } => reflection_default_value_to_string(value),
        ReflectionParameterDefaultValue::Int(value) => Some(value.to_string()),
        ReflectionParameterDefaultValue::Bool(value) => Some(value.to_string()),
        ReflectionParameterDefaultValue::Float(value) => Some(value.to_string()),
        ReflectionParameterDefaultValue::Str(value) => Some(elephc_builtin_contract::reflection_format::string(
            &elephc_builtin_contract::string_literal::literal_bytes(value),
        )),
        ReflectionParameterDefaultValue::Null => Some(String::from("NULL")),
        ReflectionParameterDefaultValue::Object { .. }
        | ReflectionParameterDefaultValue::DeferredError(_)
        | ReflectionParameterDefaultValue::EirHelper(_)
        | ReflectionParameterDefaultValue::Array(_)
        | ReflectionParameterDefaultValue::AssocArray(_) => None,
    }
}
