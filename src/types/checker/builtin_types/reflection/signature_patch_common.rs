//! Purpose:
//! Applies common and final checked-signature overrides for synthetic Reflection classes.
//!
//! Called from:
//! - patch_builtin_reflection_signatures() through the Reflection checker facade.
//!
//! Key details:
//! - Shared return types are patched before class-specific contracts, matching initialization order.

use super::*;
use crate::types::FunctionSig;

/// Patches the ReflectionAttribute property and method contracts.
pub(super) fn patch_reflection_attribute(checker: &mut Checker) {
    if let Some(class_info) = checker.classes.get_mut("ReflectionAttribute") {
        for (name, ty) in &mut class_info.properties {
            if name == "__args" {
                *ty = reflection_attribute_args_type();
            }
        }
        if let Some(sig) = class_info.methods.get_mut("__construct") {
            sig.return_type = PhpType::Void;
        }
        if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getName")) {
            sig.return_type = PhpType::Str;
        }
        if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getArguments")) {
            sig.return_type = reflection_attribute_args_type();
        }
        if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("newInstance")) {
            sig.return_type = PhpType::Mixed;
        }
        if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getTarget")) {
            sig.return_type = PhpType::Int;
        }
        if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("isRepeated")) {
            sig.return_type = PhpType::Bool;
        }
    }
}

/// Applies PHP 8.5 constructor parameter types to synthesized reflection owners.
fn patch_reflection_constructor_params(class_name: &str, sig: &mut FunctionSig) {
    let object_or_string = || {
        (
            PhpType::Union(vec![PhpType::Object(String::new()), PhpType::Str]),
            TypeExpr::Union(vec![object_type(), TypeExpr::Str]),
        )
    };
    let string = || (PhpType::Str, TypeExpr::Str);
    let nullable_string = || {
        (
            PhpType::Union(vec![PhpType::Str, PhpType::Void]),
            TypeExpr::Nullable(Box::new(TypeExpr::Str)),
        )
    };
    let string_or_int = || {
        (
            PhpType::Union(vec![PhpType::Str, PhpType::Int]),
            TypeExpr::Union(vec![TypeExpr::Str, TypeExpr::Int]),
        )
    };
    let params: Vec<(&str, Option<(PhpType, TypeExpr)>, Option<Expr>)> = match class_name {
        "ReflectionProperty" => vec![
            ("class", Some(object_or_string()), None),
            ("property", Some(string()), None),
        ],
        "ReflectionMethod" => vec![
            ("objectOrMethod", Some(object_or_string()), None),
            ("method", Some(nullable_string()), null_expr()),
        ],
        "ReflectionClass" | "ReflectionEnum" => {
            vec![("objectOrClass", Some(object_or_string()), None)]
        }
        "ReflectionObject" => vec![("object", Some((PhpType::Object(String::new()), object_type())), None)],
        "ReflectionFunction" => vec![(
            "function",
            Some((
                PhpType::Union(vec![PhpType::Object("Closure".to_string()), PhpType::Str]),
                TypeExpr::Union(vec![
                    TypeExpr::Named(Name::unqualified("Closure")),
                    TypeExpr::Str,
                ]),
            )),
            None,
        )],
        "ReflectionParameter" => vec![
            ("function", None, None),
            ("param", Some(string_or_int()), None),
        ],
        "ReflectionClassConstant" | "ReflectionEnumUnitCase" | "ReflectionEnumBackedCase" => {
            vec![
                ("class", Some(object_or_string()), None),
                ("constant", Some(string()), None),
            ]
        }
        _ => return,
    };
    // The checker keeps these constructor slots mixed so untyped forwarding parameters and
    // runtime-selected targets stay accepted; reflection renders the declared PHP type from
    // `param_type_exprs` below.
    sig.params = params
        .iter()
        .map(|(name, _, _)| ((*name).to_string(), PhpType::Mixed))
        .collect();
    sig.param_type_exprs = params
        .iter()
        .map(|(_, ty, _)| ty.as_ref().map(|(_, type_expr)| type_expr.clone()))
        .collect();
    sig.defaults = params.iter().map(|(_, _, default)| default.clone()).collect();
    sig.param_attributes = vec![Vec::new(); params.len()];
    sig.ref_params = vec![false; params.len()];
    sig.declared_params = params.iter().map(|(_, ty, _)| ty.is_some()).collect();
}

/// Patches contracts shared by every class in the Reflection owner loop.
pub(super) fn patch_initial_reflection_owner(class_name: &str, class_info: &mut ClassInfo) {
            if let Some(sig) = class_info.methods.get_mut("__construct") {
                sig.return_type = PhpType::Void;
                patch_reflection_constructor_params(class_name, sig);
            }
            if matches!(
                class_name,
                "ReflectionClass"
                    | "ReflectionObject"
                    | "ReflectionEnum"
                    | "ReflectionFunction"
                    | "ReflectionMethod"
                    | "ReflectionProperty"
                    | "ReflectionParameter"
                    | "ReflectionNamedType"
                    | "ReflectionUnionType"
                    | "ReflectionIntersectionType"
                    | "ReflectionClassConstant"
                    | "ReflectionEnumUnitCase"
                    | "ReflectionEnumBackedCase"
            ) {
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getName")) {
                    sig.return_type = PhpType::Str;
                }
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getDocComment")) {
                sig.return_type = PhpType::Union(vec![PhpType::Str, PhpType::Bool]);
            }
            if let Some(sig) = class_info
                .methods
                .get_mut(&php_symbol_key("getExtensionName"))
            {
                sig.return_type = PhpType::Union(vec![PhpType::Str, PhpType::Bool]);
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getExtension")) {
                sig.return_type = PhpType::Mixed;
            }
            if matches!(
                class_name,
                "ReflectionMethod"
                    | "ReflectionProperty"
                    | "ReflectionClassConstant"
                    | "ReflectionEnumUnitCase"
                    | "ReflectionEnumBackedCase"
            ) {
                if let Some(sig) = class_info
                    .methods
                    .get_mut(&php_symbol_key("getDeclaringClass"))
                {
                    // An enum case's declaring class is the `ReflectionEnum` php's class
                    // factory builds; the other owners may declare on a plain class.
                    let declaring_class = if matches!(
                        class_name,
                        "ReflectionEnumUnitCase" | "ReflectionEnumBackedCase"
                    ) {
                        "ReflectionEnum"
                    } else {
                        "ReflectionClass"
                    };
                    sig.return_type = PhpType::Object(declaring_class.to_string());
                }
            }
}

/// Patches contracts shared by related class, function, and member owners.
pub(super) fn patch_shared_reflection_owner(class_name: &str, class_info: &mut ClassInfo) {
            if matches!(
                class_name,
                "ReflectionClass" | "ReflectionObject" | "ReflectionEnum"
            ) {
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("__toString")) {
                    sig.return_type = PhpType::Str;
                }
            }
            if matches!(class_name, "ReflectionMethod" | "ReflectionProperty") {
                for method_name in ["isstatic", "ispublic", "isprotected", "isprivate"] {
                    if let Some(sig) = class_info.methods.get_mut(method_name) {
                        sig.return_type = PhpType::Bool;
                    }
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("setAccessible")) {
                    sig.return_type = PhpType::Void;
                }
            }
            if matches!(class_name, "ReflectionFunction" | "ReflectionMethod") {
                for method_name in ["getShortName", "getNamespaceName"] {
                    if let Some(sig) = class_info.methods.get_mut(&php_symbol_key(method_name)) {
                        sig.return_type = PhpType::Str;
                    }
                }
                for method_name in [
                    "inNamespace",
                    "isInternal",
                    "isUserDefined",
                    "hasReturnType",
                    "isVariadic",
                    "isClosure",
                    "isDeprecated",
                    "returnsReference",
                    "isGenerator",
                    "hasTentativeReturnType",
                ] {
                    if let Some(sig) = class_info.methods.get_mut(&php_symbol_key(method_name)) {
                        sig.return_type = PhpType::Bool;
                    }
                }
                for method_name in ["getReturnType", "getTentativeReturnType"] {
                    if let Some(sig) = class_info.methods.get_mut(&php_symbol_key(method_name)) {
                        sig.return_type = PhpType::Mixed;
                    }
                }
            }
}

/// Patches the common getAttributes result collection.
pub(super) fn patch_reflection_attribute_result(class_info: &mut ClassInfo) {
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getAttributes")) {
                sig.return_type =
                    PhpType::Array(Box::new(PhpType::Object("ReflectionAttribute".to_string())));
            }
}

/// Applies final cross-class overrides that depend on all owners being initialized.
pub(super) fn patch_final_reflection_overrides(checker: &mut Checker) {
    if let Some(class_info) = checker.classes.get_mut("ReflectionFunction") {
        if let Some(sig) = class_info.methods.get_mut("__construct") {
            sig.return_type = PhpType::Void;
        }
        if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getParameters")) {
            sig.return_type = PhpType::Array(Box::new(PhpType::Object(
                "ReflectionParameter".to_string(),
            )));
        }
    }
    if let Some(class_info) = checker.classes.get_mut("ReflectionParameter") {
        if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getType")) {
            // ReflectionNamedType|ReflectionUnionType|ReflectionIntersectionType|null.
            sig.return_type = PhpType::Union(vec![
                PhpType::Object("ReflectionNamedType".to_string()),
                PhpType::Object("ReflectionUnionType".to_string()),
                PhpType::Object("ReflectionIntersectionType".to_string()),
                PhpType::Void,
            ]);
        }
    }
}
