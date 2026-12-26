//! Purpose:
//! Answers which method body PHP selects for `$receiver->method` once the receiver's runtime
//! class is known, and whether a statically typed receiver leaves that choice open.
//!
//! Called from:
//! - `crate::ir_lower::expr::callable_resolution` when a bound method callable is invoked.
//! - `crate::codegen::lower_inst::callables::receiver_targets` when one is created.
//! - `crate::types::checker::callables::first_class` for descriptor container promotion.
//!
//! Key details:
//! - A private method of the calling scope wins over a same-named method of the runtime class.
//! - Lowering and codegen share these answers, so a call is routed through the descriptor
//!   exactly when its creation dispatches on the runtime class.

use std::collections::{HashMap, HashSet};

use super::{ClassInfo, FunctionSig, InterfaceInfo};
use crate::parser::ast::Visibility;

/// The method body one runtime class runs, with the signature its ABI follows.
pub(crate) struct SelectedMethod<'a> {
    pub(crate) impl_class: &'a str,
    pub(crate) signature: &'a FunctionSig,
}

/// Returns a class-like name without PHP's optional leading namespace separator.
fn normalized(name: &str) -> &str {
    name.trim_start_matches('\\')
}

/// Returns whether `class_name` is `ancestor`, or extends or implements it at any depth.
pub(crate) fn class_is_a(
    classes: &HashMap<String, ClassInfo>,
    interfaces: &HashMap<String, InterfaceInfo>,
    class_name: &str,
    ancestor: &str,
) -> bool {
    let ancestor = normalized(ancestor);
    let mut pending = vec![normalized(class_name)];
    let mut seen = HashSet::new();
    while let Some(name) = pending.pop() {
        if name == ancestor {
            return true;
        }
        if !seen.insert(name) {
            continue;
        }
        if let Some(info) = classes.get(name) {
            pending.extend(info.parent.as_deref().map(normalized));
            pending.extend(info.interfaces.iter().map(|name| normalized(name)));
        }
        if let Some(info) = interfaces.get(name) {
            pending.extend(info.parents.iter().map(|name| normalized(name)));
        }
    }
    false
}

/// Returns the method an object of `runtime_class` runs for `method_key` called from `scope`.
///
/// PHP prefers a private method the calling scope itself declares whenever the object is an
/// instance of that scope; otherwise the runtime class's own method table answers.
pub(crate) fn method_for_runtime_class<'a>(
    classes: &'a HashMap<String, ClassInfo>,
    interfaces: &HashMap<String, InterfaceInfo>,
    runtime_class: &str,
    method_key: &str,
    scope: Option<&str>,
) -> Option<SelectedMethod<'a>> {
    let select = |class_name: &str| {
        let (name, info) = classes.get_key_value(normalized(class_name))?;
        Some(SelectedMethod {
            impl_class: info.method_impl_classes.get(method_key).unwrap_or(name),
            signature: info.methods.get(method_key)?,
        })
    };
    if let Some(scope) = scope.map(normalized) {
        let declares_private = classes.get(scope).is_some_and(|info| {
            info.method_visibilities.get(method_key) == Some(&Visibility::Private)
                && info.method_declaring_classes.get(method_key).is_some_and(|owner| owner == scope)
        });
        if declares_private && class_is_a(classes, interfaces, runtime_class, scope) {
            return select(scope);
        }
    }
    select(runtime_class)
}

/// Returns every instantiable class an object typed `static_type` can have, ordered by class id.
pub(crate) fn runtime_classes_of<'a>(
    classes: &'a HashMap<String, ClassInfo>,
    interfaces: &HashMap<String, InterfaceInfo>,
    static_type: &str,
) -> Vec<(&'a str, &'a ClassInfo)> {
    let mut found = classes
        .iter()
        .filter(|(name, info)| {
            !info.is_abstract && class_is_a(classes, interfaces, name, static_type)
        })
        .map(|(name, info)| (name.as_str(), info))
        .collect::<Vec<_>>();
    found.sort_by_key(|(_, info)| info.class_id);
    found
}

/// Returns whether an object typed `static_type` can run a body other than the one its static
/// type names. An interface names no body, so it always leaves the choice to the runtime class.
pub(crate) fn runtime_class_selects_method(
    classes: &HashMap<String, ClassInfo>,
    interfaces: &HashMap<String, InterfaceInfo>,
    static_type: &str,
    method_key: &str,
    scope: Option<&str>,
) -> bool {
    let Some(default) =
        method_for_runtime_class(classes, interfaces, static_type, method_key, scope)
    else {
        return true;
    };
    runtime_classes_of(classes, interfaces, static_type).iter().any(|(class_name, _)| {
        method_for_runtime_class(classes, interfaces, class_name, method_key, scope)
            .is_some_and(|selected| selected.impl_class != default.impl_class)
    })
}

/// Returns whether a private method of `scope` wins over the method `static_type` itself names.
pub(crate) fn scope_private_shadows(
    classes: &HashMap<String, ClassInfo>,
    interfaces: &HashMap<String, InterfaceInfo>,
    static_type: &str,
    method_key: &str,
    scope: Option<&str>,
) -> bool {
    let selected = |scope| {
        method_for_runtime_class(classes, interfaces, static_type, method_key, scope)
            .map(|selected| selected.impl_class)
    };
    selected(scope) != selected(None)
}

/// Returns every class and interface whose `method_key` shares one overridable method contract
/// with `type_name`: the types linked to it through inheritance steps that all declare it.
///
/// A virtual call through any of them can reach any other's body, so they must agree on a
/// change to the method's argument storage.
pub(crate) fn method_family(
    classes: &HashMap<String, ClassInfo>,
    interfaces: &HashMap<String, InterfaceInfo>,
    type_name: &str,
    method_key: &str,
) -> HashSet<String> {
    let declares = |name: &str| {
        classes.get(name).is_some_and(|info| info.methods.contains_key(method_key))
            || interfaces.get(name).is_some_and(|info| info.methods.contains_key(method_key))
    };
    let mut links: HashMap<&str, Vec<&str>> = HashMap::new();
    let class_links = classes.iter().flat_map(|(name, info)| {
        info.parent.iter().chain(&info.interfaces).map(move |base| (name.as_str(), base.as_str()))
    });
    let interface_links = interfaces.iter().flat_map(|(name, info)| {
        info.parents.iter().map(move |base| (name.as_str(), base.as_str()))
    });
    for (name, base) in class_links.chain(interface_links) {
        let base = normalized(base);
        if declares(name) && declares(base) {
            links.entry(name).or_default().push(base);
            links.entry(base).or_default().push(name);
        }
    }
    let mut family = HashSet::new();
    let mut pending = vec![normalized(type_name)];
    while let Some(name) = pending.pop() {
        if family.insert(name.to_string()) {
            pending.extend(links.get(name).into_iter().flatten());
        }
    }
    family
}
