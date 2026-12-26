//! Purpose:
//! Gives the reflectors the classes, methods, constants and properties of the compiled PHP profile.
//!
//! Called from:
//! - `crate::reflection_prelude::inject_if_used()`.
//!
//! Key details:
//! - The prelude is written for the newest profile; `ADDED` lists what each minor added, from the
//!   `ext/reflection/php_reflection.stub.php` of every PHP-8.x branch of php-src.
//! - A removed method may not be called by a reflector that stays, whose body is compiled anyway.

use super::*;
use elephc_builtin_contract::PhpVersion::{self, Php81, Php82, Php83, Php84, Php85};

/// What one PHP minor added to a class; no member at all stands for the class itself.
const ADDED: &[(PhpVersion, &str, &[&str])] = &[
    (Php81, "ReflectionFunctionAbstract", &[
        "getClosureUsedVariables", "hasTentativeReturnType", "getTentativeReturnType",
    ]),
    (Php81, "ReflectionClass", &["isEnum"]),
    (Php81, "ReflectionProperty", &["isReadOnly", "IS_READONLY"]),
    (Php81, "ReflectionClassConstant", &["isFinal", "isEnumCase", "IS_FINAL"]),
    (Php81, "ReflectionAttribute", &["__toString"]),
    (Php81, "ReflectionIntersectionType", &[]),
    (Php81, "ReflectionEnum", &[]),
    (Php81, "ReflectionEnumUnitCase", &[]),
    (Php81, "ReflectionEnumBackedCase", &[]),
    (Php81, "ReflectionFiber", &[]),
    (Php82, "ReflectionFunction", &["isAnonymous"]),
    (Php82, "ReflectionMethod", &["hasPrototype"]),
    (Php82, "ReflectionClass", &["isReadOnly", "IS_READONLY"]),
    (Php83, "ReflectionMethod", &["createFromMethodName"]),
    (Php83, "ReflectionClassConstant", &["hasType", "getType"]),
    (Php84, "ReflectionGenerator", &["isClosed"]),
    (Php84, "ReflectionClass", &[
        "newLazyGhost", "newLazyProxy", "resetAsLazyGhost", "resetAsLazyProxy", "initializeLazyObject",
        "isUninitializedLazyObject", "markLazyObjectAsInitialized", "getLazyInitializer",
        "SKIP_INITIALIZATION_ON_SERIALIZE", "SKIP_DESTRUCTOR",
    ]),
    (Php84, "ReflectionProperty", &[
        "getRawValue", "setRawValue", "setRawValueWithoutLazyInitialization", "skipLazyInitialization", "isLazy",
        "isPrivateSet", "isProtectedSet", "isDynamic", "isAbstract", "isVirtual", "getSettableType", "hasHooks",
        "getHooks", "hasHook", "getHook", "isFinal", "IS_ABSTRACT", "IS_PROTECTED_SET", "IS_PRIVATE_SET",
        "IS_VIRTUAL", "IS_FINAL",
    ]),
    (Php84, "ReflectionClassConstant", &["isDeprecated"]),
    (Php84, "ReflectionAttribute", &["name"]),
    (Php84, "ReflectionConstant", &[]),
    (Php84, "PropertyHookType", &[]),
    (Php85, "ReflectionProperty", &["getMangledName"]),
    (Php85, "ReflectionConstant", &["getFileName", "getExtension", "getExtensionName", "getAttributes"]),
];

/// Returns whether PHP added `member` of `class`, or `class` itself, after `version`.
fn is_later(version: PhpVersion, class: &str, member: Option<&str>) -> bool {
    ADDED.iter().any(|(since, owner, members)| {
        *since > version && *owner == class && member.map_or(members.is_empty(), |member| members.contains(&member))
    })
}

/// Removes from `declarations` what PHP `version` does not have yet.
pub(super) fn keep_surface_of(declarations: &mut Program, version: PhpVersion) {
    if version >= Php85 {
        return;
    }
    declarations.retain(|stmt| match &stmt.kind {
        StmtKind::ClassDecl { name, .. } | StmtKind::EnumDecl { name, .. } => !is_later(version, name, None),
        _ => true,
    });
    let mut is_static = None;
    for stmt in declarations.iter_mut() {
        let StmtKind::ClassDecl { name, implements, is_final, properties, methods, constants, .. } = &mut stmt.kind
        else {
            continue;
        };
        if name == "ReflectionAttribute" && is_later(version, name, Some("name")) {
            forget_public_name(methods);
        }
        if version < Php81 {
            match name.as_str() {
                "ReflectionAttribute" => implements.clear(),
                // Only methods could tell whether they were static.
                "ReflectionFunctionAbstract" => {
                    let index = methods.iter().position(|method| method.name == "isStatic");
                    is_static = index.map(|index| methods.remove(index));
                }
                "ReflectionMethod" => methods.extend(is_static.take()),
                _ => {}
            }
        }
        // PHP 8.5 opened the class again.
        *is_final |= name == "ReflectionConstant";
        properties.retain(|property| !is_later(version, name, Some(&property.name)));
        methods.retain(|method| !is_later(version, name, Some(&method.name)));
        constants.retain(|constant| !is_later(version, name, Some(&constant.name)));
    }
}

/// Stops filling `ReflectionAttribute::$name`, whose value the class also keeps for itself.
fn forget_public_name(methods: &mut [crate::parser::ast::ClassMethod]) {
    for method in methods {
        method.body.retain(|stmt| {
            !matches!(&stmt.kind, StmtKind::PropertyAssign { property, .. } if property == "name")
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every listed member exists in the newest prelude, so a typo or a rename cannot disable a rule.
    #[test]
    fn every_versioned_member_is_declared() {
        let declarations = super::super::declarations();
        for (_, owner, members) in ADDED {
            let declared: Vec<&str> = declarations
                .iter()
                .find_map(|stmt| match &stmt.kind {
                    StmtKind::EnumDecl { name, .. } if name == owner => Some(Vec::new()),
                    StmtKind::ClassDecl { name, properties, methods, constants, .. } if name == owner => Some(
                        methods.iter().map(|method| method.name.as_str())
                            .chain(constants.iter().map(|constant| constant.name.as_str()))
                            .chain(properties.iter().map(|property| property.name.as_str()))
                            .collect(),
                    ),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{owner} is not declared"));
            for member in *members {
                assert!(declared.contains(member), "{owner} does not declare {member}");
            }
        }
    }
}
