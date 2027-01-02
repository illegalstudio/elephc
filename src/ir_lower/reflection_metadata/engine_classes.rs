//! Purpose:
//! Gives the internal classes and functions elephc provides the declarations PHP's engine reports.
//!
//! Called from:
//! - `super::classes` before it builds the record of an internal class-like.
//! - `super::internals` and `super::callables` for internal functions.
//!
//! Key details:
//! - The compiler injects these classes with the members, types and order its own code needs;
//!   `shared/reflection/engine.data` holds what php-src declares, as PHP class bodies.
//! - Only a member the compiled class has is listed: everything reflected can be used. A class
//!   php-src's own build does not load keeps the compiler's declaration.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::names::php_symbol_key;
use crate::parser::ast::{Attribute, ClassConst, ClassMethod, ClassProperty, Expr, ExprKind, StmtKind};
use crate::span::Span;

/// The snapshot `shared/reflection/generate.php` writes.
const CLASSES: &str = include_str!("../../../shared/reflection/engine.data");

/// `ReflectionClass::IS_FINAL`.
const FINAL: i64 = 32;

/// What the engine declares for one class, or for one function.
struct EngineClass {
    /// `ReflectionClass::getModifiers()`.
    modifiers: i64,
    /// Every interface, in the order `getInterfaceNames()` lists them; a function's extension.
    interfaces: Vec<&'static str>,
    /// The constants the class itself declares.
    constants: Vec<&'static str>,
    /// The properties and methods as a PHP class body.
    body: &'static str,
}

/// Returns the snapshot, keyed by folded class name; a function is its folded name and `()`.
fn classes() -> &'static HashMap<String, EngineClass> {
    static TABLE: OnceLock<HashMap<String, EngineClass>> = OnceLock::new();
    TABLE.get_or_init(|| {
        CLASSES
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let name = php_symbol_key(fields.next()?);
                let modifiers = fields.next()?.parse().ok()?;
                // A line ends at its last field that has a value.
                let mut field = || fields.next().unwrap_or_default();
                let list = |names: &'static str| names.split(',').filter(|name| !name.is_empty()).collect();
                let (interfaces, constants) = (list(field()), list(field()));
                Some((name, EngineClass { modifiers, interfaces, constants, body: field() }))
            })
            .collect()
    })
}

/// Returns the interfaces of an internal class in the engine's order.
pub(super) fn interfaces(class: &str) -> Option<&'static [&'static str]> {
    classes().get(&php_symbol_key(class)).map(|class| class.interfaces.as_slice())
}

/// Returns the modifier bits of an internal class; `ReflectionConstant` was final before PHP 8.5.
pub(super) fn modifiers(class: &str) -> Option<i64> {
    let reopened = class == "ReflectionConstant"
        && crate::codegen_support::compile_php_version() < elephc_builtin_contract::PhpVersion::Php85;
    let last = if reopened { FINAL } else { 0 };
    classes().get(&php_symbol_key(class)).map(|class| class.modifiers | last)
}

/// Replaces the members of an internal class by the engine's declarations of them.
///
/// Hook accessors keep their place at the end: the engine does not count them as methods.
pub(super) fn declare_members(
    class: &str,
    constants: &mut Vec<ClassConst>,
    properties: &mut Vec<ClassProperty>,
    methods: &mut Vec<ClassMethod>,
) {
    let Some(engine) = classes().get(&php_symbol_key(class)) else { return };
    let place = |constant: &ClassConst| engine.constants.iter().position(|name| *name == constant.name);
    constants.retain(|constant| place(constant).is_some());
    constants.sort_by_key(place);
    let (declared_properties, declared_methods) = parse_members(engine.body);
    let mut own: Vec<Option<ClassProperty>> = std::mem::take(properties).into_iter().map(Some).collect();
    for declared in declared_properties {
        let found = own
            .iter_mut()
            .find(|property| property.as_ref().is_some_and(|property| property.name == declared.name))
            .and_then(Option::take);
        if let Some(found) = found {
            properties.push(ClassProperty {
                visibility: declared.visibility,
                type_expr: declared.type_expr,
                default: declared.default,
                ..found
            });
        }
    }
    let mut own: Vec<Option<ClassMethod>> = std::mem::take(methods).into_iter().map(Some).collect();
    for declared in declared_methods {
        let found = own
            .iter_mut()
            .find(|method| method.as_ref().is_some_and(|method| method.name.eq_ignore_ascii_case(&declared.name)))
            .and_then(Option::take);
        if let Some(found) = found {
            methods.push(ClassMethod {
                name: declared.name,
                visibility: declared.visibility,
                is_final: declared.is_final,
                params: declared.params,
                param_attributes: declared.param_attributes,
                variadic: declared.variadic,
                variadic_by_ref: declared.variadic_by_ref,
                variadic_type: declared.variadic_type,
                return_type: declared.return_type,
                attributes: declared.attributes,
                ..found
            });
        }
    }
    // PHP 8.0 declares `isStatic()` in `ReflectionMethod`, not in the class both reflectors extend.
    let moved = |method: &ClassMethod| class == "ReflectionMethod" && method.name == "isStatic";
    methods.extend(
        own.into_iter()
            .flatten()
            .filter(|method| method.name.starts_with('$') || method.name.contains("::") || moved(method)),
    );
}

/// Returns the engine's declaration of an internal function and its extension.
pub(super) fn function(name: &str) -> Option<(ClassMethod, &'static str)> {
    let declared = classes().get(&format!("{}()", php_symbol_key(name)))?;
    let method = parse_members(declared.body).1.pop()?;
    Some((method, declared.interfaces.first()?))
}

/// Returns whether an attribute of the snapshot applies to the compiled PHP profile.
fn applies_to_profile(attribute: &Attribute) -> bool {
    let first = match attribute.name.as_canonical().trim_start_matches('\\') {
        "NoDiscard" => "8.5",
        "SensitiveParameter" => "8.2",
        "Deprecated" => attribute
            .args
            .iter()
            .find_map(|arg| match &arg.kind {
                ExprKind::NamedArg { name, value } if name == "since" => match &value.kind {
                    ExprKind::StringLiteral(since) => Some(since.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or_default(),
        _ => return true,
    };
    crate::codegen_support::compile_php_version().as_str() >= first
}

/// Parses the properties and methods of one snapshot body.
fn parse_members(body: &str) -> (Vec<ClassProperty>, Vec<ClassMethod>) {
    let source = format!("<?php class C {{ {body} }}");
    let Ok(tokens) = crate::lexer::tokenize(&source) else { return Default::default() };
    let class = crate::parser::parse(&tokens).ok().and_then(|program| program.into_iter().next()).map(|stmt| stmt.kind);
    let Some(StmtKind::ClassDecl { properties, mut methods, .. }) = class else { return Default::default() };
    for method in &mut methods {
        for groups in std::iter::once(&mut method.attributes).chain(&mut method.param_attributes) {
            groups.iter_mut().for_each(|group| group.attributes.retain(applies_to_profile));
        }
    }
    let name_at = |span: Span| tokens.iter().find(|(_, meta)| meta.span.col == span.col).and_then(|(token, _)| token.constant_name());
    for default in methods.iter_mut().flat_map(|method| &mut method.params).filter_map(|param| param.2.as_mut()) {
        let restored = super::named_constants::restore(default, &name_at);
        // The snapshot's positions mean nothing in the program.
        *default = Expr::new(restored.kind, Span::dummy());
    }
    (properties, methods)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies every class body of the snapshot parses into the methods it spells.
    #[test]
    fn every_snapshot_body_parses() {
        for (name, class) in classes() {
            let (properties, methods) = parse_members(class.body);
            assert_eq!(methods.len(), class.body.matches("function ").count(), "{name}");
            assert_eq!(properties.is_empty(), !class.body.split("function ").next().unwrap().contains(';'), "{name}");
        }
    }

    /// Verifies the engine's order and signature replace the compiler's, for its own methods only.
    #[test]
    fn declared_methods_follow_the_engine() {
        let (mut properties, mut methods) = parse_members(
            "public $hidden; public function next(): void {} public function key() {} public function current() {} public function __elephc_x() {}",
        );
        declare_members("iterator", &mut Vec::new(), &mut properties, &mut methods);
        assert!(properties.is_empty());
        let names: Vec<_> = methods.iter().map(|method| method.name.as_str()).collect();
        assert_eq!(names, ["current", "next", "key"]);
        assert!(methods[0].return_type.is_some());
        assert!(function("strftime").unwrap().0.attributes[0].attributes[0].args.len() == 2);
        assert!(function("ARRAY_PUSH").unwrap().0.params[0].3);
        assert_eq!(modifiers("Closure"), Some(32));
        assert_eq!(interfaces("ArrayIterator").unwrap()[0], "SeekableIterator");
    }
}
