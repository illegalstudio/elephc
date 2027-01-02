//! Purpose:
//! Declaring-owner, prototype, visibility, and member flags.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::reflection`.
//!
//! Key details:
//! - Preserves compile-time metadata, target-aware object layout, and ownership.

use super::*;

/// Returns true when a property should be visible for `ReflectionClass::hasProperty()`.
pub(super) fn reflection_property_visible_from_class(
    info: &crate::types::ClassInfo,
    reflected_class: &str,
    property_name: &str,
    is_static: bool,
) -> bool {
    let visibility = if is_static {
        info.static_property_visibilities.get(property_name)
    } else {
        info.property_visibilities.get(property_name)
    };
    if visibility != Some(&Visibility::Private) {
        return true;
    }
    let declaring_class = if is_static {
        info.static_property_declaring_classes.get(property_name)
    } else {
        info.property_declaring_classes.get(property_name)
    };
    declaring_class
        .map(|declaring_class| php_symbol_key(declaring_class) == php_symbol_key(reflected_class))
        .unwrap_or(false)
}

/// Returns the class that declares one reflected instance or static method.
pub(super) fn reflection_method_declaring_class_name(
    ctx: &FunctionContext<'_>,
    info: &crate::types::ClassInfo,
    reflected_class_name: &str,
    method_key: &str,
) -> Option<String> {
    if let Some(base) = reflection_owner_base_class(ctx, reflected_class_name) {
        if let Some(owner) = builtin_reflection_declaring_owner(&base, method_key) {
            return Some(owner.to_string());
        }
    }
    info.method_declaring_classes
        .get(method_key)
        .or_else(|| info.static_method_declaring_classes.get(method_key))
        .cloned()
        .or_else(|| {
            reflection_class_has_method_kind(info, method_key, false)
                .then(|| reflected_class_name.to_string())
        })
        .or_else(|| {
            reflection_class_has_method_kind(info, method_key, true)
                .then(|| reflected_class_name.to_string())
        })
}

/// Returns php-src's declaring class for a method inherited between builtin reflectors.
///
/// The synthetic classes flatten inheritance and redeclare every method, so the physical
/// declaring owner is always the concrete class. PHP reports the abstract base for the shared
/// surface, and `ReflectionMethod::$class` / `getDeclaringClass()` must agree.
fn builtin_reflection_declaring_owner(base_class: &str, method_key: &str) -> Option<&'static str> {
    const FUNCTION_ABSTRACT_METHODS: &[&str] = &[
        "innamespace",
        "isclosure",
        "isdeprecated",
        "isinternal",
        "isuserdefined",
        "isgenerator",
        "isvariadic",
        "isstatic",
        "getclosurethis",
        "getclosurescopeclass",
        "getclosurecalledclass",
        "getclosureusedvariables",
        "getdoccomment",
        "getendline",
        "getextension",
        "getextensionname",
        "getfilename",
        "getname",
        "getnamespacename",
        "getnumberofparameters",
        "getnumberofrequiredparameters",
        "getparameters",
        "getshortname",
        "getstartline",
        "getstaticvariables",
        "returnsreference",
        "hasreturntype",
        "getreturntype",
        "hastentativereturntype",
        "gettentativereturntype",
        "getattributes",
    ];
    const REFLECTION_TYPE_METHODS: &[&str] = &["allowsnull", "__tostring"];
    match base_class {
        "ReflectionFunction" | "ReflectionMethod" => FUNCTION_ABSTRACT_METHODS
            .contains(&method_key)
            .then_some("ReflectionFunctionAbstract"),
        "ReflectionNamedType" | "ReflectionUnionType" | "ReflectionIntersectionType" => {
            REFLECTION_TYPE_METHODS
                .contains(&method_key)
                .then_some("ReflectionType")
        }
        "ReflectionObject" | "ReflectionEnum" => None,
        "ReflectionEnumUnitCase" => (!matches!(method_key, "__construct" | "getenum" | "getvalue"))
            .then_some("ReflectionClassConstant"),
        "ReflectionEnumBackedCase" => match method_key {
            "__construct" | "getbackingvalue" => None,
            "getvalue" => Some("ReflectionEnumUnitCase"),
            _ => Some("ReflectionClassConstant"),
        },
        _ => None,
    }
}

/// Returns a prototype method for a reflected generated/AOT class method, if PHP exposes one.
pub(super) fn reflection_class_method_prototype_member(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    info: &crate::types::ClassInfo,
    method_key: &str,
    flags: ReflectionMemberFlags,
) -> Result<Option<Box<ReflectionListedMember>>> {
    if let Some(base) = reflection_owner_base_class(ctx, class_name) {
        // The shared callable surface lives on `ReflectionFunctionAbstract`; inheriting it
        // is not an override/prototype of a parent declaration.
        if matches!(base.as_str(), "ReflectionFunction" | "ReflectionMethod")
            && builtin_reflection_declaring_owner(&base, method_key) == Some("ReflectionFunctionAbstract")
        {
            return Ok(None);
        }
    }
    if let Some(member) =
        reflection_interface_method_prototype_member(ctx, info, method_key, flags.is_static)?
    {
        return Ok(Some(Box::new(member)));
    }
    if !reflection_method_is_declared_on_class(info, class_name, method_key, flags.is_static) {
        // An inherited implementation keeps the parent's prototype, including interfaces
        // introduced after the method's original declaring class.
        let Some((parent, parent_info)) = reflection_parent_class_name(ctx, info)
            .as_deref().and_then(|parent| resolve_reflection_class(ctx, parent))
        else { return Ok(None); };
        return reflection_class_method_member(ctx, parent, parent_info, method_key)
            .map(|member| member.and_then(|member| member.prototype_member));
    }
    reflection_parent_method_prototype_member(ctx, info, method_key, flags.is_static)
        .map(|member| member.map(Box::new))
}

/// Returns whether a visible method entry is declared by the reflected class itself.
pub(super) fn reflection_method_is_declared_on_class(
    info: &crate::types::ClassInfo,
    class_name: &str,
    method_key: &str,
    is_static: bool,
) -> bool {
    let declaring_class = if is_static {
        info.static_method_declaring_classes.get(method_key)
    } else {
        info.method_declaring_classes.get(method_key)
    };
    declaring_class
        .map(|declaring_class| {
            php_symbol_key(declaring_class.trim_start_matches('\\'))
                == php_symbol_key(class_name.trim_start_matches('\\'))
        })
        .unwrap_or(false)
}

/// Finds the inherited root contract exposed by PHP's prototype API.
pub(super) fn reflection_parent_method_prototype_member(
    ctx: &FunctionContext<'_>,
    info: &crate::types::ClassInfo,
    method_key: &str,
    is_static: bool,
) -> Result<Option<ReflectionListedMember>> {
    let mut current = reflection_parent_class_name(ctx, info);
    let mut seen = std::collections::HashSet::new();
    while let Some(parent_name) = current {
        if !seen.insert(php_symbol_key(&parent_name)) {
            break;
        }
        let Some((resolved_parent_name, parent_info)) = resolve_reflection_class(ctx, &parent_name)
        else {
            break;
        };
        if reflection_class_has_method_kind(parent_info, method_key, is_static) {
            if let Some(member) =
                reflection_class_method_member(ctx, resolved_parent_name, parent_info, method_key)?
            {
                if !member.flags.is_private && member.flags.is_static == is_static {
                    if member.prototype_member.is_some() {
                        return Ok(member.prototype_member.map(|prototype| reflection_prototype_view(*prototype)));
                    }
                    if method_key.eq_ignore_ascii_case("__construct") && !member.flags.is_abstract {
                        return Ok(None);
                    }
                    return Ok(Some(reflection_prototype_view(member)));
                }
            }
        }
        current = reflection_parent_class_name(ctx, parent_info);
    }
    Ok(None)
}

/// Shows a prototype from its declaring scope instead of the intermediate lookup scope.
fn reflection_prototype_view(mut member: ReflectionListedMember) -> ReflectionListedMember {
    member.flags.is_inherited = false;
    member
}

/// Returns whether a class metadata entry has a method with the requested staticness.
pub(super) fn reflection_class_has_method_kind(
    info: &crate::types::ClassInfo,
    method_key: &str,
    is_static: bool,
) -> bool {
    if is_static {
        info.static_methods.contains_key(method_key)
    } else {
        info.methods.contains_key(method_key)
    }
}

/// Finds the last newly implemented interface method in PHP's direct-clause order.
pub(super) fn reflection_interface_method_prototype_member(
    ctx: &FunctionContext<'_>,
    info: &crate::types::ClassInfo,
    method_key: &str,
    is_static: bool,
) -> Result<Option<ReflectionListedMember>> {
    let parent_interfaces = reflection_parent_class_name(ctx, info)
        .as_deref().and_then(|parent| resolve_reflection_class(ctx, parent))
        .map(|(_, parent)| parent.interfaces.as_slice()).unwrap_or(&[]);
    for interface_name in info.declared_interfaces.iter().rev() {
        if parent_interfaces.iter().any(|parent| php_symbol_key(parent) == php_symbol_key(interface_name)) {
            continue;
        }
        let Some(interface_name) = resolve_reflection_interface(ctx, interface_name) else {
            continue;
        };
        let Some(interface_info) = ctx.module.interface_infos.get(interface_name) else {
            continue;
        };
        let has_method = if is_static {
            interface_info.static_methods.contains_key(method_key)
        } else {
            interface_info.methods.contains_key(method_key)
        };
        if !has_method {
            continue;
        }
        if let Some(member) =
            reflection_interface_method_member(ctx, interface_info, interface_name, method_key)?
        {
            if member.flags.is_static == is_static {
                return Ok(Some(reflection_prototype_view(member)));
            }
        }
    }
    Ok(None)
}

/// Returns the class that declares one reflected instance or static property.
pub(super) fn reflection_property_declaring_class_name(
    info: &crate::types::ClassInfo,
    property_name: &str,
) -> Option<String> {
    info.property_declaring_classes
        .get(property_name)
        .or_else(|| info.static_property_declaring_classes.get(property_name))
        .cloned()
}

/// Returns ReflectionMethod predicate flags for a method visible on one class.
pub(super) fn reflection_method_member_flags(
    info: &crate::types::ClassInfo,
    method_key: &str,
) -> Option<ReflectionMemberFlags> {
    if info.methods.contains_key(method_key) {
        let visibility = info
            .method_visibilities
            .get(method_key)
            .unwrap_or(&Visibility::Public);
        return Some(reflection_member_flags(
            false,
            visibility,
            info.final_methods.contains(method_key),
            !info.method_impl_classes.contains_key(method_key),
            false,
            false,
        ));
    }
    if info.static_methods.contains_key(method_key) {
        let visibility = info
            .static_method_visibilities
            .get(method_key)
            .unwrap_or(&Visibility::Public);
        return Some(reflection_member_flags(
            true,
            visibility,
            info.final_static_methods.contains(method_key),
            !info.static_method_impl_classes.contains_key(method_key),
            false,
            false,
        ));
    }
    None
}

/// Returns ReflectionProperty predicate flags for a property visible on one class.
pub(super) fn reflection_property_member_flags(
    info: &crate::types::ClassInfo,
    property_name: &str,
) -> Option<ReflectionMemberFlags> {
    if info
        .properties
        .iter()
        .any(|(name, _)| name == property_name)
    {
        let visibility = info
            .property_visibilities
            .get(property_name)
            .unwrap_or(&Visibility::Public);
        let mut flags = reflection_member_flags(
            false,
            visibility,
            info.final_properties.contains(property_name),
            info.abstract_properties.contains(property_name),
            info.readonly_properties.contains(property_name),
            info.promoted_properties.contains(property_name),
        );
        flags.is_virtual = reflection_property_is_virtual(info, property_name);
        return Some(flags);
    }
    if info
        .static_properties
        .iter()
        .any(|(name, _)| name == property_name)
    {
        let visibility = info
            .static_property_visibilities
            .get(property_name)
            .unwrap_or(&Visibility::Public);
        return Some(reflection_member_flags(
            true,
            visibility,
            info.final_static_properties.contains(property_name),
            false,
            false,
            false,
        ));
    }
    None
}

