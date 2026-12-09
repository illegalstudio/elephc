//! Purpose:
//! Patches class, object, and enum reflector collection and construction signatures.
//!
//! Called from:
//! - patch_builtin_reflection_signatures() through the Reflection checker facade.
//!
//! Key details:
//! - Object maps, member reflectors, and dynamic construction keep their precise checked types.

use super::*;

/// Applies class, object, and enum reflector signature overrides.
pub(super) fn patch_reflection_class_object(class_name: &str, class_info: &mut ClassInfo) {
            if class_name == "ReflectionExtension" {
                for (property_name, property_type) in &mut class_info.properties {
                    if property_name == "__classes" {
                        *property_type = PhpType::AssocArray {
                            key: Box::new(PhpType::Str),
                            value: Box::new(PhpType::Object("ReflectionClass".to_string())),
                        };
                    }
                    if property_name == "__functions" {
                        *property_type = PhpType::AssocArray {
                            key: Box::new(PhpType::Str),
                            value: Box::new(PhpType::Object("ReflectionFunction".to_string())),
                        };
                    }
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getClasses")) {
                    sig.return_type = PhpType::AssocArray {
                        key: Box::new(PhpType::Str),
                        value: Box::new(PhpType::Object("ReflectionClass".to_string())),
                    };
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getFunctions")) {
                    sig.return_type = PhpType::AssocArray {
                        key: Box::new(PhpType::Str),
                        value: Box::new(PhpType::Object("ReflectionFunction".to_string())),
                    };
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getDependencies")) {
                    sig.return_type = PhpType::AssocArray {
                        key: Box::new(PhpType::Str),
                        value: Box::new(PhpType::Str),
                    };
                }
            }
            if matches!(class_name, "ReflectionClass" | "ReflectionObject" | "ReflectionEnum") {
                for (property_name, property_type) in &mut class_info.properties {
                    match property_name.as_str() {
                        "__interfaces" | "__traits" => {
                            *property_type = reflection_class_object_map_type();
                        }
                        "__trait_aliases" => {
                            *property_type = reflection_string_map_type();
                        }
                        "__static_properties" => {
                            *property_type = reflection_static_properties_map_type();
                        }
                        _ => {}
                    }
                }
                for method_name in [
                    "isfinal",
                    "isabstract",
                    "isinterface",
                    "istrait",
                    "isenum",
                    "isreadonly",
                    "isanonymous",
                    "isinstantiable",
                    "iscloneable",
                    "isiterable",
                    "isiterateable",
                    "isinternal",
                    "isuserdefined",
                    "hasmethod",
                    "hasproperty",
                    "implementsinterface",
                    "issubclassof",
                    "isinstance",
                ] {
                    if let Some(sig) = class_info.methods.get_mut(method_name) {
                        sig.return_type = PhpType::Bool;
                    }
                }
                for method_name in ["getinterfacenames", "gettraitnames"] {
                    if let Some(sig) = class_info.methods.get_mut(method_name) {
                        sig.return_type = PhpType::Array(Box::new(PhpType::Str));
                    }
                }
                for method_name in ["getinterfaces", "gettraits"] {
                    if let Some(sig) = class_info.methods.get_mut(method_name) {
                        sig.return_type = reflection_class_object_map_type();
                    }
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getTraitAliases")) {
                    sig.return_type = reflection_string_map_type();
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getMethods")) {
                    sig.return_type =
                        PhpType::Array(Box::new(PhpType::Object("ReflectionMethod".to_string())));
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getMethod")) {
                    sig.return_type = PhpType::Object("ReflectionMethod".to_string());
                }
                if let Some(sig) = class_info
                    .methods
                    .get_mut(&php_symbol_key("getReflectionConstants"))
                {
                    sig.return_type = PhpType::Array(Box::new(PhpType::Object(
                        "ReflectionClassConstant".to_string(),
                    )));
                }
                if let Some(sig) = class_info
                    .methods
                    .get_mut(&php_symbol_key("getReflectionConstant"))
                {
                    sig.return_type = PhpType::Union(vec![
                        PhpType::Object("ReflectionClassConstant".to_string()),
                        PhpType::False,
                    ]);
                }
                for method_name in ["getFileName", "getDocComment"] {
                    if let Some(sig) = class_info.methods.get_mut(&php_symbol_key(method_name)) {
                        sig.return_type = PhpType::Union(vec![PhpType::Str, PhpType::False]);
                    }
                }
                for method_name in ["getStartLine", "getEndLine"] {
                    if let Some(sig) = class_info.methods.get_mut(&php_symbol_key(method_name)) {
                        sig.return_type = PhpType::Union(vec![PhpType::Int, PhpType::False]);
                    }
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("hasConstant")) {
                    sig.return_type = PhpType::Bool;
                }
                for method_name in ["getConstants", "getReflectionConstants"] {
                    if let Some(sig) = class_info.methods.get_mut(&php_symbol_key(method_name)) {
                        sig.params =
                            vec![("filter".to_string(), PhpType::Union(vec![PhpType::Int, PhpType::Void]))];
                        sig.param_type_exprs = vec![Some(TypeExpr::Nullable(Box::new(TypeExpr::Int)))];
                        sig.defaults = vec![null_expr()];
                        sig.ref_params = vec![false];
                        sig.declared_params = vec![true];
                        sig.return_type = if method_name == "getConstants" {
                            PhpType::Array(Box::new(PhpType::Mixed))
                        } else {
                            PhpType::Array(Box::new(PhpType::Object(
                                "ReflectionClassConstant".to_string(),
                            )))
                        };
                    }
                }
                if let Some(sig) = class_info
                    .methods
                    .get_mut(&php_symbol_key("getDefaultProperties"))
                {
                    sig.return_type = PhpType::Array(Box::new(PhpType::Mixed));
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getProperties")) {
                    sig.return_type =
                        PhpType::Array(Box::new(PhpType::Object("ReflectionProperty".to_string())));
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getProperty")) {
                    sig.return_type = PhpType::Object("ReflectionProperty".to_string());
                }
                if let Some(sig) = class_info
                    .methods
                    .get_mut(&php_symbol_key("getStaticProperties"))
                {
                    sig.return_type = reflection_static_properties_map_type();
                }
                if let Some(sig) = class_info
                    .methods
                    .get_mut(&php_symbol_key("getConstructor"))
                {
                    sig.return_type = PhpType::Union(vec![
                        PhpType::Object("ReflectionMethod".to_string()),
                        PhpType::Void,
                    ]);
                }
                if let Some(sig) = class_info
                    .methods
                    .get_mut(&php_symbol_key("getParentClass"))
                {
                    sig.return_type = PhpType::Union(vec![
                        PhpType::Object("ReflectionClass".to_string()),
                        PhpType::False,
                    ]);
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getExtension")) {
                    sig.return_type = PhpType::Union(vec![
                        PhpType::Object("ReflectionExtension".to_string()),
                        PhpType::Void,
                    ]);
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getExtensionName")) {
                    sig.return_type = PhpType::Union(vec![PhpType::Str, PhpType::False]);
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getModifiers")) {
                    sig.return_type = PhpType::Int;
                }
                if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("newInstance")) {
                    sig.return_type = PhpType::Object(String::new());
                    sig.variadic = Some("args".to_string());
                    if let Some(index) = sig.params.iter().position(|(name, _)| name == "args") {
                        sig.params[index].1 = PhpType::Mixed;
                        if let Some(type_expr) = sig.param_type_exprs.get_mut(index) {
                            *type_expr = Some(mixed_type());
                        }
                        if let Some(declared) = sig.declared_params.get_mut(index) {
                            *declared = true;
                        }
                    }
                    let variadic_default = Some(Expr::new(
                        ExprKind::ArrayLiteral(Vec::new()),
                        crate::span::Span::dummy(),
                    ));
                    if let Some(index) = sig.params.iter().position(|(name, _)| name == "args") {
                        while sig.defaults.len() <= index {
                            sig.defaults.push(None);
                        }
                        sig.defaults[index] = variadic_default;
                    } else {
                        sig.params
                            .push(("args".to_string(), PhpType::Mixed));
                        sig.param_type_exprs.push(Some(mixed_type()));
                        sig.defaults.push(variadic_default);
                        sig.ref_params.push(false);
                        sig.declared_params.push(true);
                    }
                }
                if let Some(sig) = class_info
                    .methods
                    .get_mut(&php_symbol_key("newInstanceArgs"))
                {
                    // The checker accepts either an indexed or string-keyed argument list;
                    // reflection still reports PHP's declared `array` type via the type expr.
                    sig.params = vec![("args".to_string(), PhpType::Mixed)];
                    sig.param_type_exprs =
                        vec![Some(TypeExpr::Named(Name::unqualified("array")))];
                    sig.defaults = vec![Some(Expr::new(
                        ExprKind::ArrayLiteral(Vec::new()),
                        crate::span::Span::dummy(),
                    ))];
                    sig.ref_params = vec![false];
                    sig.declared_params = vec![true];
                    sig.return_type =
                        PhpType::Union(vec![PhpType::Object(String::new()), PhpType::Void]);
                }
                if let Some(sig) = class_info
                    .methods
                    .get_mut(&php_symbol_key("newInstanceWithoutConstructor"))
                {
                    sig.return_type = PhpType::Object(String::new());
                }
                for method_name in ["isSubclassOf", "implementsInterface"] {
                    if let Some(sig) = class_info.methods.get_mut(&php_symbol_key(method_name)) {
                        if let Some((_, ty)) = sig.params.first_mut() {
                            *ty = PhpType::Union(vec![
                                PhpType::Object("ReflectionClass".to_string()),
                                PhpType::Str,
                            ]);
                        }
                        if let Some(type_expr) = sig.param_type_exprs.first_mut() {
                            *type_expr = Some(TypeExpr::Union(vec![
                                TypeExpr::Named(Name::unqualified("ReflectionClass")),
                                TypeExpr::Str,
                            ]));
                        }
                    }
                }
            }
}
