//! Purpose:
//! Unifies the inferred return types of untyped methods across an override family.
//! A caller typed as the ancestor reads the ancestor's return representation, so an untyped
//! member whose inferred result travels in another shape than a relative's is boxed as `mixed`.
//!
//! Called from:
//! - `crate::types::checker::method_pass` while it writes inferred method return types.
//!
//! Key details:
//! - Only undeclared members are widened. A declared override of an untyped parent keeps its
//!   type and is reached through the retired-slot adapter (`schema::classes::narrowed_slots`),
//!   which returns through the parent's final, possibly widened, type.
//! - The method pass repeats until class metadata is stable, so every member of a disagreeing
//!   family converges on `mixed` regardless of the order bodies are inferred in.
//! - Instance and static methods form separate families: `static::m()` reads the lexical class's
//!   return representation through the static vtable as `$this->m()` does through its own.
//! - A static override has no such adapter, so a static family with a declared, non-`mixed`
//!   override is never widened: callers would unbox a raw result. Its bodiless untyped
//!   declarations take the implementations' type when they all share one.
//! - Objects share one pointer representation, so object returns of different classes agree.

use crate::parser::ast::Visibility;
use crate::types::{ClassInfo, FunctionSig, PhpType};

use super::Checker;

impl Checker {
    /// Returns `effective` widened to `mixed` when this untyped method's inferred return travels
    /// in another shape than an override relative's.
    ///
    /// `class_name` implements `method_key`, a static method when `is_static`; `declared` says
    /// whether it carries a return hint.
    pub(super) fn unify_untyped_override_return(
        &self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
        declared: bool,
        effective: PhpType,
    ) -> PhpType {
        // The engine discards what a constructor, destructor or `__clone()` returns: the runtime
        // calls them through the slot and never releases a result, so a boxed `mixed` result
        // would leak on every object (PHP also forbids any other return type on them).
        if declared || matches!(method_key, "__construct" | "__destruct" | "__clone") {
            return effective;
        }
        let family = self.override_family_impls(class_name, method_key, is_static);
        let disagrees = family.iter().filter(|owner| owner.as_str() != class_name).any(|owner| {
            self.classes
                .get(owner)
                .and_then(|info| family_signature(info, method_key, is_static))
                .is_some_and(|sig| {
                    !sig.by_ref_return && return_shapes_disagree(&sig.return_type, &effective)
                })
        });
        if disagrees {
            PhpType::Mixed
        } else {
            effective
        }
    }

    /// Settles a static `method_key` family that an override pins to a declared, non-`mixed`
    /// return type, and returns whether `class_name`'s family is one.
    ///
    /// `effective` is the return type of `class_name`'s own body. When every implementation has
    /// exactly that type, untyped abstract declarations take it in place of their syntactic
    /// guess, so `static::m()` reads what the implementations return.
    pub(super) fn settle_declared_static_override_family(
        &mut self,
        class_name: &str,
        method_key: &str,
        effective: &PhpType,
    ) -> bool {
        let family = self.override_family_impls(class_name, method_key, true);
        let mut pinned = false;
        let mut agrees = true;
        let mut bodiless = Vec::new();
        for owner in family {
            let Some(info) = self.classes.get(&owner) else { continue };
            let Some(sig) = info.static_methods.get(method_key) else { continue };
            if info.abstract_static_methods.contains(method_key) {
                if !sig.declared_return && !sig.by_ref_return {
                    bodiless.push(owner);
                }
                continue;
            }
            let returned = if owner == class_name { effective } else { &sig.return_type };
            if *returned == PhpType::Never {
                continue;
            }
            pinned |= sig.declared_return && returned.codegen_repr() != PhpType::Mixed;
            agrees &= returned == effective && !sig.by_ref_return;
        }
        if pinned && agrees {
            for name in bodiless {
                if let Some(sig) = self
                    .classes
                    .get_mut(&name)
                    .and_then(|info| info.static_methods.get_mut(method_key))
                {
                    sig.return_type = effective.clone();
                }
            }
        }
        pinned
    }

    /// Widens every untyped member of `class_name`'s `method_key` family to `mixed`.
    ///
    /// Members the pass never infers, such as an abstract untyped declaration, still carry the
    /// syntactic guess their callers would read, so the whole family moves together.
    pub(super) fn widen_untyped_override_family(
        &mut self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
    ) {
        let root = self.override_family_root(class_name, method_key, is_static);
        let members: Vec<String> = self
            .classes
            .iter()
            .filter(|(name, info)| {
                family_signature(info, method_key, is_static).is_some()
                    && self.class_descends_from(name, &root)
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in members {
            let signature = self.classes.get_mut(&name).and_then(|info| {
                let methods = if is_static { &mut info.static_methods } else { &mut info.methods };
                methods.get_mut(method_key)
            });
            if let Some(sig) = signature {
                if !sig.declared_return && !sig.by_ref_return {
                    sig.return_type = PhpType::Mixed;
                }
            }
        }
    }

    /// Returns the topmost ancestor of `class_name` that exposes `method_key` to subclasses.
    fn override_family_root(&self, class_name: &str, method_key: &str, is_static: bool) -> String {
        let mut root = class_name.to_string();
        while let Some(parent) = self.classes.get(&root).and_then(|info| info.parent.clone()) {
            let Some(parent_info) = self.classes.get(&parent) else { break };
            let visibilities = if is_static {
                &parent_info.static_method_visibilities
            } else {
                &parent_info.method_visibilities
            };
            if family_signature(parent_info, method_key, is_static).is_none()
                || matches!(visibilities.get(method_key), Some(Visibility::Private))
            {
                break;
            }
            root = parent;
        }
        root
    }

    /// Lists the classes whose bodies implement `method_key` in `class_name`'s override family.
    ///
    /// The family is rooted at the topmost ancestor that exposes the method to subclasses (a
    /// private ancestor method is not overridden) and spans every class descending from it.
    fn override_family_impls(
        &self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
    ) -> Vec<String> {
        let root = self.override_family_root(class_name, method_key, is_static);
        let mut impls = Vec::new();
        for (name, info) in &self.classes {
            if family_signature(info, method_key, is_static).is_none()
                || !self.class_descends_from(name, &root)
            {
                continue;
            }
            let impl_classes = if is_static {
                &info.static_method_impl_classes
            } else {
                &info.method_impl_classes
            };
            let owner = impl_classes
                .get(method_key)
                .cloned()
                .unwrap_or_else(|| name.clone());
            if !impls.contains(&owner) {
                impls.push(owner);
            }
        }
        impls
    }

    /// Returns true when `class_name` is `ancestor` or inherits from it.
    fn class_descends_from(&self, class_name: &str, ancestor: &str) -> bool {
        let mut current = Some(class_name.to_string());
        let mut steps = 0usize;
        while let Some(name) = current {
            if name == ancestor {
                return true;
            }
            steps += 1;
            if steps > self.classes.len() {
                return false;
            }
            current = self.classes.get(&name).and_then(|info| info.parent.clone());
        }
        false
    }
}

/// Returns the signature `info` exposes for `method_key` among its static or instance methods.
fn family_signature<'a>(
    info: &'a ClassInfo,
    method_key: &str,
    is_static: bool,
) -> Option<&'a FunctionSig> {
    if is_static {
        info.static_methods.get(method_key)
    } else {
        info.methods.get(method_key)
    }
}

/// Returns true when two return types travel in different physical representations.
fn return_shapes_disagree(left: &PhpType, right: &PhpType) -> bool {
    let left = left.codegen_repr();
    let right = right.codegen_repr();
    left != right && !matches!((&left, &right), (PhpType::Object(_), PhpType::Object(_)))
}
