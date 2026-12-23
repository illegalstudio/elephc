//! Purpose:
//! ArrayAccess interface and method-return metadata queries.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Resolves one native dimension adapter shared by every non-null arm of a receiver type.
pub(super) fn native_dimension_method_for_type(
    ctx: &LoweringContext<'_, '_>, ty: &PhpType,
    operation: elephc_builtin_contract::ObjectDimension,
) -> Option<&'static str> {
    match ty {
        PhpType::Object(class) => crate::types::builtin_classes::native_dimension_method(
            class, operation, ctx.classes),
        PhpType::Union(members) => {
            let mut shared = None;
            for member in members {
                if matches!(member, PhpType::Void | PhpType::Never) { continue; }
                let method = native_dimension_method_for_type(ctx, member, operation)?;
                if shared.is_some_and(|previous| previous != method) { return None; }
                shared = Some(method);
            }
            shared
        }
        _ => None,
    }
}

/// Returns true when every possible object arm satisfies PHP's `ArrayAccess` interface.
pub(crate) fn type_satisfies_array_access_for_ir(
    ctx: &LoweringContext<'_, '_>,
    ty: &PhpType,
) -> bool {
    match ty {
        PhpType::Object(class_name) => {
            object_name_supports_dimensions_for_ir(ctx, class_name)
        }
        PhpType::Union(members) => {
            let mut saw_object = false;
            for member in members {
                match member {
                    PhpType::Void | PhpType::Never => {}
                    other if type_satisfies_array_access_for_ir(ctx, other) => {
                        saw_object = true;
                    }
                    _ => return false,
                }
            }
            saw_object
        }
        _ => false,
    }
}

/// Returns true when every possible object arm reads a dimension in `BP_VAR_IS` mode through
/// php's standard handler, which asks `offsetExists` before `offsetGet`. Internal classes with
/// their own `read_dimension` (SimpleXML, ResourceBundle) answer silent reads themselves.
pub(crate) fn type_probes_offset_exists_for_ir(
    ctx: &LoweringContext<'_, '_>,
    ty: &PhpType,
) -> bool {
    match ty {
        PhpType::Object(class_name) => {
            !crate::types::builtin_classes::has_native_dimensions(class_name, ctx.classes)
                && !has_own_silent_read_dimension(ctx, class_name)
                && object_name_satisfies_interface_for_ir(ctx, class_name, "ArrayAccess")
        }
        PhpType::Union(members) => {
            let mut saw_object = false;
            for member in members {
                match member {
                    PhpType::Void | PhpType::Never => {}
                    other if type_probes_offset_exists_for_ir(ctx, other) => saw_object = true,
                    _ => return false,
                }
            }
            saw_object
        }
        _ => false,
    }
}

/// Returns true when only the runtime value can tell whether a silent read reaches a user
/// `ArrayAccess` object: a `mixed` receiver, or a union where only some arms are such objects.
pub(crate) fn type_probes_offset_exists_at_runtime(ctx: &LoweringContext<'_, '_>, ty: &PhpType) -> bool {
    match ty {
        PhpType::Mixed => true,
        PhpType::Union(members) => !type_probes_offset_exists_for_ir(ctx, ty)
            && members.iter().any(|member| {
                matches!(member, PhpType::Mixed) || type_probes_offset_exists_for_ir(ctx, member)
            }),
        _ => false,
    }
}

/// The internal `ArrayAccess` class with its own silent `read_dimension` handler.
pub(super) const OWN_SILENT_READ_CLASS: &str = "ResourceBundle";

/// Recognizes internal classes (and their subclasses) whose php `read_dimension` handler
/// ignores `BP_VAR_IS` and never consults `has_dimension`: `$bundle[$k] ?? $d` reads the
/// element directly, while `isset($bundle[$k])` throws.
pub(super) fn has_own_silent_read_dimension(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    let mut current = Some(name.trim_start_matches('\\'));
    for _ in 0..=ctx.classes.len() {
        let Some(name) = current else { return false; };
        let Some(info) = ctx.classes.get(name) else { return false; };
        if info.is_internal && php_symbol_key(name) == php_symbol_key(OWN_SILENT_READ_CLASS) {
            return true;
        }
        current = info.parent.as_deref();
    }
    false
}

/// Resolves array syntax independently of PHP-visible interface membership.
pub(super) fn object_name_supports_dimensions_for_ir(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    crate::types::builtin_classes::has_native_dimensions(name, ctx.classes)
        || object_name_satisfies_interface_for_ir(ctx, name, "ArrayAccess")
}

/// Returns true when a class or interface name satisfies the requested interface.
pub(super) fn object_name_satisfies_interface_for_ir(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    interface_name: &str,
) -> bool {
    let normalized = class_name.trim_start_matches('\\');
    if php_symbol_key(normalized) == php_symbol_key(interface_name.trim_start_matches('\\')) {
        return true;
    }
    if ctx.interfaces.contains_key(normalized) {
        return interface_extends_interface_for_ir(ctx, normalized, interface_name);
    }
    class_implements_interface_for_ir(ctx, normalized, interface_name)
}

/// Returns whether a lowered class implements an interface, following parents.
pub(super) fn class_implements_interface_for_ir(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    interface_name: &str,
) -> bool {
    let interface_key = php_symbol_key(interface_name.trim_start_matches('\\'));
    let mut current = Some(class_name.trim_start_matches('\\'));
    while let Some(candidate) = current {
        let Some(info) = ctx.classes.get(candidate) else {
            return false;
        };
        if info
            .interfaces
            .iter()
            .any(|interface| {
                let interface = interface.trim_start_matches('\\');
                php_symbol_key(interface) == interface_key
                    || interface_extends_interface_for_ir(ctx, interface, interface_name)
            })
        {
            return true;
        }
        current = info.parent.as_deref();
    }
    false
}

/// Returns true when an interface extends the requested ancestor interface.
pub(super) fn interface_extends_interface_for_ir(
    ctx: &LoweringContext<'_, '_>,
    interface_name: &str,
    ancestor_name: &str,
) -> bool {
    if php_symbol_key(interface_name.trim_start_matches('\\'))
        == php_symbol_key(ancestor_name.trim_start_matches('\\'))
    {
        return true;
    }
    let Some(info) = ctx.interfaces.get(interface_name.trim_start_matches('\\')) else {
        return false;
    };
    info.parents.iter().any(|parent| {
        let parent = parent.trim_start_matches('\\');
        php_symbol_key(parent) == php_symbol_key(ancestor_name.trim_start_matches('\\'))
            || interface_extends_interface_for_ir(ctx, parent, ancestor_name)
    })
}

/// Returns a method return type from class metadata, following parent classes.
pub(super) fn class_method_return_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    method_key: &str,
) -> Option<PhpType> {
    let mut current = Some(class_name.trim_start_matches('\\'));
    while let Some(candidate) = current {
        let info = ctx.classes.get(candidate)?;
        if let Some(sig) = info.methods.get(method_key) {
            return Some(sig.return_type.clone());
        }
        current = info.parent.as_deref();
    }
    None
}

/// Returns a method return type from interface metadata, following interface parents.
pub(super) fn interface_method_return_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    interface_name: &str,
    method_key: &str,
) -> Option<PhpType> {
    let mut visited = std::collections::HashSet::new();
    let mut queue = vec![interface_name.trim_start_matches('\\').to_string()];
    while let Some(name) = queue.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        let Some(info) = ctx.interfaces.get(&name) else {
            continue;
        };
        if let Some(sig) = info.methods.get(method_key) {
            return Some(sig.return_type.clone());
        }
        queue.extend(info.parents.iter().cloned());
    }
    None
}

