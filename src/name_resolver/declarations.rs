//! Purpose:
//! Resolves names inside class-like, function, constant, trait-use, and extern declarations.
//! Applies namespace/import context to declaration children while preserving declaration identity.
//!
//! Called from:
//! - `crate::name_resolver::statements::list::resolve_stmt_list()`.
//!
//! Key details:
//! - Declaration names become canonical before type checking and codegen symbol collection.
//! - Generic parameter names remain bare in their declaration and method scopes.
//! - Generic bounds and defaults still use ordinary namespace/import resolution.
//! - Extern declarations resolve the class each C `ptr<T>` type names (`resolve_ctype`), so a
//!   namespaced C struct is found by its field accesses; extern global names stay C symbols.

mod type_params;

use crate::errors::CompileError;

use super::expressions::with_constant_expression;
use crate::names::{canonical_name_for_decl, php_symbol_key};
use crate::parser::ast::{
    Attribute, AttributeGroup, ClassConst, ClassMethod, ClassProperty, ExternField, ExternParam,
    GenericDecl, Stmt, StmtKind, TraitAdaptation, TraitUse, TypeParam,
};

use super::expressions::resolve_expr;
use super::names::{
    resolve_ctype, resolve_type_expr, resolve_type_expr_with_type_params, resolved_class_name,
};
use super::statements::{resolve_params, resolve_stmt_list};
use super::{resolved_name, Imports, Symbols};

/// Returns the type parameters a class, interface or trait declares, or an empty slice.
fn declared_type_params(generics: &Option<Box<GenericDecl>>) -> &[TypeParam] {
    generics
        .as_ref()
        .map(|generics| generics.type_params.as_slice())
        .unwrap_or(&[])
}

/// Resolves every name inside a declaration's generic half.
///
/// A bound (`T : Entity`), a default (`K = Status`) and an inherited type argument
/// (`implements Repository<User>`) all name classes, and all of them are compared against the
/// canonical class table later. Leaving any of them unqualified would make
/// `implements Repository<User>` inside a namespace instantiate a DIFFERENT `Repository` from
/// the one the file declares.
///
/// The type parameter NAMES are carried through untouched: `T` resolves against its own
/// declaration's list, never against the namespace.
/// Resolves the names a type parameter list mentions, leaving the list's shape alone.
///
/// A bound and a default are NAMES: `<T : Entity>` has to find `Entity` through the same
/// namespace and imports as any other class mention, or the bound names a class that does not
/// exist. The variance marker is carried verbatim — resolution says nothing about how two
/// instantiations relate.
fn resolve_type_params(
    type_params: &[TypeParam],
    namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Vec<TypeParam> {
    type_params
        .iter()
        .map(|param| TypeParam {
            name: param.name.clone(),
            bound: param
                .bound
                .as_ref()
                .map(|ty| resolve_type_expr_with_type_params(ty, namespace, imports, symbols, type_params)),
            default: param
                .default
                .as_ref()
                .map(|ty| resolve_type_expr_with_type_params(ty, namespace, imports, symbols, type_params)),
            variance: param.variance,
            from_docblock: param.from_docblock,
            native_hint: param.native_hint.as_ref().map(|hint| {
                let resolve = |ty: &crate::parser::ast::TypeExpr| {
                    resolve_type_expr_with_type_params(ty, namespace, imports, symbols, type_params)
                };
                crate::parser::ast::NativeHint {
                    ty: resolve(&hint.ty),
                    params: hint
                        .params
                        .iter()
                        .map(|(name, ty)| (name.clone(), resolve(ty)))
                        .collect(),
                    return_type: hint.return_type.as_ref().map(resolve),
                    member_returns: hint
                        .member_returns
                        .iter()
                        .map(|(method, ty)| (method.clone(), resolve(ty)))
                        .collect(),
                    member_params: hint
                        .member_params
                        .iter()
                        .map(|(method, param, ty)| (method.clone(), param.clone(), resolve(ty)))
                        .collect(),
                }
            }),
        })
        .collect()
}

/// Resolves a generic declaration's bounds, defaults and inherited type arguments.
fn resolve_generic_decl(
    generics: &Option<Box<GenericDecl>>,
    namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Option<Box<GenericDecl>> {
    let generics = generics.as_ref()?;
    Some(Box::new(GenericDecl {
        type_params: resolve_type_params(&generics.type_params, namespace, imports, symbols),
        extends_args: generics
            .extends_args
            .iter()
            .map(|ty| resolve_type_expr(ty, namespace, imports, symbols))
            .collect(),
        interface_args: generics
            .interface_args
            .iter()
            .map(|args| {
                args.iter()
                    .map(|ty| resolve_type_expr(ty, namespace, imports, symbols))
                    .collect()
            })
            .collect(),
    }))
}

/// Resolves names within top-level declaration statements.
///
/// Dispatches on `StmtKind` variants to resolve functions, classes, enums,
/// traits, interfaces, packed classes, extern declarations, and constants.
/// Applies `canonical_name_for_decl` to declaration names and resolves all
/// nested expressions, types, parameters, and attribute groups using the
/// provided namespace/import context. Returns `Ok(None)` for non-declaration
/// statements to signal passthrough.
pub(super) fn resolve_decl_stmt(
    stmt: &Stmt,
    namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Result<Option<Stmt>, CompileError> {
    let stmt_attributes = resolve_attribute_groups(&stmt.attributes, namespace, imports, symbols);
    match &stmt.kind {
        StmtKind::FunctionDecl {
            by_ref_return,
            name,
            type_params,
            params,
            param_attributes,
            variadic,
            variadic_by_ref,
            variadic_type,
            return_type,
            body,
        } => {
            let body = resolve_stmt_list(body, namespace, imports, symbols)?;
            let resolved = Stmt::with_attributes(
                StmtKind::FunctionDecl {
                    by_ref_return: *by_ref_return,
                    name: canonical_name_for_decl(namespace, name),
                    // Preserve parameter names while resolving their bounds and default types.
                    type_params: resolve_type_params(type_params, namespace, imports, symbols),
                    params: resolve_params(params, namespace, imports, symbols),
                    param_attributes: param_attributes
                        .iter()
                        .map(|groups| resolve_attribute_groups(groups, namespace, imports, symbols))
                        .collect(),
                    variadic: variadic.clone(),
                    variadic_by_ref: *variadic_by_ref,
                    variadic_type: variadic_type.clone(),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| resolve_type_expr(ty, namespace, imports, symbols)),
                    body,
                },
                stmt.span,
                stmt_attributes,
            );
            Ok(Some(type_params::restore(
                resolved,
                type_params,
                namespace,
                imports,
                symbols,
            )))
        }
        StmtKind::ClassDecl {
            generics,
            name,
            extends,
            implements,
            is_abstract,
            is_final,
            is_readonly_class,
            trait_uses,
            properties,
            methods,
            constants,
        } => {
            let (resolved_properties, resolved_methods) = super::promoted_attributes::split(
                resolve_properties(properties, namespace, imports, symbols),
                resolve_methods(methods, namespace, imports, symbols)?,
            );
            let trait_uses = trait_uses
                .iter()
                .map(|trait_use| resolve_trait_use(trait_use, namespace, imports, symbols))
                .collect::<Result<Vec<_>, CompileError>>()?;
            let resolved = Stmt::with_attributes(
                StmtKind::ClassDecl {
                    generics: resolve_generic_decl(generics, namespace, imports, symbols),
                    name: canonical_name_for_decl(namespace, name),
                    extends: extends.as_ref().map(|name| {
                        resolved_name(resolved_class_name(name, namespace, imports, symbols))
                    }),
                    implements: implements
                        .iter()
                        .map(|name| {
                            resolved_name(resolved_class_name(name, namespace, imports, symbols))
                        })
                        .collect(),
                    is_abstract: *is_abstract,
                    is_final: *is_final,
                    is_readonly_class: *is_readonly_class,
                    trait_uses,
                    properties: resolved_properties,
                    methods: resolved_methods,
                    constants: resolve_class_consts(constants, namespace, imports, symbols),
                },
                stmt.span,
                stmt_attributes,
            );
            Ok(Some(type_params::restore(
                resolved,
                declared_type_params(generics),
                namespace,
                imports,
                symbols,
            )))
        }
        StmtKind::EnumDecl {
            name,
            generics,
            backing_type,
            cases,
            implements,
            trait_uses,
            methods,
            constants,
        } => {
            let trait_uses = trait_uses
                .iter()
                .map(|trait_use| resolve_trait_use(trait_use, namespace, imports, symbols))
                .collect::<Result<Vec<_>, CompileError>>()?;
            let resolved_cases = cases
                .iter()
                .map(|case| crate::parser::ast::EnumCaseDecl {
                    name: case.name.clone(),
                    value: case
                        .value
                        .as_ref()
                        .map(|expr| {
                            with_constant_expression(|| {
                                resolve_expr(expr, namespace, imports, symbols)
                            })
                        }),
                    span: case.span,
                    attributes: resolve_attribute_groups(
                        &case.attributes,
                        namespace,
                        imports,
                        symbols,
                    ),
                })
                .collect();
            let resolved_methods = resolve_methods(methods, namespace, imports, symbols)?;
            let resolved = Stmt::with_attributes(
                StmtKind::EnumDecl {
                    name: canonical_name_for_decl(namespace, name),
                    // The interface arguments NAME classes, and they resolve through the same
                    // namespace and imports as the interface itself — `implements Labelled<User>`
                    // inside a namespace means that namespace's `User`.
                    generics: resolve_generic_decl(generics, namespace, imports, symbols),
                    backing_type: backing_type.clone(),
                    cases: resolved_cases,
                    implements: implements
                        .iter()
                        .map(|name| {
                            resolved_name(resolved_class_name(name, namespace, imports, symbols))
                        })
                        .collect(),
                    trait_uses,
                    methods: resolved_methods,
                    constants: resolve_class_consts(constants, namespace, imports, symbols),
                },
                stmt.span,
                stmt_attributes,
            );
            Ok(Some(type_params::restore(resolved, &[], namespace, imports, symbols)))
        }
        StmtKind::PackedClassDecl { name, fields } => {
            let resolved_fields = fields
                .iter()
                .map(|field| crate::parser::ast::PackedField {
                    name: field.name.clone(),
                    type_expr: resolve_type_expr(&field.type_expr, namespace, imports, symbols),
                    span: field.span,
                })
                .collect();
            Ok(Some(Stmt::with_attributes(
                StmtKind::PackedClassDecl {
                    name: canonical_name_for_decl(namespace, name),
                    fields: resolved_fields,
                },
                stmt.span,
                stmt_attributes,
            )))
        }
        StmtKind::InterfaceDecl {
            generics,
            name,
            extends,
            properties,
            methods,
            constants,
        } => {
            let resolved_methods = resolve_methods(methods, namespace, imports, symbols)?;
            let resolved = Stmt::with_attributes(
                StmtKind::InterfaceDecl {
                    generics: resolve_generic_decl(generics, namespace, imports, symbols),
                    name: canonical_name_for_decl(namespace, name),
                    extends: extends
                        .iter()
                        .map(|name| {
                            resolved_name(resolved_class_name(name, namespace, imports, symbols))
                        })
                        .collect(),
                    properties: resolve_properties(properties, namespace, imports, symbols),
                    methods: resolved_methods,
                    constants: resolve_class_consts(constants, namespace, imports, symbols),
                },
                stmt.span,
                stmt_attributes,
            );
            Ok(Some(type_params::restore(
                resolved,
                declared_type_params(generics),
                namespace,
                imports,
                symbols,
            )))
        }
        StmtKind::TraitDecl {
            name,
            generics,
            trait_uses,
            properties,
            methods,
            constants,
        } => {
            let (resolved_properties, resolved_methods) = super::promoted_attributes::split(
                resolve_properties(properties, namespace, imports, symbols),
                resolve_methods(methods, namespace, imports, symbols)?,
            );
            let trait_uses = trait_uses
                .iter()
                .map(|trait_use| resolve_trait_use(trait_use, namespace, imports, symbols))
                .collect::<Result<Vec<_>, CompileError>>()?;
            let resolved = Stmt::with_attributes(
                StmtKind::TraitDecl {
                    name: canonical_name_for_decl(namespace, name),
                    generics: resolve_generic_decl(generics, namespace, imports, symbols),
                    trait_uses,
                    properties: resolved_properties,
                    methods: resolved_methods,
                    constants: resolve_class_consts(constants, namespace, imports, symbols),
                },
                stmt.span,
                stmt_attributes,
            );
            Ok(Some(type_params::restore(
                resolved,
                declared_type_params(generics),
                namespace,
                imports,
                symbols,
            )))
        }
        StmtKind::ExternFunctionDecl {
            name,
            params,
            return_type,
            library,
        } => Ok(Some(Stmt::with_attributes(
            StmtKind::ExternFunctionDecl {
                name: canonical_name_for_decl(namespace, name),
                params: params
                    .iter()
                    .map(|param| ExternParam {
                        name: param.name.clone(),
                        c_type: resolve_ctype(&param.c_type, namespace, imports, symbols),
                    })
                    .collect(),
                return_type: resolve_ctype(return_type, namespace, imports, symbols),
                library: library.clone(),
            },
            stmt.span,
            stmt_attributes,
        ))),
        StmtKind::FunctionVariantGroup { name, variants } => Ok(Some(Stmt::with_attributes(
            StmtKind::FunctionVariantGroup {
                name: name.clone(),
                variants: variants.clone(),
            },
            stmt.span,
            stmt_attributes,
        ))),
        StmtKind::ExternClassDecl { name, fields } => Ok(Some(Stmt::with_attributes(
            StmtKind::ExternClassDecl {
                name: canonical_name_for_decl(namespace, name),
                fields: fields
                    .iter()
                    .map(|field| ExternField {
                        name: field.name.clone(),
                        c_type: resolve_ctype(&field.c_type, namespace, imports, symbols),
                    })
                    .collect(),
            },
            stmt.span,
            stmt_attributes,
        ))),
        // An extern global keeps its C symbol name; only a `ptr<T>` type in it names a class.
        StmtKind::ExternGlobalDecl { name, c_type } => Ok(Some(Stmt::with_attributes(
            StmtKind::ExternGlobalDecl {
                name: name.clone(),
                c_type: resolve_ctype(c_type, namespace, imports, symbols),
            },
            stmt.span,
            stmt_attributes,
        ))),
        StmtKind::ConstDecl { name, value } => Ok(Some(Stmt::with_attributes(
            StmtKind::ConstDecl {
                name: canonical_name_for_decl(namespace, name),
                value: with_constant_expression(|| {
                    resolve_expr(value, namespace, imports, symbols)
                }),
            },
            stmt.span,
            stmt_attributes,
        ))),
        _ => Ok(None),
    }
}

/// Resolves attribute groups by rewriting each attribute's name through
/// `resolved_class_name` and each attribute argument through `resolve_expr`.
///
/// - `groups`: slice of attribute groups to resolve.
/// - `namespace`, `imports`, `symbols`: standard name resolution context.
fn resolve_attribute_groups(
    groups: &[AttributeGroup],
    namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Vec<AttributeGroup> {
    groups
        .iter()
        .map(|group| AttributeGroup {
            attributes: group
                .attributes
                .iter()
                .map(|attr| Attribute {
                    name: resolved_name(resolved_class_name(
                        &attr.name, namespace, imports, symbols,
                    )),
                    args: attr
                        .args
                        .iter()
                        .map(|arg| {
                            with_constant_expression(|| {
                                resolve_expr(arg, namespace, imports, symbols)
                            })
                        })
                        .collect(),
                    span: attr.span,
                })
                .collect(),
            span: group.span,
        })
        .collect()
}

/// Resolves a slice of class methods by resolving their parameter types,
/// return types, bodies, and attributes with the given namespace/import context.
fn resolve_methods(
    methods: &[ClassMethod],
    namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Result<Vec<ClassMethod>, CompileError> {
    methods
        .iter()
        .map(|method| {
            let body = resolve_stmt_list(&method.body, namespace, imports, symbols)?;
            Ok(ClassMethod {
                // `..method.clone()` below would carry these verbatim, but a bound and a default
                // are NAMES: `<U : Entity>` has to resolve `Entity` the same way the class-level
                // type parameters do, or the bound names a class that does not exist.
                type_params: resolve_type_params(&method.type_params, namespace, imports, symbols),
                params: resolve_params(&method.params, namespace, imports, symbols),
                variadic_type: method
                    .variadic_type
                    .as_ref()
                    .map(|ty| resolve_type_expr(ty, namespace, imports, symbols)),
                param_attributes: method
                    .param_attributes
                    .iter()
                    .map(|groups| resolve_attribute_groups(groups, namespace, imports, symbols))
                    .collect(),
                return_type: method
                    .return_type
                    .as_ref()
                    .map(|ty| resolve_type_expr(ty, namespace, imports, symbols))
                    .or_else(|| implicit_return_type(&method.name)),
                body,
                attributes: resolve_attribute_groups(
                    &method.attributes,
                    namespace,
                    imports,
                    symbols,
                ),
                ..method.clone()
            })
        })
        .collect()
}

/// Returns the type PHP gives a method that writes none: `__toString()` returns `string`.
///
/// Only a program that reflects sees it; the others keep the checker's own inference.
fn implicit_return_type(method: &str) -> Option<crate::parser::ast::TypeExpr> {
    (crate::reflection_prelude::active() && method.eq_ignore_ascii_case("__toString"))
        .then_some(crate::parser::ast::TypeExpr::Str)
}

/// Resolves a slice of class constants by resolving their value expressions
/// and attributes with the given namespace/import context.
fn resolve_class_consts(
    constants: &[ClassConst],
    namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Vec<ClassConst> {
    constants
        .iter()
        .map(|constant| ClassConst {
            type_expr: constant
                .type_expr
                .as_ref()
                .map(|ty| resolve_type_expr(ty, namespace, imports, symbols)),
            value: with_constant_expression(|| {
                resolve_expr(&constant.value, namespace, imports, symbols)
            }),
            attributes: resolve_attribute_groups(&constant.attributes, namespace, imports, symbols),
            ..constant.clone()
        })
        .collect()
}

/// Resolves a slice of class properties by resolving their type expressions,
/// default value expressions, and attributes with the given namespace/import context.
fn resolve_properties(
    properties: &[ClassProperty],
    namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Vec<ClassProperty> {
    properties
        .iter()
        .map(|property| ClassProperty {
            type_expr: property
                .type_expr
                .as_ref()
                .map(|ty| resolve_type_expr(ty, namespace, imports, symbols)),
            default: property.default.as_ref().map(|expr| {
                with_constant_expression(|| {
                    resolve_expr(expr, namespace, imports, symbols)
                })
            }),
            attributes: resolve_attribute_groups(&property.attributes, namespace, imports, symbols),
            hooks: crate::parser::ast::PropertyHooks {
                set_type: property.hooks.set_type.as_ref().map(|ty| resolve_type_expr(ty, namespace, imports, symbols)),
                ..property.hooks.clone()
            },
            ..property.clone()
        })
        .collect()
}

/// Resolves a trait use statement by rewriting trait names and method selectors.
///
/// Alias display names keep their declared spelling because Reflection exposes
/// them, while later method lookup still normalizes through `php_symbol_key`.
pub(super) fn resolve_trait_use(
    trait_use: &TraitUse,
    current_namespace: Option<&str>,
    imports: &Imports,
    symbols: &Symbols,
) -> Result<TraitUse, CompileError> {
    Ok(TraitUse {
        trait_names: trait_use
            .trait_names
            .iter()
            .map(|name| {
                resolved_name(resolved_class_name(
                    name,
                    current_namespace,
                    imports,
                    symbols,
                ))
            })
            .collect(),
        // The arguments NAME classes (`use Holder<User>;`) and resolve through the same
        // namespace and imports as the trait itself.
        type_args: trait_use
            .type_args
            .iter()
            .map(|args| {
                args.iter()
                    .map(|ty| resolve_type_expr(ty, current_namespace, imports, symbols))
                    .collect()
            })
            .collect(),
        adaptations: trait_use
            .adaptations
            .iter()
            .map(|adaptation| match adaptation {
                TraitAdaptation::Alias {
                    trait_name,
                    method,
                    alias,
                    visibility,
                    is_final,
                } => Ok(TraitAdaptation::Alias {
                    trait_name: trait_name.as_ref().map(|name| {
                        resolved_name(resolved_class_name(
                            name,
                            current_namespace,
                            imports,
                            symbols,
                        ))
                    }),
                    method: php_symbol_key(method),
                    alias: alias.clone(),
                    visibility: visibility.clone(),
                    is_final: *is_final,
                }),
                TraitAdaptation::InsteadOf {
                    trait_name,
                    method,
                    instead_of,
                } => Ok(TraitAdaptation::InsteadOf {
                    trait_name: trait_name.as_ref().map(|name| {
                        resolved_name(resolved_class_name(
                            name,
                            current_namespace,
                            imports,
                            symbols,
                        ))
                    }),
                    method: php_symbol_key(method),
                    instead_of: instead_of
                        .iter()
                        .map(|name| {
                            resolved_name(resolved_class_name(
                                name,
                                current_namespace,
                                imports,
                                symbols,
                            ))
                        })
                        .collect(),
                }),
            })
            .collect::<Result<Vec<_>, CompileError>>()?,
        span: trait_use.span,
    })
}
