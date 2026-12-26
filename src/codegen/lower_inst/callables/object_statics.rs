//! Purpose:
//! Builds the static methods a callable array may name through an object receiver.
//!
//! Called from:
//! - The callable-array selectors in the parent lowerer and `shared_selector`, and the
//!   `is_callable()` probe in `scope_probe`.
//!
//! Key details:
//! - PHP resolves `[$object, 'staticMethod']` through the object's class, so a target is keyed
//!   by runtime class id; `static::class` inside the method is the object's class.
//! - Through an object, a private method of the calling scope hides a method a child class
//!   declares under the same name. A class-name string has no such rule in PHP, so these rows
//!   are separate from the class-name cases.

use super::*;

/// One static method selected by an object receiver's exact class.
pub(super) struct ObjectStaticTarget {
    pub(super) class_id: u64,
    pub(super) method_name: String,
    pub(super) descriptor_label: String,
}

/// Derives the object-receiver rows from `static_cases`.
///
/// `scoped` says the cases were collected in the lexical class's scope (all of them, or only
/// those the public inventory lacks): its private methods then replace the rows they hide.
pub(super) fn object_static_targets(
    ctx: &mut FunctionContext<'_>,
    static_cases: &[callable_dispatch::RuntimeStaticMethodCallableCase],
    scoped: bool,
) -> Vec<ObjectStaticTarget> {
    let mut targets = Vec::new();
    for case in static_cases {
        // A template's written name repeats the row of the instantiation that owns it.
        let Some(info) = ctx.module.class_infos.get(&case.class_name) else { continue; };
        if scoped && scope_private_hides(ctx, &case.class_name, &case.method_name) {
            continue;
        }
        targets.push(ObjectStaticTarget {
            class_id: info.class_id,
            method_name: case.method_name.clone(),
            descriptor_label: case.case.descriptor_label.clone(),
        });
    }
    if scoped {
        push_hiding_scope_statics(ctx, &mut targets);
    }
    targets
}

/// Adds the lexical class's private static methods for child classes that redeclare the name.
fn push_hiding_scope_statics(ctx: &mut FunctionContext<'_>, targets: &mut Vec<ObjectStaticTarget>) {
    let module = ctx.module;
    let Some(scope) = ctx.lexical_class().map(str::to_owned) else { return; };
    let Some(scope_info) = module.class_infos.get(&scope) else { return; };
    let mut methods = scope_info.static_methods.iter().collect::<Vec<_>>();
    methods.sort_by(|left, right| left.0.cmp(right.0));
    let mut classes = module.class_infos.iter().collect::<Vec<_>>();
    classes.sort_by(|left, right| left.0.cmp(right.0));
    for (method_name, sig) in methods {
        let method_key = php_symbol_key(method_name);
        if !class_method_already_emitted(ctx, &scope, &method_key, true) {
            continue;
        }
        for (class_name, class_info) in &classes {
            if !scope_private_static_hides(ctx, class_name, &method_key) {
                continue;
            }
            let Some(case) = emit_static_method_case(
                ctx, (*class_name).clone(), method_name.clone(), &method_key, &scope,
                class_info.class_id, sig,
            ) else {
                continue;
            };
            targets.push(ObjectStaticTarget {
                class_id: class_info.class_id,
                method_name: method_name.clone(),
                descriptor_label: case.case.descriptor_label,
            });
        }
    }
}

/// Returns whether the lexical class's private static `method` hides `class_name`'s own method.
pub(super) fn scope_private_static_hides(
    ctx: &FunctionContext<'_>, class_name: &str, method: &str,
) -> bool {
    scope_declares_private(ctx, method, true) && redeclares_below_scope(ctx, class_name, method)
}

/// Returns whether any private method of the lexical class hides `class_name`'s own `method`.
fn scope_private_hides(ctx: &FunctionContext<'_>, class_name: &str, method: &str) -> bool {
    (scope_declares_private(ctx, method, true) || scope_declares_private(ctx, method, false))
        && redeclares_below_scope(ctx, class_name, method)
}

/// Returns whether the lexical class itself declares a private `method` of the given kind.
fn scope_declares_private(ctx: &FunctionContext<'_>, method: &str, is_static: bool) -> bool {
    let Some(scope) = ctx.lexical_class() else { return false; };
    let Some(info) = ctx.module.class_infos.get(scope) else { return false; };
    let (visibilities, declaring) = if is_static {
        (&info.static_method_visibilities, &info.static_method_declaring_classes)
    } else {
        (&info.method_visibilities, &info.method_declaring_classes)
    };
    visibilities.get(method) == Some(&Visibility::Private)
        && declaring.get(method).map(String::as_str) == Some(scope)
}

/// Returns whether `class_name` is a strict subclass of the lexical class in which `method`
/// no longer resolves to the lexical class's own declaration.
fn redeclares_below_scope(ctx: &FunctionContext<'_>, class_name: &str, method: &str) -> bool {
    ctx.lexical_class().is_some_and(|scope| {
        class_name != scope
            && super::super::method_dispatch::class_is_same_or_subclass(ctx, class_name, scope)
    }) && !inherits_lexical_private_static(ctx, class_name, method)
}
