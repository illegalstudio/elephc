//! Purpose:
//! Decides when a declared class-like boundary (return, parameter or typed property) accepts a
//! `mixed` or wider-object value at compile time and leaves PHP's instance check to run time.
//!
//! Called from:
//! - The checker's return, parameter-binding and property-assignment compatibility checks.
//! - EIR return and argument coercion, which emit the matching runtime check.
//! - The optimizer's return-boundary throw facts.
//!
//! Key details:
//! - The checker and EIR lowering MUST agree: every boundary the checker admits through
//!   `runtime_object_boundary` is guarded by lowering, so a non-object never reaches storage
//!   whose ABI expects an object pointer.
//! - Targets are classes, interfaces, `object`, and unions of those with `null`. A union with a
//!   scalar member, and `callable`, keep their existing rules.
//! - `Closure` shares `PhpType::Callable` with a `callable(T): U` signature hint, which accepts
//!   any callable, so it is a target only where the declared hint names it
//!   (`hint_names_closure`). A value declared `callable` is then one more checked source.
//! - Sources are boxed: `mixed`, or a union that names the bare `object` type (`object|null`).
//!   A union of named classes keeps the static rules, which already prove it or refuse it.
//! - A by-value PARAMETER additionally accepts PHP's `array` contract as a member (`array`,
//!   `?array`, `array|A|null`): `declared_param_boundary`. Its storage is the boxed
//!   packed-or-hash payload, so the checked value is bound unchanged. A written `array<T>`,
//!   and the raw `Array(Mixed)` of a compiler-synthesized `array` hint, are storage contracts
//!   and stay outside. Returns and typed properties keep the class-only boundary.

use super::{ClassInfo, FunctionSig, PhpType};
use crate::parser::ast::TypeExpr;

/// The class name a `Closure` declaration contributes to an accept set.
const CLOSURE_CLASS: &str = "Closure";

/// The members a declared class-like boundary accepts at run time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectBoundary {
    /// Accepted class or interface names; the empty name stands for PHP `object`.
    pub(crate) classes: Vec<String>,
    /// Whether the declaration admits `null`.
    pub(crate) nullable: bool,
    /// Whether the declaration admits a PHP `array` (parameters and returns only, see
    /// [`declared_param_boundary`]).
    pub(crate) array: bool,
}

impl ObjectBoundary {
    /// Returns whether the checker records each argument bound to this accept set, because the
    /// optimizer reads no entry check from the parameter's type alone: a statically typed
    /// `array` or closure always passes it.
    pub(crate) fn recorded_per_argument(&self) -> bool {
        self.array || self.classes.iter().any(|class| class == CLOSURE_CLASS)
    }
}

/// Returns the runtime accept set of a class-like declaration, or `None` for any other type.
pub(crate) fn declared_object_boundary(expected: &PhpType) -> Option<ObjectBoundary> {
    class_boundary(expected, false)
}

/// The accept set of a class-like declaration. `closure` tells that the declared hint names
/// `Closure`, which makes a `PhpType::Callable` member that class.
fn class_boundary(expected: &PhpType, closure: bool) -> Option<ObjectBoundary> {
    match expected {
        PhpType::Object(class) => {
            Some(ObjectBoundary { classes: vec![class.clone()], nullable: false, array: false })
        }
        PhpType::Callable if closure => Some(ObjectBoundary {
            classes: vec![CLOSURE_CLASS.to_string()], nullable: false, array: false,
        }),
        PhpType::Union(members) => {
            let mut classes = Vec::new();
            let mut nullable = false;
            for member in members {
                match member {
                    PhpType::Object(class) => classes.push(class.clone()),
                    PhpType::Callable if closure => classes.push(CLOSURE_CLASS.to_string()),
                    PhpType::Void => nullable = true,
                    _ => return None,
                }
            }
            (!classes.is_empty()).then_some(ObjectBoundary { classes, nullable, array: false })
        }
        _ => None,
    }
}

/// Returns the runtime accept set of a by-value parameter or return declaration: a class-like
/// declaration ([`declared_object_boundary`]) or one that also names PHP's `array`, or
/// `iterable`, which is `Traversable|array`.
///
/// `array` is recognized only as the boxed contract `PhpType::php_array()`, alone or flattened
/// into a union with classes and `null`. A lone `Array(_)` or `AssocArray` member is a storage
/// layout the callee reads raw, which a runtime tag test cannot establish.
pub(crate) fn declared_param_boundary(expected: &PhpType) -> Option<ObjectBoundary> {
    param_boundary(expected, false)
}

/// [`declared_param_boundary`] with the `Closure` rule of [`class_boundary`].
fn param_boundary(expected: &PhpType, closure: bool) -> Option<ObjectBoundary> {
    if let Some(boundary) = class_boundary(expected, closure) {
        return Some(boundary);
    }
    let members = match expected {
        PhpType::Union(members) => members.as_slice(),
        PhpType::Iterable => std::slice::from_ref(expected),
        _ => return None,
    };
    let mut classes = Vec::new();
    let mut nullable = false;
    let (mut packed, mut hash) = (false, false);
    for member in members {
        match member {
            PhpType::Object(class) => classes.push(class.clone()),
            PhpType::Callable if closure => classes.push(CLOSURE_CLASS.to_string()),
            PhpType::Void => nullable = true,
            PhpType::Array(value) if **value == PhpType::Mixed => packed = true,
            PhpType::AssocArray { key, value }
                if **key == PhpType::Mixed && **value == PhpType::Mixed =>
            {
                hash = true;
            }
            PhpType::Iterable => {
                classes.push("Traversable".to_string());
                packed = true;
                hash = true;
            }
            nested if nested.is_php_array() => {
                packed = true;
                hash = true;
            }
            _ => return None,
        }
    }
    (packed && hash).then_some(ObjectBoundary { classes, nullable, array: true })
}

/// Returns the runtime accept set of an `iterable` or `?iterable` parameter: any array or
/// `Traversable`, and `null` for the nullable form.
pub(crate) fn iterable_param_boundary(expected: &PhpType) -> Option<ObjectBoundary> {
    let nullable = match expected {
        PhpType::Iterable => false,
        PhpType::Union(members)
            if members.contains(&PhpType::Iterable)
                && members.iter().all(|member| matches!(member, PhpType::Iterable | PhpType::Void)) =>
        {
            members.contains(&PhpType::Void)
        }
        _ => return None,
    };
    Some(ObjectBoundary { classes: vec!["Traversable".into()], nullable, array: true })
}

/// Returns the values a parameter declared `declared` accepts among those a raw `iterable` slot
/// can hold: arrays, `null` and objects other than closures. The slot keeps no tag, so a scalar
/// the parameter accepts is left out. An undeclared or `mixed` parameter accepts all of them.
pub(crate) fn iterable_slot_boundary(declared: Option<&PhpType>) -> ObjectBoundary {
    let any = ObjectBoundary { classes: vec![String::new()], nullable: true, array: true };
    let members = match declared {
        None | Some(PhpType::Mixed) => return any,
        Some(PhpType::Union(members)) => members.as_slice(),
        Some(single) => std::slice::from_ref(single),
    };
    let held = members.iter().filter(|member| {
        matches!(member, PhpType::Iterable | PhpType::Object(_) | PhpType::Void
            | PhpType::Array(_) | PhpType::AssocArray { .. }) || member.is_php_array()
    }).cloned().collect();
    declared_param_boundary(&PhpType::Union(held))
        .unwrap_or(ObjectBoundary { classes: vec![], nullable: false, array: true })
}

/// Returns whether a declared hint names the `Closure` class, alone or as a member of a
/// nullable or union type. A `callable(T): U` member shares its representation, so a union
/// with one names no `Closure` that could be told apart.
pub(crate) fn hint_names_closure(hint: &TypeExpr) -> bool {
    match hint {
        TypeExpr::Named(name) => {
            name.as_str().trim_start_matches('\\').eq_ignore_ascii_case(CLOSURE_CLASS)
        }
        TypeExpr::Nullable(inner) => hint_names_closure(inner),
        TypeExpr::Union(members) => {
            members.iter().any(hint_names_closure)
                && !members.iter().any(|member| matches!(member, TypeExpr::CallableSig { .. }))
        }
        _ => false,
    }
}

/// Returns the accept set of a return declared by a hint that names `Closure`.
pub(crate) fn closure_return_boundary(expected: &PhpType) -> Option<ObjectBoundary> {
    param_boundary(expected, true)
}

/// Returns the accept set of static property `property` of `class` when its source hint names
/// `Closure` (`ClassInfo::closure_static_properties`). A `callable(T): U` property has the same
/// type and accepts every callable, so it has none.
pub(crate) fn closure_property_boundary(
    class: &ClassInfo, property: &str, declared: &PhpType,
) -> Option<ObjectBoundary> {
    class.closure_static_properties.contains(property)
        .then(|| class_boundary(declared, true)).flatten()
}

/// Returns the accept set of a parameter `expected` whose source hint is `hint`, when that
/// hint names `Closure`.
pub(crate) fn closure_param_boundary(
    expected: &PhpType, hint: Option<&TypeExpr>,
) -> Option<ObjectBoundary> {
    hint.is_some_and(hint_names_closure).then(|| param_boundary(expected, true)).flatten()
}

/// Returns the runtime accept set of parameter `index` of `sig`, reading its source hint when
/// it names `Closure`.
pub(crate) fn signature_param_boundary(sig: &FunctionSig, index: usize) -> Option<ObjectBoundary> {
    let (_, expected) = sig.params.get(index)?;
    let hint = sig.param_type_exprs.get(index).and_then(Option::as_ref);
    closure_param_boundary(expected, hint).or_else(|| declared_param_boundary(expected))
}

/// Returns whether a source may reach a `Closure` declaration behind a runtime check: a value
/// declared `callable` (alone or in a union), or any source of a class-like boundary.
pub(crate) fn runtime_checked_closure_source(actual: &PhpType) -> bool {
    actual.declares_callable() || runtime_checked_object_source(actual)
}

/// Returns whether a boxed value of static type `actual` is known to be a `Closure`, or `null`
/// where the checker already excluded it.
pub(crate) fn proven_closure_source(actual: &PhpType) -> bool {
    match actual {
        PhpType::Callable => true,
        PhpType::Union(members) => {
            members.contains(&PhpType::Callable)
                && members.iter().all(|member|
                    matches!(member, PhpType::Callable | PhpType::Void | PhpType::Never))
        }
        _ => false,
    }
}

/// Returns whether a value of type `actual` is checked at run time by a class-like, `array` or
/// `iterable` return; `closure` tells that the declared hint names `Closure`.
///
/// EIR lowering and the optimizer's throw facts both decide through this predicate, so a return
/// that can throw is never treated as one that cannot. A `Closure` return checks
/// every boxed value not proven to be one: the box can hold the string, array or invokable
/// object a value declared `callable` was given.
pub(crate) fn runtime_checked_return_source(closure: bool, actual: &PhpType) -> bool {
    if closure {
        actual.codegen_repr() == PhpType::Mixed && !proven_closure_source(actual)
    } else {
        runtime_checked_object_source(actual)
    }
}

/// Returns whether a source type is one whose class only a runtime check can establish.
pub(crate) fn runtime_checked_object_source(actual: &PhpType) -> bool {
    match actual {
        PhpType::Mixed => true,
        PhpType::Union(members) => {
            members.iter().any(|member| matches!(member, PhpType::Object(class) if class.is_empty()))
                && members.iter().all(|member| matches!(member, PhpType::Object(_) | PhpType::Void))
        }
        _ => false,
    }
}

/// Returns the runtime check a `mixed` or wider-object `actual` needs at an `expected` boundary.
pub(crate) fn runtime_object_boundary(expected: &PhpType, actual: &PhpType) -> Option<ObjectBoundary> {
    if !runtime_checked_object_source(actual) {
        return None;
    }
    declared_object_boundary(expected)
}

/// Returns the runtime check a `mixed` or wider-object `actual` needs when it is bound to a
/// by-value parameter declared `expected`, or returned from a function declared so.
pub(crate) fn runtime_param_boundary(expected: &PhpType, actual: &PhpType) -> Option<ObjectBoundary> {
    if !runtime_checked_object_source(actual) {
        return None;
    }
    declared_param_boundary(expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies classes, `object` and nullable class unions are boundaries; scalars are not.
    #[test]
    fn declared_object_boundary_accepts_class_like_declarations_only() {
        let class = PhpType::Object("Timer".into());
        assert_eq!(
            declared_object_boundary(&PhpType::Union(vec![class.clone(), PhpType::Void])),
            Some(ObjectBoundary { classes: vec!["Timer".into()], nullable: true, array: false })
        );
        assert_eq!(
            declared_object_boundary(&PhpType::Object(String::new())),
            Some(ObjectBoundary { classes: vec![String::new()], nullable: false, array: false })
        );
        for rejected in [
            PhpType::Union(vec![class.clone(), PhpType::Int]),
            PhpType::Union(vec![PhpType::Void]),
            PhpType::Callable,
            PhpType::Mixed,
            PhpType::php_array(),
        ] {
            assert_eq!(declared_object_boundary(&rejected), None, "{rejected:?}");
        }
    }

    /// Verifies which sources a checked return tests: `mixed` and `object|null` everywhere, and a
    /// value declared `callable` only where the hint names `Closure`.
    #[test]
    fn runtime_checked_return_source_follows_the_declared_hint() {
        let object_or_null = PhpType::Union(vec![PhpType::Object(String::new()), PhpType::Void]);
        for closure in [false, true] {
            assert!(runtime_checked_return_source(closure, &PhpType::Mixed));
            assert!(runtime_checked_return_source(closure, &object_or_null));
            assert!(!runtime_checked_return_source(closure, &PhpType::Callable));
        }
        assert!(runtime_checked_return_source(true, &PhpType::DeclaredCallable));
        assert!(!runtime_checked_return_source(false, &PhpType::DeclaredCallable));
    }

    /// Verifies a by-value parameter also accepts PHP's boxed `array` contract, alone or in a
    /// union with classes and `null`, and refuses raw array layouts and scalar members.
    #[test]
    fn declared_param_boundary_adds_the_boxed_array_contract() {
        let class = PhpType::Object("Timer".into());
        let packed = PhpType::Array(Box::new(PhpType::Mixed));
        let hash = PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(PhpType::Mixed),
        };
        assert_eq!(
            declared_param_boundary(&PhpType::php_array()),
            Some(ObjectBoundary { classes: vec![], nullable: false, array: true })
        );
        assert_eq!(
            declared_param_boundary(&PhpType::Union(vec![packed.clone(), hash.clone(), PhpType::Void])),
            Some(ObjectBoundary { classes: vec![], nullable: true, array: true })
        );
        assert_eq!(
            declared_param_boundary(&PhpType::Union(vec![class.clone(), PhpType::php_array(), PhpType::Void])),
            Some(ObjectBoundary { classes: vec!["Timer".into()], nullable: true, array: true })
        );
        assert_eq!(
            declared_param_boundary(&class),
            Some(ObjectBoundary { classes: vec!["Timer".into()], nullable: false, array: false })
        );
        for rejected in [
            packed.clone(),
            hash.clone(),
            PhpType::Array(Box::new(PhpType::Int)),
            PhpType::Union(vec![packed.clone(), PhpType::Void]),
            PhpType::Union(vec![packed, hash, PhpType::Str]),
            PhpType::Mixed,
        ] {
            assert_eq!(declared_param_boundary(&rejected), None, "{rejected:?}");
        }
        let iterable = |nullable| Some(ObjectBoundary {
            classes: vec!["Traversable".into()], nullable, array: true,
        });
        assert_eq!(declared_param_boundary(&PhpType::Iterable), iterable(false));
        assert_eq!(
            declared_param_boundary(&PhpType::Union(vec![PhpType::Iterable, PhpType::Void])),
            iterable(true)
        );
        assert!(runtime_param_boundary(&PhpType::php_array(), &PhpType::Mixed).is_some());
        assert!(runtime_param_boundary(&PhpType::php_array(), &PhpType::Int).is_none());
    }

    /// Verifies an `iterable` slot admits what the parameter accepts minus the values the slot
    /// cannot hold.
    #[test]
    fn iterable_slot_boundary_drops_untagged_members() {
        let any = ObjectBoundary { classes: vec![String::new()], nullable: true, array: true };
        assert_eq!(iterable_slot_boundary(None), any);
        assert_eq!(iterable_slot_boundary(Some(&PhpType::Mixed)), any);
        let iterable = |nullable| ObjectBoundary {
            classes: vec!["Traversable".into()], nullable, array: true,
        };
        let union = |members: &[PhpType]| PhpType::Union(members.to_vec());
        assert_eq!(
            iterable_slot_boundary(Some(&union(&[PhpType::Iterable, PhpType::Int]))),
            iterable(false)
        );
        assert_eq!(
            iterable_slot_boundary(Some(&union(&[PhpType::Iterable, PhpType::Str, PhpType::Void]))),
            iterable(true)
        );
    }

    /// Verifies a `Closure` hint adds the class to the accept set, that a `callable(T): U` hint
    /// of the same representation does not, and which sources earn the check.
    #[test]
    fn closure_boundary_follows_the_declared_hint() {
        let named = |name: &str| TypeExpr::Named(crate::names::Name::unqualified(name));
        let signature = TypeExpr::CallableSig { params: vec![], ret: Box::new(TypeExpr::Int) };
        let closure = Some(ObjectBoundary {
            classes: vec!["Closure".into()], nullable: false, array: false,
        });
        assert_eq!(closure_param_boundary(&PhpType::Callable, Some(&named("closure"))), closure);
        assert_eq!(closure_return_boundary(&PhpType::Callable), closure);
        assert_eq!(closure_param_boundary(&PhpType::Callable, Some(&signature)), None);
        assert_eq!(closure_param_boundary(&PhpType::Callable, None), None);
        assert_eq!(
            closure_param_boundary(
                &PhpType::Union(vec![PhpType::Void, PhpType::Callable]),
                Some(&TypeExpr::Nullable(Box::new(named("Closure")))),
            ),
            Some(ObjectBoundary { classes: vec!["Closure".into()], nullable: true, array: false })
        );
        assert_eq!(
            closure_param_boundary(
                &PhpType::Union(vec![PhpType::Callable, PhpType::Str]),
                Some(&TypeExpr::Union(vec![named("Closure"), TypeExpr::Str])),
            ),
            None
        );
        let nullable_callable = PhpType::Union(vec![PhpType::DeclaredCallable, PhpType::Void]);
        assert!(runtime_checked_closure_source(&PhpType::DeclaredCallable));
        assert!(runtime_checked_closure_source(&nullable_callable));
        assert!(runtime_checked_closure_source(&PhpType::Mixed));
        assert!(!runtime_checked_closure_source(&PhpType::Str));
        assert!(proven_closure_source(&PhpType::Union(vec![PhpType::Callable, PhpType::Void])));
        assert!(!proven_closure_source(&nullable_callable));
    }

    /// Verifies only `mixed` and unions naming the bare `object` type earn the runtime check.
    #[test]
    fn runtime_checked_sources_are_mixed_or_wider_objects() {
        let target = PhpType::Object("Fiber".into());
        let object_or_null = PhpType::Union(vec![PhpType::Object(String::new()), PhpType::Void]);
        assert!(runtime_object_boundary(&target, &PhpType::Mixed).is_some());
        assert!(runtime_object_boundary(&target, &object_or_null).is_some());
        for static_source in [
            PhpType::Union(vec![PhpType::Object("Fiber".into()), PhpType::Void]),
            PhpType::Union(vec![PhpType::Object(String::new()), PhpType::Int]),
            PhpType::Object(String::new()),
            PhpType::Int,
        ] {
            assert!(runtime_object_boundary(&target, &static_source).is_none(), "{static_source:?}");
        }
    }
}
