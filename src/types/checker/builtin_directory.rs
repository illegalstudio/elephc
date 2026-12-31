//! Purpose:
//! Injects PHP's builtin `Directory` class, the object `dir()` answers, into the checker schema.
//!
//! Called from:
//! - `crate::types::checker::driver` during builtin type/schema initialization.
//!
//! Key details:
//! - PHP 8.5 declares `final class Directory` with `public protected(set) readonly string $path`
//!   and `public protected(set) readonly mixed $handle`, and the methods `close()`, `rewind()` and
//!   `read()`. It has no constructor: `dir()` allocates the object natively and fills both slots.
//! - The method bodies are placeholders; `crate::ir_lower::core_methods` replaces them with the
//!   native `__rt_directory_*` routines, which read the `handle` slot as php-src's
//!   `php_dir_get_directory_stream_from_this()` does.
//! - The declaration is pay-for-use (`builtin_class_gate::program_may_reference_directory`); the
//!   redeclaration check runs whether or not the class is registered.

use std::collections::HashMap;

use crate::errors::CompileError;
use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{
    ClassMethod, ClassProperty, Expr, ExprKind, PropertyHooks, Stmt, StmtKind, TypeExpr, Visibility,
};
use crate::span::Span;
use crate::types::traits::FlattenedClass;

/// php-src's `Error` for constructing a `Directory` any way but through `dir()`: `new`, a
/// dynamic `new $c`, `ReflectionClass::newInstance()` and `newInstanceArgs()`. PHP 8.5 made the
/// class final and refuses direct construction; PHP 8.0 to 8.4 allow `new Directory()`, whose
/// methods then throw `Unable to find my handle property` because no handle was ever assigned.
pub(crate) const CONSTRUCTION_ERROR: &str = "Cannot directly construct Directory, use dir() instead";

/// Whether this compilation's `--php-version` profile still allows constructing `Directory`
/// directly (PHP 8.0 to 8.4) instead of throwing [`CONSTRUCTION_ERROR`] (PHP 8.5+).
pub(crate) fn directory_direct_construction_allowed() -> bool {
    crate::codegen_support::compile_php_version() < crate::php_version::PhpVersion::Php85
}

/// Whether this compilation's `--php-version` profile still treats `Directory` as a plain
/// internal class (PHP 8.0 to 8.4: not final, cloneable, serializable) rather than PHP 8.5's
/// final, uncloneable, not-serializable one.
pub(crate) fn directory_legacy_profile() -> bool {
    crate::codegen_support::compile_php_version() < crate::php_version::PhpVersion::Php85
}

/// Injects the builtin `Directory` class when `register` is set, after refusing a user class of
/// the same name.
///
/// `register` is `builtin_class_gate::program_may_reference_directory`.
pub(crate) fn inject_builtin_directory(
    class_map: &mut HashMap<String, FlattenedClass>,
    register: bool,
) -> Result<(), CompileError> {
    let builtin_key = php_symbol_key("Directory");
    if class_map.keys().any(|name| php_symbol_key(name) == builtin_key) {
        return Err(CompileError::new(Span::dummy(), "Cannot redeclare built-in class: Directory"));
    }
    if !register {
        return Ok(());
    }
    class_map.insert(
        "Directory".to_string(),
        FlattenedClass {
            name: "Directory".to_string(),
            span: Span::dummy(),
            extends: None,
            implements: Vec::new(),
            is_abstract: false,
            // PHP 8.5 declares `final class Directory`; 8.0 to 8.4 allow extending it (#3282).
            is_final: !directory_legacy_profile(),
            is_readonly_class: false,
            properties: vec![
                readonly_property("path", TypeExpr::Str),
                readonly_property("handle", TypeExpr::Named(Name::unqualified("mixed"))),
            ],
            methods: vec![
                method("close", TypeExpr::Void, Vec::new()),
                method("rewind", TypeExpr::Void, Vec::new()),
                method(
                    "read",
                    TypeExpr::Union(vec![TypeExpr::Str, TypeExpr::False]),
                    vec![Stmt::new(
                        StmtKind::Return(Some(Expr::new(ExprKind::BoolLiteral(false), Span::dummy()))),
                        Span::dummy(),
                    )],
                ),
            ],
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );
    Ok(())
}

/// Builds one `public protected(set) readonly` property without a default, as PHP declares both.
fn readonly_property(name: &str, type_expr: TypeExpr) -> ClassProperty {
    ClassProperty {
        name: name.to_string(),
        visibility: Visibility::Public,
        set_visibility: Some(Visibility::Protected),
        type_expr: Some(type_expr),
        hooks: PropertyHooks::none(),
        readonly: true,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: None,
        span: Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Builds one public parameterless method with a placeholder body that the EIR lowering replaces.
fn method(name: &str, return_type: TypeExpr, body: Vec<Stmt>) -> ClassMethod {
    ClassMethod {
        type_params: Vec::new(),
        name: name.to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: Vec::new(),
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(return_type),
        by_ref_return: false,
        body,
        span: Span::dummy(),
        attributes: Vec::new(),
    }
}
