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
//! - Sources are boxed: `mixed`, or a union that names the bare `object` type (`object|null`).
//!   A union of named classes keeps the static rules, which already prove it or refuse it.
//! - A by-value PARAMETER additionally accepts PHP's `array` contract as a member (`array`,
//!   `?array`, `array|A|null`): `declared_param_boundary`. Its storage is the boxed
//!   packed-or-hash payload, so the checked value is bound unchanged. A written `array<T>`,
//!   and the raw `Array(Mixed)` of a compiler-synthesized `array` hint, are storage contracts
//!   and stay outside. Returns and typed properties keep the class-only boundary.

use super::PhpType;

/// The members a declared class-like boundary accepts at run time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectBoundary {
    /// Accepted class or interface names; the empty name stands for PHP `object`.
    pub(crate) classes: Vec<String>,
    /// Whether the declaration admits `null`.
    pub(crate) nullable: bool,
    /// Whether the declaration admits a PHP `array` (parameters only, see
    /// [`declared_param_boundary`]).
    pub(crate) array: bool,
}

/// Returns the runtime accept set of a class-like declaration, or `None` for any other type.
pub(crate) fn declared_object_boundary(expected: &PhpType) -> Option<ObjectBoundary> {
    match expected {
        PhpType::Object(class) => {
            Some(ObjectBoundary { classes: vec![class.clone()], nullable: false, array: false })
        }
        PhpType::Union(members) => {
            let mut classes = Vec::new();
            let mut nullable = false;
            for member in members {
                match member {
                    PhpType::Object(class) => classes.push(class.clone()),
                    PhpType::Void => nullable = true,
                    _ => return None,
                }
            }
            (!classes.is_empty()).then_some(ObjectBoundary { classes, nullable, array: false })
        }
        _ => None,
    }
}

/// Returns the runtime accept set of a by-value parameter declaration: a class-like
/// declaration ([`declared_object_boundary`]) or one that also names PHP's `array`.
///
/// `array` is recognized only as the boxed contract `PhpType::php_array()`, alone or flattened
/// into a union with classes and `null`. A lone `Array(_)` or `AssocArray` member is a storage
/// layout the callee reads raw, which a runtime tag test cannot establish.
pub(crate) fn declared_param_boundary(expected: &PhpType) -> Option<ObjectBoundary> {
    if let Some(boundary) = declared_object_boundary(expected) {
        return Some(boundary);
    }
    let PhpType::Union(members) = expected else {
        return None;
    };
    let mut classes = Vec::new();
    let mut nullable = false;
    let (mut packed, mut hash) = (false, false);
    for member in members {
        match member {
            PhpType::Object(class) => classes.push(class.clone()),
            PhpType::Void => nullable = true,
            PhpType::Array(value) if **value == PhpType::Mixed => packed = true,
            PhpType::AssocArray { key, value }
                if **key == PhpType::Mixed && **value == PhpType::Mixed =>
            {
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
/// by-value parameter declared `expected`.
pub(crate) fn runtime_param_boundary(expected: &PhpType, actual: &PhpType) -> Option<ObjectBoundary> {
    if !runtime_checked_object_source(actual) {
        return None;
    }
    declared_param_boundary(expected)
}

/// Returns the runtime check an object of a wider class needs when it is bound to a by-value
/// parameter declared with a narrower one (`f(Circle $c)` called with a `?Shape`).
///
/// `is_a(child, ancestor)` answers from the caller's class table. Only a possible downcast
/// qualifies: when no source class is an ancestor of a declared one, the binding can only fail
/// and stays a compile error, and a source every member of which already fits needs no check.
pub(crate) fn downcast_param_boundary(
    expected: &PhpType,
    actual: &PhpType,
    is_a: impl Fn(&str, &str) -> bool,
) -> Option<ObjectBoundary> {
    let sources = match actual {
        PhpType::Union(members) => members.as_slice(),
        other => std::slice::from_ref(other),
    };
    let boundary = declared_object_boundary(expected)?;
    let mut downcast = false;
    for source in sources {
        match source {
            // A bare `object` can hold any class.
            PhpType::Object(class) if class.is_empty() => {
                downcast |= !boundary.classes.iter().any(String::is_empty);
            }
            PhpType::Object(class) => {
                let fits = boundary.classes.iter().any(|declared| is_a(class, declared));
                downcast |= !fits && boundary.classes.iter().any(|declared| is_a(declared, class));
            }
            PhpType::Void => {}
            _ => return None,
        }
    }
    downcast.then_some(boundary)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies a wider class earns the check only when the declared one can descend from it.
    #[test]
    fn downcast_boundary_needs_a_possible_descendant() {
        let object = |name: &str| PhpType::Object(name.into());
        let is_a = |child: &str, ancestor: &str| child == ancestor || (child == "Circle" && ancestor == "Shape");
        let nullable = PhpType::Union(vec![object("Shape"), PhpType::Void]);
        assert!(downcast_param_boundary(&object("Circle"), &object("Shape"), is_a).is_some());
        assert!(downcast_param_boundary(&object("Circle"), &nullable, is_a).is_some());
        assert!(downcast_param_boundary(&object("Shape"), &object("Circle"), is_a).is_none());
        assert!(downcast_param_boundary(&object("Shape"), &nullable, is_a).is_none());
        assert!(downcast_param_boundary(&object("Other"), &object("Shape"), is_a).is_none());
        assert!(downcast_param_boundary(&PhpType::Int, &object("Shape"), is_a).is_none());
        assert!(downcast_param_boundary(&object("Circle"), &object(""), is_a).is_some());
        assert!(downcast_param_boundary(&object(""), &object(""), is_a).is_none());
        let scalar = PhpType::Union(vec![object("Shape"), PhpType::Int]);
        assert!(downcast_param_boundary(&object("Circle"), &scalar, is_a).is_none());
    }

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
            PhpType::Iterable,
            PhpType::Mixed,
        ] {
            assert_eq!(declared_param_boundary(&rejected), None, "{rejected:?}");
        }
        assert!(runtime_param_boundary(&PhpType::php_array(), &PhpType::Mixed).is_some());
        assert!(runtime_param_boundary(&PhpType::php_array(), &PhpType::Int).is_none());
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
