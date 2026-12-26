//! Purpose:
//! Reflection member list targets, filters, and modifier computation.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Extracts a known ReflectionMethod from `ReflectionClass::getMethods()[N]`.
pub(super) fn reflection_method_class_get_methods_index_target(
    ctx: &LoweringContext<'_, '_>,
    object_expr: &Expr,
) -> Option<(String, String)> {
    let ExprKind::ArrayAccess { array, index } = &object_expr.kind else {
        return None;
    };
    let ExprKind::IntLiteral(raw_index) = &index.kind else {
        return None;
    };
    if *raw_index < 0 {
        return None;
    }
    let ExprKind::MethodCall {
        object,
        method,
        args,
    } = &array.kind
    else {
        return None;
    };
    if php_symbol_key(method) != "getmethods" {
        return None;
    }
    let filter = reflection_class_get_methods_filter_arg(ctx, args)?;
    let class_name = reflection_class_reflected_class(ctx, object)?;
    let method =
        reflection_class_method_name_at_index(ctx, &class_name, *raw_index as usize, filter)?;
    Some((class_name, method))
}

/// Returns the `ReflectionClass::getMethods()` method name at a known index.
pub(super) fn reflection_class_method_name_at_index(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    index: usize,
    filter: Option<i64>,
) -> Option<String> {
    reflection_class_method_names_for_filter(ctx, class_name, filter)?
        .into_iter()
        .nth(index)
}

/// Extracts a known ReflectionProperty from `ReflectionClass::getProperties()[N]`.
pub(super) fn reflection_property_class_get_properties_index_target(
    ctx: &LoweringContext<'_, '_>,
    object_expr: &Expr,
) -> Option<(String, String)> {
    let ExprKind::ArrayAccess { array, index } = &object_expr.kind else {
        return None;
    };
    let ExprKind::IntLiteral(raw_index) = &index.kind else {
        return None;
    };
    if *raw_index < 0 {
        return None;
    }
    let ExprKind::MethodCall {
        object,
        method,
        args,
    } = &array.kind
    else {
        return None;
    };
    if php_symbol_key(method) != "getproperties" {
        return None;
    }
    let filter = reflection_class_get_properties_filter_arg(ctx, args)?;
    let class_name = reflection_class_reflected_class(ctx, object)?;
    let property =
        reflection_class_property_name_at_index(ctx, &class_name, *raw_index as usize, filter)?;
    Some((class_name, property))
}

/// Returns the `ReflectionClass::getProperties()` property name at a known index.
pub(super) fn reflection_class_property_name_at_index(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    index: usize,
    filter: Option<i64>,
) -> Option<String> {
    reflection_class_property_names_for_filter(ctx, class_name, filter)?
        .into_iter()
        .nth(index)
}

/// Returns `ReflectionClass::getProperties()` names after applying a known filter.
pub(super) fn reflection_class_property_names_for_filter(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    filter: Option<i64>,
) -> Option<Vec<String>> {
    let class_info = ctx.classes.get(class_name.trim_start_matches('\\'))?;
    let contract = elephc_builtin_contract::lookup_class(class_name);
    Some(
        class_info
            .properties
            .iter()
            .chain(class_info.static_properties.iter())
            .map(|(name, _)| name)
            .filter(|name| {
                (!name.starts_with("__elephc_")
                    || !crate::uri_prelude::is_internal_uri_class(class_name))
                    && contract.is_none_or(|class| !class.property_is_hidden(name))
                    && !reflection_property_is_parent_private(class_info, class_name, name)
                    && reflection_property_matches_filter(class_info, name, filter)
            })
            .cloned()
            .collect(),
    )
}

/// Returns whether `name` is a private property that `class_name` only carries for its parent.
///
/// PHP keeps the storage slot in the child but does not list the property there.
fn reflection_property_is_parent_private(
    class_info: &crate::types::ClassInfo,
    class_name: &str,
    name: &str,
) -> bool {
    let (visibilities, declaring) = if class_info.property_visibilities.contains_key(name) {
        (&class_info.property_visibilities, &class_info.property_declaring_classes)
    } else {
        (
            &class_info.static_property_visibilities,
            &class_info.static_property_declaring_classes,
        )
    };
    visibilities.get(name) == Some(&Visibility::Private)
        && declaring.get(name).is_some_and(|owner| {
            php_symbol_key(owner) != php_symbol_key(class_name.trim_start_matches('\\'))
        })
}

/// Returns `ReflectionClass::getConstants()`/`getReflectionConstants()` names after filtering.
pub(super) fn reflection_class_constant_names_for_filter(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    filter: Option<i64>,
) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut current = class_name.trim_start_matches('\\');
    for _ in 0..=ctx.classes.len() {
        let info = ctx.classes.get(current)?;
        for name in &info.constant_order {
            if seen.insert(name.clone()) && reflection_constant_matches_filter(info, name, filter) {
                names.push(name.clone());
            }
        }
        let Some(parent) = info.parent.as_deref() else {
            break;
        };
        current = parent.trim_start_matches('\\');
    }
    Some(names)
}

/// Returns one class constant's value expression, searching inherited declarations.
pub(super) fn reflection_class_constant_value_for_name(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    constant_name: &str,
) -> Option<Expr> {
    let mut current = class_name.trim_start_matches('\\');
    for _ in 0..=ctx.classes.len() {
        let info = ctx.classes.get(current)?;
        if let Some(value) = info.constants.get(constant_name) {
            return Some(value.clone());
        }
        let Some(parent) = info.parent.as_deref() else {
            break;
        };
        current = parent.trim_start_matches('\\');
    }
    None
}

/// Returns whether a class constant's visibility matches a modifier filter.
fn reflection_constant_matches_filter(
    class_info: &crate::types::ClassInfo,
    name: &str,
    filter: Option<i64>,
) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    let modifiers = match class_info.constant_visibilities.get(name) {
        Some(crate::parser::ast::Visibility::Public) | None => 1,
        Some(crate::parser::ast::Visibility::Protected) => 2,
        Some(crate::parser::ast::Visibility::Private) => 4,
    };
    modifiers & filter != 0
}

/// Returns `ReflectionClass::getMethods()` names after applying a known filter.
pub(super) fn reflection_class_method_names_for_filter(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    filter: Option<i64>,
) -> Option<Vec<String>> {
    let class_info = ctx.classes.get(class_name.trim_start_matches('\\'))?;
    let contract = elephc_builtin_contract::lookup_class(class_name);
    // A reviewed internal surface reports php-src's declaration order, not the hash order the
    // synthetic prelude happens to use. GMP is the first class with such a contract.
    if let Some(visible) = contract.and_then(|class| class.php_visible_methods) {
        return Some(
            visible
                .iter()
                .filter(|name| {
                    let key = php_symbol_key(name);
                    class_info.methods.contains_key(&key)
                        || class_info.static_methods.contains_key(&key)
                })
                .filter(|name| reflection_method_matches_filter(class_info, name, filter))
                .map(|name| (*name).to_string())
                .collect(),
        );
    }
    let mut names = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // Zend's function-table order first (own methods, the parent's table, trait methods),
    // then anything the declarations did not cover.
    let ordered = crate::types::method_order::zend_method_table_order(
        class_name.trim_start_matches('\\'),
        ctx.classes,
        &|class| {
            crate::types::method_order::trait_imported_method_keys(
                class,
                ctx.declared_trait_methods,
                &|method: &crate::ir::TraitMethodInfo| method.span,
            )
        },
    );
    let ordered: Vec<String> = ordered
        .into_iter()
        .filter_map(|key| {
            class_info
                .methods
                .keys()
                .chain(class_info.static_methods.keys())
                .find(|name| php_symbol_key(name) == key)
                .cloned()
        })
        .collect();
    for name in ordered.iter().chain(
        class_info
            .methods
            .keys()
            .chain(class_info.static_methods.keys()),
    ) {
        // Compiler-owned helpers are not part of the PHP surface, and php-src's internal URI
        // classes hide their native destructor and clone handler from reflection.
        let uri_internal = crate::uri_prelude::is_internal_uri_class(class_name);
        if uri_internal
            && (name.starts_with("__elephc_")
                || matches!(php_symbol_key(name).as_str(), "__destruct" | "__clone"))
        {
            continue;
        }
        // Builtin implementation methods a subclass inherits stay hidden (mysqli's `__destruct`).
        let declaring = class_info
            .method_declaring_classes
            .get(name)
            .or_else(|| class_info.static_method_declaring_classes.get(name));
        if declaring.is_some_and(|owner| {
            elephc_builtin_contract::lookup_class(owner)
                .is_some_and(|class| !class.method_is_php_visible(name))
        }) {
            continue;
        }
        if seen.insert(php_symbol_key(name))
            && reflection_method_matches_filter(class_info, name, filter)
        {
            names.push(name.clone());
        }
    }
    Some(names)
}

/// Returns the optional `ReflectionClass::getProperties()` modifier filter.
pub(super) fn reflection_class_get_properties_filter_arg(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Option<i64>> {
    reflection_class_member_filter_arg(ctx, args, "ReflectionProperty")
}

/// Returns the optional `ReflectionClass::getConstants()` modifier filter.
pub(super) fn reflection_class_get_constants_filter_arg(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Option<i64>> {
    reflection_class_member_filter_arg(ctx, args, "ReflectionClassConstant")
}

/// Returns the optional `ReflectionClass::getMethods()` modifier filter.
pub(super) fn reflection_class_get_methods_filter_arg(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Option<i64>> {
    reflection_class_member_filter_arg(ctx, args, "ReflectionMethod")
}

/// Returns the optional ReflectionClass member-list modifier filter.
pub(super) fn reflection_class_member_filter_arg(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
    constant_class: &str,
) -> Option<Option<i64>> {
    let args = reflection_class_new_instance_args(args);
    if args.iter().any(is_spread_arg) {
        return None;
    }
    if !crate::types::call_args::has_named_args(&args) {
        return match args.as_slice() {
            [] => Some(None),
            [filter] => reflection_member_filter_value(ctx, filter, constant_class),
            _ => None,
        };
    }
    let (filter, _) = reflection_class_static_property_regular_args(&args, "filter", None)?;
    filter
        .as_ref()
        .map(|filter| reflection_member_filter_value(ctx, filter, constant_class))
        .unwrap_or(Some(None))
}

/// Returns a known integer modifier filter expression.
pub(super) fn reflection_member_filter_value(
    ctx: &LoweringContext<'_, '_>,
    expr: &Expr,
    constant_class: &str,
) -> Option<Option<i64>> {
    match &expr.kind {
        ExprKind::Null => Some(None),
        ExprKind::IntLiteral(value) => Some(Some(*value)),
        ExprKind::ScopedConstantAccess { receiver, name } => Some(Some(
            reflection_member_filter_constant(ctx, receiver, name, constant_class)?,
        )),
        _ => None,
    }
}

/// Resolves a `Reflection*::IS_*` class constant to its integer value.
pub(super) fn reflection_member_filter_constant(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    name: &str,
    constant_class: &str,
) -> Option<i64> {
    let class_name = static_receiver_class_name(ctx, receiver)?;
    if php_symbol_key(class_name.trim_start_matches('\\')) != php_symbol_key(constant_class) {
        return None;
    }
    let value = ctx.scoped_constant_value(&class_name, name)?;
    let ExprKind::IntLiteral(value) = value.kind else {
        return None;
    };
    Some(value)
}

/// Returns whether a method should be present for a modifier filter.
pub(super) fn reflection_method_matches_filter(
    class_info: &crate::types::ClassInfo,
    method: &str,
    filter: Option<i64>,
) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    reflection_method_filter_modifiers(class_info, method)
        .is_some_and(|modifiers| modifiers & filter != 0)
}

/// Returns whether a property should be present for a modifier filter.
pub(super) fn reflection_property_matches_filter(
    class_info: &crate::types::ClassInfo,
    property: &str,
    filter: Option<i64>,
) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    reflection_property_filter_modifiers(class_info, property)
        .is_some_and(|modifiers| modifiers & filter != 0)
}

/// Computes ReflectionMethod modifier bits for static filter resolution.
pub(super) fn reflection_method_filter_modifiers(
    class_info: &crate::types::ClassInfo,
    method: &str,
) -> Option<i64> {
    let method_key = php_symbol_key(method);
    if class_info.methods.contains_key(&method_key) {
        let visibility = class_info
            .method_visibilities
            .get(&method_key)
            .unwrap_or(&Visibility::Public);
        return Some(reflection_method_filter_modifier_bits(
            visibility,
            false,
            class_info.final_methods.contains(&method_key),
            !class_info.method_impl_classes.contains_key(&method_key),
        ));
    }
    if class_info.static_methods.contains_key(&method_key) {
        let visibility = class_info
            .static_method_visibilities
            .get(&method_key)
            .unwrap_or(&Visibility::Public);
        return Some(reflection_method_filter_modifier_bits(
            visibility,
            true,
            class_info.final_static_methods.contains(&method_key),
            !class_info
                .static_method_impl_classes
                .contains_key(&method_key),
        ));
    }
    None
}

/// Computes ReflectionProperty modifier bits for static filter resolution.
pub(super) fn reflection_property_filter_modifiers(
    class_info: &crate::types::ClassInfo,
    property: &str,
) -> Option<i64> {
    if class_info
        .properties
        .iter()
        .any(|(name, _)| name == property)
    {
        let visibility = class_info
            .property_visibilities
            .get(property)
            .unwrap_or(&Visibility::Public);
        return Some(reflection_property_filter_modifier_bits(
            visibility,
            false,
            class_info.final_properties.contains(property),
            class_info.abstract_properties.contains(property),
            class_info.readonly_properties.contains(property),
            reflection_property_filter_is_virtual(class_info, property),
            class_info.property_set_visibilities.get(property),
        ));
    }
    if class_info
        .static_properties
        .iter()
        .any(|(name, _)| name == property)
    {
        let visibility = class_info
            .static_property_visibilities
            .get(property)
            .unwrap_or(&Visibility::Public);
        return Some(reflection_property_filter_modifier_bits(
            visibility,
            true,
            class_info.final_static_properties.contains(property),
            false,
            false,
            false,
            None,
        ));
    }
    None
}

/// Builds the ReflectionMethod modifier bitmask for filter matching.
pub(super) fn reflection_method_filter_modifier_bits(
    visibility: &Visibility,
    is_static: bool,
    is_final: bool,
    is_abstract: bool,
) -> i64 {
    let mut modifiers = match visibility {
        Visibility::Public => 1,
        Visibility::Protected => 2,
        Visibility::Private => 4,
    };
    if is_static {
        modifiers |= 16;
    }
    if is_final {
        modifiers |= 32;
    }
    if is_abstract {
        modifiers |= 64;
    }
    modifiers
}

/// Reads backing-storage metadata instead of treating every hooked property as virtual.
pub(super) fn reflection_property_filter_is_virtual(
    class_info: &crate::types::ClassInfo,
    property: &str,
) -> bool {
    class_info.property_is_virtual(property)
}

/// Builds the ReflectionProperty modifier bitmask for filter matching.
pub(super) fn reflection_property_filter_modifier_bits(
    visibility: &Visibility,
    is_static: bool,
    is_final: bool,
    is_abstract: bool,
    is_readonly: bool,
    is_virtual: bool,
    set_visibility: Option<&Visibility>,
) -> i64 {
    let mut modifiers = match visibility {
        Visibility::Public => 1,
        Visibility::Protected => 2,
        Visibility::Private => 4,
    };
    if is_static {
        modifiers |= 16;
    }
    if is_final {
        modifiers |= 32;
    }
    if is_abstract {
        modifiers |= 64;
    }
    if is_readonly {
        modifiers |= 128;
    }
    if is_virtual {
        modifiers |= 512;
    }
    match set_visibility {
        Some(Visibility::Private) => modifiers |= 32 | 4096,
        Some(Visibility::Protected) => modifiers |= 2048,
        Some(Visibility::Public) => {}
        None => {
            if is_readonly && visibility == &Visibility::Public {
                modifiers |= 2048;
            }
        }
    }
    modifiers
}
