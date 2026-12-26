//! Purpose:
//! Resolves which implementation a receiver-bound method callable selects for each class its
//! receiver can have at run time.
//!
//! Called from:
//! - `crate::ir_lower::expr` to decide whether a `$o->m(...)` callable has one known method.
//! - `crate::codegen::lower_inst::callable_descriptors` and the static callback binding to
//!   build one descriptor per selectable implementation.
//!
//! Key details:
//! - A private method of the lexical scope shadows a descendant's method of the same name.
//! - Generic variance can change an instantiation without an inheritance edge, so siblings of
//!   a variable instantiation count as possible receivers.

use std::collections::HashMap;

use super::{class_inherits_from, ClassInfo};
use crate::names::php_symbol_key;
use crate::parser::ast::Visibility;
use crate::types::FunctionSig;

/// The method one runtime class selects for a name looked up from a lexical scope.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SelectedInstanceMethod<'a> {
    /// Class whose metadata describes the method: the receiver's class or the lexical scope.
    pub(crate) owner: &'a str,
    /// Class whose compiled body runs.
    pub(crate) impl_class: &'a str,
    /// Signature that binds the call's arguments.
    pub(crate) signature: &'a FunctionSig,
}

/// Resolves the method an object of exactly `class_name` selects from `scope`.
///
/// As in php-src, a private method declared by the calling scope wins over the method of the
/// same name in the receiver's class when that class descends from the scope. Returns `None`
/// when the class is unknown or does not have the method.
pub(crate) fn select_instance_method<'a>(
    classes: &'a HashMap<String, ClassInfo>,
    class_name: &str,
    method_key: &str,
    scope: Option<&str>,
) -> Option<SelectedInstanceMethod<'a>> {
    let class_name = class_name.trim_start_matches('\\');
    let scoped_private = scope
        .map(|scope| scope.trim_start_matches('\\'))
        .filter(|scope| {
            classes.get(*scope).is_some_and(|info| {
                info.method_visibilities.get(method_key) == Some(&Visibility::Private)
                    && info
                        .method_declaring_classes
                        .get(method_key)
                        .is_none_or(|owner| owner.trim_start_matches('\\') == *scope)
            }) && (*scope == class_name || class_inherits_from(classes, class_name, scope))
        });
    let (owner, info) = classes.get_key_value(scoped_private.unwrap_or(class_name))?;
    Some(SelectedInstanceMethod {
        owner,
        // Codegen trims `method_impl_classes` to emitted bodies; the declaring class still
        // tells an inherited method from an override.
        impl_class: info
            .method_impl_classes
            .get(method_key)
            .or_else(|| info.method_declaring_classes.get(method_key))
            .map_or(owner.as_str(), |class| class.trim_start_matches('\\')),
        signature: info.methods.get(method_key)?,
    })
}

/// Lists, ordered by class name, the instantiable classes an object typed `static_class` can
/// have whose method differs from the one `static_class` itself selects from `scope`.
///
/// An empty list means the callable always runs the statically selected method. An interface
/// or abstract method has no implementation of its own, so every implementor is listed.
pub(crate) fn instance_method_overrides<'a>(
    classes: &'a HashMap<String, ClassInfo>,
    static_class: &str,
    method_key: &str,
    scope: Option<&str>,
) -> Vec<(&'a str, SelectedInstanceMethod<'a>)> {
    let static_class = static_class.trim_start_matches('\\');
    let default = select_instance_method(classes, static_class, method_key, scope)
        .filter(|selected| {
            !classes
                .get(selected.owner)
                .is_some_and(|info| info.abstract_methods.contains(method_key))
        })
        .map(|selected| selected.impl_class);
    let mut overrides = classes
        .iter()
        .filter(|(name, info)| {
            !info.is_abstract && class_accepts_receiver(classes, name, static_class)
        })
        .filter_map(|(name, _)| {
            let selected = select_instance_method(classes, name, method_key, scope)?;
            (Some(selected.impl_class) != default).then_some((name.as_str(), selected))
        })
        .collect::<Vec<_>>();
    overrides.sort_by_key(|(name, _)| *name);
    overrides
}

/// Lists the classes whose `method_key` a callable bound to a `static_class` receiver can run.
///
/// Includes the calling scope when its private method can win over the receiver's method.
pub(crate) fn instance_method_receiver_classes(
    classes: &HashMap<String, ClassInfo>,
    static_class: &str,
    method_key: &str,
    scope: Option<&str>,
) -> Vec<String> {
    let static_class = static_class.trim_start_matches('\\');
    let mut receivers = classes
        .keys()
        .filter(|name| class_accepts_receiver(classes, name, static_class))
        .cloned()
        .collect::<Vec<_>>();
    let scope = scope.map(|scope| scope.trim_start_matches('\\')).filter(|scope| {
        classes.get(*scope).and_then(|info| info.method_visibilities.get(method_key))
            == Some(&Visibility::Private)
    });
    receivers.extend(scope.map(str::to_string));
    receivers
}

/// Returns whether an object of class `class_name` satisfies the receiver type `static_class`.
fn class_accepts_receiver(
    classes: &HashMap<String, ClassInfo>,
    class_name: &str,
    static_class: &str,
) -> bool {
    let static_key = php_symbol_key(static_class);
    let template = (!crate::generics::dispatch::has_fixed_instantiation(static_class))
        .then(|| static_class.split('<').next().map(php_symbol_key))
        .flatten();
    let accepts = |candidate: &str| {
        let candidate = candidate.trim_start_matches('\\');
        php_symbol_key(candidate) == static_key
            || template.as_deref().is_some_and(|template| {
                candidate
                    .split_once('<')
                    .is_some_and(|(base, _)| php_symbol_key(base) == template)
            })
    };
    let mut current = Some(class_name);
    let mut seen = std::collections::HashSet::new();
    while let Some(name) = current {
        let name = name.trim_start_matches('\\');
        if !seen.insert(name) {
            return false;
        }
        if accepts(name) {
            return true;
        }
        let Some(info) = classes.get(name) else {
            return false;
        };
        if info.interfaces.iter().any(|interface| accepts(interface)) {
            return true;
        }
        current = info.parent.as_deref();
    }
    false
}
