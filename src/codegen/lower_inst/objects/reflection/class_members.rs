//! Purpose:
//! Visible methods, properties, constants, defaults, and enum members.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::reflection`.
//!
//! Key details:
//! - Preserves compile-time metadata, target-aware object layout, and ownership.

use super::*;

/// Returns class constant names in PHP declaration order, with a deterministic fallback for
/// compiler-generated metadata that predates an explicit order vector.
fn ordered_class_constant_names(info: &crate::types::ClassInfo) -> Vec<&String> {
    let mut names = Vec::with_capacity(info.constants.len());
    let mut seen = crate::fast_hash::FastSet::default();
    for name in &info.constant_order {
        if info.constants.contains_key(name) && seen.insert(name.as_str()) {
            names.push(name);
        }
    }
    let mut remaining = info
        .constants
        .keys()
        .filter(|name| !seen.contains(name.as_str()))
        .collect::<Vec<_>>();
    remaining.sort();
    names.extend(remaining);
    names
}

/// Returns PHP case-insensitive method names visible to `ReflectionClass::hasMethod()`.
pub(super) fn reflection_class_method_names(ctx: &FunctionContext<'_>, class_name: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    let visible = |info: &crate::types::ClassInfo, resolved_name: &str, method: &str, is_static: bool| {
        // Compiler-owned helpers are not part of the PHP surface, and php-src's internal URI
        // classes do not expose their native destructor to reflection either.
        let uri_internal = crate::uri_prelude::is_internal_uri_class(resolved_name);
        if uri_internal
            && (method.starts_with("__elephc_")
                || matches!(
                    crate::names::php_symbol_key(method).as_str(),
                    "__destruct" | "__clone"
                ))
        {
            return false;
        }
        // Inherited builtin implementation methods stay hidden in subclasses too.
        let declaring = if is_static {
            info.static_method_declaring_classes.get(method)
        } else {
            info.method_declaring_classes.get(method)
        }
        .map(String::as_str)
        .unwrap_or(resolved_name);
        [resolved_name, declaring].iter().all(|owner| {
            elephc_builtin_contract::lookup_class(owner)
                .is_none_or(|class| class.method_is_php_visible(method))
        })
    };
    // Zend's function-table order (`crate::types::method_order`), restricted to the
    // methods this class actually has and php exposes.
    if let Some((resolved_name, _)) = resolve_reflection_class(ctx, class_name) {
        let ordered = crate::types::method_order::zend_method_table_order(
            resolved_name,
            &ctx.module.class_infos,
            &|class| {
                crate::types::method_order::trait_imported_method_keys(
                    class,
                    &ctx.module.declared_trait_methods,
                    &|method: &crate::ir::TraitMethodInfo| method.span,
                )
            },
        );
        // A method is present when this class or an ancestor has it (a parent's
        // private methods are not in the child's tables, yet php reports them).
        let mut chain = Vec::new();
        let mut current = Some(resolved_name.to_string());
        while let Some(current_name) = current {
            let Some((level_name, level)) = resolve_reflection_class(ctx, &current_name) else {
                break;
            };
            chain.push((level_name, level));
            current = level.parent.clone();
            if current.as_deref() == Some(level_name) || chain.len() > 64 {
                break;
            }
        }
        let filtered: Vec<String> = ordered
            .into_iter()
            .filter(|key| {
                chain.iter().any(|(level_name, level)| {
                    let is_static = !level.methods.contains_key(key);
                    (level.methods.contains_key(key) || level.static_methods.contains_key(key))
                        && visible(level, level_name, key, is_static)
                })
            })
            .collect();
        push_unique_method_names(filtered.iter(), &mut names, &mut seen);
        // Anything the declarations did not cover keeps its table order after them,
        // level by level up the parent chain.
        for (level_name, level) in &chain {
            // A method no declaration carries (an enum's `cases`, `from`, `tryFrom`) keeps the
            // order php registers it in, which the schema records in `reflection_methods`.
            let registered = level.reflection_methods.iter().filter(|method| {
                let key = crate::names::php_symbol_key(method);
                let is_static = !level.methods.contains_key(&key);
                (level.methods.contains_key(&key) || level.static_methods.contains_key(&key))
                    && visible(level, level_name, &key, is_static)
            });
            push_unique_method_names(registered, &mut names, &mut seen);
            for (map, is_static) in [(&level.methods, false), (&level.static_methods, true)] {
                let mut rest: Vec<&String> = map
                    .keys()
                    .filter(|method| visible(level, level_name, method, is_static))
                    .collect();
                rest.sort();
                push_unique_method_names(rest.into_iter(), &mut names, &mut seen);
            }
        }
    }
    // A reviewed internal surface reports php-src's declaration order. GMP's synthetic
    // method tables are hash-ordered, so filter in the contract's list order instead.
    if let Some(visible) = elephc_builtin_contract::lookup_class(class_name)
        .and_then(|class| class.php_visible_methods)
    {
        let mut ordered = Vec::with_capacity(visible.len());
        for method in visible {
            let key = crate::names::php_symbol_key(method);
            if let Some(position) = names.iter().position(|name| crate::names::php_symbol_key(name) == key) {
                ordered.push(names.remove(position));
            }
        }
        return ordered;
    }
    names
}

/// Returns the PHP case-sensitive property names `ReflectionClass::hasProperty()` accepts and
/// `getProperties()` lists, in php's order (`ClassInfo::reflection_properties`).
pub(super) fn reflection_class_property_names(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    info: &crate::types::ClassInfo,
) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    if is_reflection_enum(ctx, class_name) {
        push_unique_property_name("name", &mut names, &mut seen);
    }
    for name in &info.reflection_properties {
        if (name.starts_with("__elephc_")
            && crate::uri_prelude::is_internal_uri_class(class_name))
            || elephc_builtin_contract::lookup_class(class_name)
                .is_some_and(|class| class.property_is_hidden(name))
        {
            continue;
        }
        push_unique_property_name(name, &mut names, &mut seen);
    }
    names
}

/// Sorts members into the position their name has in `order`; a name missing from it goes last.
///
/// The positions are indexed once, so ordering stays linear in the number of constants rather
/// than scanning the whole name list for every member.
fn sort_by_name_order<T>(members: &mut [T], order: &[String], name: impl Fn(&T) -> &String) {
    let positions: crate::fast_hash::FastMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(position, name)| (name.as_str(), position))
        .collect();
    members.sort_by_key(|member| positions.get(name(member).as_str()).copied().unwrap_or(usize::MAX));
}

/// Returns PHP case-sensitive class constant names visible to `ReflectionClass::hasConstant()`.
pub(super) fn reflection_class_constant_names(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    _info: &crate::types::ClassInfo,
) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    if let Some(enum_info) = ctx.module.enum_infos.get(class_name) {
        // A user enum records its cases in `constant_order`, interleaved with its constants in
        // declaration order; only an enum without that record lists its cases first.
        let ordered = resolve_reflection_class(ctx, class_name).is_some_and(|(_, info)| {
            enum_info.cases.iter().all(|case| info.constant_order.contains(&case.name))
        });
        if !ordered {
            for case in &enum_info.cases {
                push_unique_constant_name(&case.name, &mut names, &mut seen);
            }
        }
    }
    push_class_constant_names_in_php_order(ctx, class_name, &mut names, &mut seen, 0);
    names
}

/// Appends a class's constant names in the order PHP's constants table holds them.
///
/// Measured on PHP 8.5.10: the class's own constants in declaration order (trait constants after
/// them), then its parent's whole list, then each implemented interface's list, keeping the first
/// occurrence of a name. `ClassInfo::constants` is a map, so iterating it gave a different order
/// on every build.
fn push_class_constant_names_in_php_order(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    names: &mut Vec<String>,
    seen: &mut crate::fast_hash::FastSet<String>,
    depth: usize,
) {
    if depth > ctx.module.class_infos.len() {
        return;
    }
    let Some((resolved_name, info)) = resolve_reflection_class(ctx, class_name) else {
        return;
    };
    for constant in declared_then_remaining(&info.constant_order, info.constants.keys()) {
        // An ancestor's private constant is not the descendant's.
        if depth > 0
            && matches!(info.constant_visibilities.get(constant), Some(Visibility::Private))
        {
            continue;
        }
        push_unique_constant_name(constant, names, seen);
    }
    if let Some(parent) = info.parent.as_deref() {
        if parent != resolved_name {
            push_class_constant_names_in_php_order(ctx, parent, names, seen, depth + 1);
        }
    }
    for interface_name in &info.interfaces {
        for constant in reflection_interface_constant_names(ctx, interface_name) {
            push_unique_constant_name(&constant, names, seen);
        }
    }
}

/// Yields the names of `order` first, then any other key of the map in sorted order, so a
/// constant missing from the recorded order still appears, deterministically.
pub(super) fn declared_then_remaining<'a>(
    order: &'a [String],
    keys: impl Iterator<Item = &'a String>,
) -> Vec<&'a String> {
    let mut remaining: Vec<&String> = keys.filter(|key| !order.contains(key)).collect();
    remaining.sort();
    order.iter().chain(remaining).collect()
}

/// Returns materializable class constant values for `ReflectionClass::getConstants()`.
pub(super) fn reflection_class_constant_members(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    _info: &crate::types::ClassInfo,
) -> Result<Vec<ReflectionConstantMember>> {
    let mut members = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    if let Some(enum_info) = ctx.module.enum_infos.get(class_name) {
        for case in &enum_info.cases {
            push_unique_constant_member(
                &case.name,
                ReflectionConstantValue::EnumCase {
                    enum_name: class_name.to_string(),
                    case_name: case.name.clone(),
                },
                &mut members,
                &mut seen,
            );
        }
    }
    let mut current = Some(class_name.to_string());
    while let Some(current_name) = current {
        let Some((resolved_name, current_info)) = resolve_reflection_class(ctx, &current_name)
        else {
            break;
        };
        for constant_name in ordered_class_constant_names(current_info) {
            if seen.contains(constant_name) {
                continue;
            }
            // An ancestor's private constant is not the descendant's.
            if resolved_name != class_name
                && matches!(
                    current_info.constant_visibilities.get(constant_name),
                    Some(Visibility::Private)
                )
            {
                continue;
            }
            let value_expr = &current_info.constants[constant_name];
            // php evaluates a constant when it is read, so a class naming an extension's constant
            // (`RedisCaster` and `\Redis::FAILOVER_NONE`) loads without that extension. The world
            // of a closed build holds every such class: its value simply has no static form.
            let value = match super::names_constants::class_constant_value(
                ctx,
                resolved_name,
                Some(current_info),
                constant_name,
                value_expr,
            ) {
                Ok(value) => value,
                Err(_) if ctx.module.no_interpreter => continue,
                Err(error) => return Err(error),
            };
            push_unique_constant_member(constant_name, value, &mut members, &mut seen);
        }
        for interface_name in &current_info.interfaces {
            for member in reflection_interface_constant_members(ctx, interface_name)? {
                push_unique_constant_member(&member.name, member.value, &mut members, &mut seen);
            }
        }
        current = current_info.parent.clone();
        if current.as_deref() == Some(resolved_name) {
            break;
        }
    }
    // The values are gathered walking up the hierarchy; the ORDER is PHP's, which puts a
    // parent's constants before the class's interfaces, so sort by the name order.
    let order = reflection_class_constant_names(ctx, class_name, _info);
    sort_by_name_order(&mut members, &order, |member| &member.name);
    Ok(members)
}

/// Returns materializable property defaults for `ReflectionClass::getDefaultProperties()`.
pub(super) fn reflection_class_default_property_members(
    ctx: &FunctionContext<'_>,
    info: &crate::types::ClassInfo,
    property_names: &[String],
) -> Vec<ReflectionDefaultPropertyMember> {
    // php lists the static defaults first, then the instance ones, each in reflection order.
    let is_static = |name: &String| {
        info.static_properties
            .iter()
            .any(|(static_name, _)| static_name == name)
    };
    property_names
        .iter()
        .filter(|name| is_static(name))
        .chain(property_names.iter().filter(|name| !is_static(name)))
        .filter_map(|property_name| {
            reflection_property_default_value(ctx, info, property_name).map(|value| {
                ReflectionDefaultPropertyMember {
                    name: property_name.clone(),
                    value,
                }
            })
        })
        .collect()
}

/// Returns materializable interface constant values for ReflectionClass metadata.
pub(super) fn reflection_interface_constant_members(
    ctx: &FunctionContext<'_>,
    interface_name: &str,
) -> Result<Vec<ReflectionConstantMember>> {
    let mut members = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    collect_interface_constant_members(ctx, interface_name, &mut members, &mut seen)?;
    Ok(members)
}

/// Appends flattened interface constants while preserving their declaring interface.
pub(super) fn collect_interface_constant_members(
    ctx: &FunctionContext<'_>,
    interface_name: &str,
    members: &mut Vec<ReflectionConstantMember>,
    seen: &mut crate::fast_hash::FastSet<String>,
) -> Result<()> {
    let Some(interface_info) = ctx.module.interface_infos.get(interface_name) else {
        return Ok(());
    };
    for constant_name in declared_then_remaining(&interface_info.constant_order, interface_info.constants.keys()) {
        let value_expr = &interface_info.constants[constant_name];
        if seen.contains(constant_name) {
            continue;
        }
        let declaring_interface =
            interface_constant_declaring_interface(interface_info, interface_name, constant_name);
        let value = reflection_constant_value(ctx, declaring_interface, None, value_expr, 0)?;
        push_unique_constant_member(constant_name, value, members, seen);
    }
    Ok(())
}

/// Returns materializable direct trait constant values for ReflectionClass metadata.
pub(super) fn reflection_trait_constant_members(
    ctx: &FunctionContext<'_>,
    trait_name: &str,
) -> Result<Vec<ReflectionConstantMember>> {
    let mut members = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    if let Some(constants) = ctx.module.declared_trait_constants.get(trait_name) {
        for (constant_name, value_expr) in constants {
            if seen.contains(constant_name) {
                continue;
            }
            let value = reflection_constant_value(ctx, trait_name, None, value_expr, 0)?;
            push_unique_constant_member(constant_name, value, &mut members, &mut seen);
        }
    }
    // `declared_trait_constants` is a map; the trait's declaration order is the name list.
    let order = reflection_trait_constant_names(ctx, trait_name);
    sort_by_name_order(&mut members, &order, |member| &member.name);
    Ok(members)
}

/// Returns materializable constant-reflector objects for `ReflectionClass::getReflectionConstants()`.
pub(super) fn reflection_class_constant_reflection_members(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    _info: &crate::types::ClassInfo,
) -> Result<Vec<ReflectionListedMember>> {
    let mut members = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    if let Some(enum_info) = ctx.module.enum_infos.get(class_name) {
        for case in &enum_info.cases {
            push_unique_constant_reflection_member(
                &case.name,
                class_name,
                case.attribute_names.clone(),
                case.attribute_args.clone(),
                ReflectionConstantValue::EnumCase {
                    enum_name: class_name.to_string(),
                    case_name: case.name.clone(),
                },
                None,
                Visibility::Public,
                false,
                true,
                &mut members,
                &mut seen,
            );
        }
    }
    let mut current = Some(class_name.to_string());
    while let Some(current_name) = current {
        let Some((resolved_name, current_info)) = resolve_reflection_class(ctx, &current_name)
        else {
            break;
        };
        for constant_name in ordered_class_constant_names(current_info) {
            if seen.contains(constant_name) {
                continue;
            }
            // An ancestor's private constant is not the descendant's.
            if resolved_name != class_name
                && matches!(
                    current_info.constant_visibilities.get(constant_name),
                    Some(Visibility::Private)
                )
            {
                continue;
            }
            let value_expr = &current_info.constants[constant_name];
            // As in `reflection_class_constant_members`: no static form in a build without the interpreter.
            let value = match super::names_constants::class_constant_value(
                ctx,
                resolved_name,
                Some(current_info),
                constant_name,
                value_expr,
            ) {
                Ok(value) => value,
                Err(_) if ctx.module.no_interpreter => continue,
                Err(error) => return Err(error),
            };
            push_unique_constant_reflection_member(
                constant_name,
                resolved_name,
                current_info
                    .constant_attribute_names
                    .get(constant_name)
                    .cloned()
                    .unwrap_or_default(),
                current_info
                    .constant_attribute_args
                    .get(constant_name)
                    .cloned()
                    .unwrap_or_default(),
                value,
                current_info
                    .constant_types
                    .get(constant_name)
                    .and_then(reflection_declared_type_metadata),
                current_info
                    .constant_visibilities
                    .get(constant_name)
                    .cloned()
                    .unwrap_or(Visibility::Public),
                current_info.final_constants.contains(constant_name),
                false,
                &mut members,
                &mut seen,
            );
        }
        for interface_name in &current_info.interfaces {
            for member in reflection_interface_constant_reflection_members(ctx, interface_name)? {
                push_unique_listed_constant_member(member, &mut members, &mut seen);
            }
        }
        current = current_info.parent.clone();
        if current.as_deref() == Some(resolved_name) {
            break;
        }
    }
    // Same ordering as `reflection_class_constant_members`: PHP's, not the walk's.
    let order = reflection_class_constant_names(ctx, class_name, _info);
    sort_by_name_order(&mut members, &order, |member| &member.name);
    Ok(members)
}

/// Returns enum-case reflector members for `ReflectionEnum::getCases()`.
pub(super) fn reflection_enum_case_members(
    ctx: &FunctionContext<'_>,
    enum_name: &str,
) -> Vec<ReflectionListedMember> {
    let Some(enum_info) = ctx.module.enum_infos.get(enum_name) else {
        return Vec::new();
    };
    enum_info
        .cases
        .iter()
        .map(|case| ReflectionListedMember {
            name: case.name.clone(),
            declaring_class_name: Some(enum_name.to_string()),
            attr_names: case.attribute_names.clone(),
            attr_args: case.attribute_args.clone(),
            constant_value: Some(ReflectionConstantValue::EnumCase {
                enum_name: enum_name.to_string(),
                case_name: case.name.clone(),
            }),
            backing_value: reflection_enum_case_backing_value(case),
            is_enum_case: true,
            flags: reflection_member_flags(
                false,
                &Visibility::Public,
                false,
                false,
                false,
                false,
            ),
            modifiers: reflection_class_constant_modifiers(&Visibility::Public, false),
            type_metadata: None,
            default_value: None,
            property_hook_members: Vec::new(),
            required_parameter_count: 0,
            is_deprecated: false,
            is_generator: false,
        returns_reference: false,
            prototype_member: None,
            parameters: Vec::new(),
        })
        .collect()
}

/// Returns constant-reflector objects for interface constants.
pub(super) fn reflection_interface_constant_reflection_members(
    ctx: &FunctionContext<'_>,
    interface_name: &str,
) -> Result<Vec<ReflectionListedMember>> {
    let mut members = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    collect_interface_constant_reflection_members(ctx, interface_name, &mut members, &mut seen)?;
    Ok(members)
}

/// Appends flattened interface constant-reflector objects with declaring-interface metadata.
pub(super) fn collect_interface_constant_reflection_members(
    ctx: &FunctionContext<'_>,
    interface_name: &str,
    members: &mut Vec<ReflectionListedMember>,
    seen: &mut crate::fast_hash::FastSet<String>,
) -> Result<()> {
    let Some(interface_info) = ctx.module.interface_infos.get(interface_name) else {
        return Ok(());
    };
    for constant_name in declared_then_remaining(&interface_info.constant_order, interface_info.constants.keys()) {
        let value_expr = &interface_info.constants[constant_name];
        let declaring_interface =
            interface_constant_declaring_interface(interface_info, interface_name, constant_name);
        let is_final = ctx
            .module
            .interface_infos
            .get(declaring_interface)
            .is_some_and(|info| info.final_constants.contains(constant_name));
        let value = reflection_constant_value(ctx, declaring_interface, None, value_expr, 0)?;
        push_unique_constant_reflection_member(
            constant_name,
            declaring_interface,
            Vec::new(),
            Vec::new(),
            value,
            interface_info
                .constant_types
                .get(constant_name)
                .and_then(reflection_declared_type_metadata),
            Visibility::Public,
            is_final,
            false,
            members,
            seen,
        );
    }
    Ok(())
}

/// Returns constant-reflector objects for direct trait constants.
pub(super) fn reflection_trait_constant_reflection_members(
    ctx: &FunctionContext<'_>,
    trait_name: &str,
) -> Result<Vec<ReflectionListedMember>> {
    let mut members = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    let Some(constants) = ctx.module.declared_trait_constants.get(trait_name) else {
        return Ok(members);
    };
    let final_constants = ctx.module.declared_trait_final_constants.get(trait_name);
    for (constant_name, value_expr) in constants {
        let value = reflection_constant_value(ctx, trait_name, None, value_expr, 0)?;
        push_unique_constant_reflection_member(
            constant_name,
            trait_name,
            Vec::new(),
            Vec::new(),
            value,
            ctx.module
                .declared_trait_constant_types
                .get(trait_name)
                .and_then(|types| types.get(constant_name))
                .and_then(reflection_declared_type_metadata),
            ctx.module
                .declared_trait_constant_visibilities
                .get(trait_name)
                .and_then(|constants| constants.get(constant_name))
                .cloned()
                .unwrap_or(Visibility::Public),
            final_constants.is_some_and(|constants| constants.contains(constant_name)),
            false,
            &mut members,
            &mut seen,
        );
    }
    // `declared_trait_constants` is a map; the trait's declaration order is the name list.
    let order = reflection_trait_constant_names(ctx, trait_name);
    sort_by_name_order(&mut members, &order, |member| &member.name);
    Ok(members)
}

/// Appends one constant-reflector member if a constant with this name was not already visible.
pub(super) fn push_unique_constant_reflection_member(
    name: &str,
    declaring_class_name: &str,
    attr_names: Vec<String>,
    attr_args: Vec<Option<Vec<AttrArgEntry>>>,
    value: ReflectionConstantValue,
    type_metadata: Option<ReflectionParameterTypeMetadata>,
    visibility: Visibility,
    is_final: bool,
    is_enum_case: bool,
    members: &mut Vec<ReflectionListedMember>,
    seen: &mut crate::fast_hash::FastSet<String>,
) {
    if !seen.insert(name.to_string()) {
        return;
    }
    members.push(ReflectionListedMember {
        name: name.to_string(),
        declaring_class_name: Some(declaring_class_name.to_string()),
        attr_names,
        attr_args,
        constant_value: Some(value),
        backing_value: None,
        is_enum_case,
        flags: reflection_member_flags(false, &visibility, is_final, false, false, false),
        modifiers: reflection_class_constant_modifiers(&visibility, is_final),
        type_metadata,
        default_value: None,
        property_hook_members: Vec::new(),
        required_parameter_count: 0,
        is_deprecated: false,
        is_generator: false,
        returns_reference: false,
        prototype_member: None,
        parameters: Vec::new(),
    });
}

/// Appends a prebuilt constant-reflector member if its name was not already visible.
pub(super) fn push_unique_listed_constant_member(
    member: ReflectionListedMember,
    members: &mut Vec<ReflectionListedMember>,
    seen: &mut crate::fast_hash::FastSet<String>,
) {
    if seen.insert(member.name.clone()) {
        members.push(member);
    }
}
