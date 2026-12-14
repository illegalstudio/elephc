//! Purpose:
//! Injects the PHP `php_user_filter` builtin base class into the checker schema.
//! Provides the inherited `$params` property used by userspace stream filters.
//!
//! Called from:
//! - `crate::types::checker::driver` during builtin type/schema initialization.
//!
//! Key details:
//! - The runtime seeds `php_user_filter::$params` before calling `onCreate()`,
//!   and object GC owns the boxed Mixed value after it is stored in the slot.

use std::collections::HashMap;

use crate::errors::CompileError;
use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{ClassProperty, Expr, ExprKind, PropertyHooks, TypeExpr, Visibility};
use crate::span::Span;
use crate::types::traits::FlattenedClass;

/// Injects the PHP `php_user_filter` builtin so user filter classes can extend
/// it and read the runtime-seeded public `$params` property.
///
/// `register` is `builtin_class_gate::program_may_reference_user_filter`. The REDECLARATION CHECK
/// RUNS REGARDLESS, so `class php_user_filter {}` in user code is rejected exactly as before
/// whether or not the gate wanted ours.
pub(crate) fn inject_builtin_user_filter(
    class_map: &mut HashMap<String, FlattenedClass>,
    register: bool,
) -> Result<(), CompileError> {
    let builtin_key = php_symbol_key("php_user_filter");
    if class_map
        .keys()
        .any(|name| php_symbol_key(name) == builtin_key)
    {
        return Err(CompileError::new(
            Span::dummy(),
            "Cannot redeclare built-in class: php_user_filter",
        ));
    }
    if !register {
        return Ok(());
    }

    class_map.insert(
        "php_user_filter".to_string(),
        FlattenedClass {
            name: "php_user_filter".to_string(),
            span: crate::span::Span::dummy(),
            extends: None,
            implements: Vec::new(),
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: vec![
                params_property(),
                filtername_property(),
                mixed_property("stream"),
            ],
            methods: Vec::new(),
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    Ok(())
}

/// Builds one synthetic public `mixed $name = null` property.
///
/// PHP declares `$stream` alongside `$params` on this class, and the manual's own filter
/// example reads `$this->stream`. Without it a canonical filter did not compile at all:
/// "Undefined property".
fn mixed_property(name: &str) -> ClassProperty {
    let mut property = params_property();
    property.name = name.to_string();
    property.default = Some(Expr::new(ExprKind::Null, Span::dummy()));
    property
}

/// Builds the synthetic `mixed $filtername = ""` property php-src declares as `string`.
///
/// The VALUE is php's empty-string default, but the slot stays `mixed`: the runtime seeds
/// `$this->filtername` with the registered filter name by storing a boxed Mixed cell into this
/// slot, and a `string`-typed slot is a raw pointer/length pair, so typing it broke every
/// `onCreate()` that reads the name. Typing it is what a later change must fix together with
/// that seeder.
fn filtername_property() -> ClassProperty {
    let mut property = params_property();
    property.name = "filtername".to_string();
    property
}

/// Builds the synthetic public `mixed $params = ""` property inherited by
/// userspace stream-filter classes.
///
/// php-src's stub defaults `$params` to the EMPTY STRING, not null
/// (ext/standard/user_filters.stub.php), which is observable through `var_dump(new
/// php_user_filter)`.
fn params_property() -> ClassProperty {
    ClassProperty {
        name: "params".to_string(),
        visibility: Visibility::Public,
        set_visibility: None,
        type_expr: Some(TypeExpr::Named(Name::unqualified("mixed"))),
        hooks: PropertyHooks::none(),
        readonly: false,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: Some(Expr::new(
            ExprKind::StringLiteral(String::new()),
            Span::dummy(),
        )),
        span: Span::dummy(),
        attributes: Vec::new(),
    }
}
