//! Purpose:
//! Unifies the inferred return types of untyped methods across an override family.
//! A caller typed as the ancestor, or a `static::` call in it, reads the ancestor's return
//! representation, so an untyped member whose inferred result travels in another shape than a
//! relative's is boxed as `mixed`.
//!
//! Called from:
//! - `crate::types::checker::method_pass` while it writes inferred method return types.
//! - `crate::types::checker::driver`, which repeats the check with the widened families installed.
//!
//! Key details:
//! - Only undeclared members are widened. A declared override of an untyped parent keeps its
//!   type and is reached through the retired-slot adapter (`schema::classes::narrowed_slots`),
//!   which returns through the parent's final, possibly widened, type.
//! - Functions are resolved before method bodies, so one that calls such a method already read
//!   the narrower type. The family is recorded and the whole check runs again with it widened
//!   from the start; the record only grows, so this terminates.
//! - Objects share one pointer representation, so object returns of different classes agree.

use crate::parser::ast::Visibility;
use crate::types::{ClassInfo, FunctionSig, PhpType};

use super::Checker;

/// An override family: its topmost class, the method key, and whether the method is static.
pub(crate) type OverrideFamily = (String, String, bool);

/// Returns the signature of `method_key` on `info`, among its static or its instance methods.
fn family_sig<'a>(info: &'a ClassInfo, method_key: &str, is_static: bool) -> Option<&'a FunctionSig> {
    if is_static { info.static_methods.get(method_key) } else { info.methods.get(method_key) }
}

impl Checker {
    /// Returns `effective` widened to `mixed` when this untyped method's inferred return travels
    /// in another shape than an override relative's, or its family was already widened.
    ///
    /// `class_name` implements `method_key`; `declared` says whether it carries a return hint.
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
        let root = self.override_family_root(class_name, method_key, is_static);
        if self.widened_override_families.contains(&(root.clone(), method_key.to_string(), is_static)) {
            return PhpType::Mixed;
        }
        let family = self.override_family_impls(&root, method_key, is_static);
        let disagrees = family.iter().filter(|owner| owner.as_str() != class_name).any(|owner| {
            self.classes
                .get(owner)
                .and_then(|info| family_sig(info, method_key, is_static))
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

    /// Widens every untyped member of `class_name`'s `method_key` family to `mixed` and records
    /// the family, so the driver repeats the check for the callers resolved before it.
    pub(super) fn widen_untyped_override_family(
        &mut self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
    ) {
        let family = (
            self.override_family_root(class_name, method_key, is_static),
            method_key.to_string(),
            is_static,
        );
        self.box_override_family_returns(&family);
        self.widened_override_families.insert(family);
    }

    /// Installs the families an earlier pass widened, before any body is checked.
    pub(super) fn install_widened_override_families(&mut self) {
        for family in self.widened_override_families.clone() {
            self.box_override_family_returns(&family);
        }
    }

    /// Types every untyped member of `family` as returning `mixed`.
    ///
    /// Members the pass never infers, such as an abstract untyped declaration, still carry the
    /// syntactic guess their callers would read, so the whole family moves together.
    fn box_override_family_returns(&mut self, (root, method_key, is_static): &OverrideFamily) {
        for name in self.override_family_members(root, method_key, *is_static) {
            let Some(info) = self.classes.get_mut(&name) else { continue };
            let methods = if *is_static { &mut info.static_methods } else { &mut info.methods };
            if let Some(sig) = methods.get_mut(method_key) {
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
            if family_sig(parent_info, method_key, is_static).is_none()
                || matches!(visibilities.get(method_key), Some(Visibility::Private))
            {
                break;
            }
            root = parent;
        }
        root
    }

    /// Lists the classes at or below `root` that have `method_key`, declared or inherited.
    fn override_family_members(&self, root: &str, method_key: &str, is_static: bool) -> Vec<String> {
        self.classes
            .iter()
            .filter(|(name, info)| {
                family_sig(info, method_key, is_static).is_some() && self.class_descends_from(name, root)
            })
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Lists the classes whose bodies implement `method_key` in the override family of `root`,
    /// the topmost ancestor that exposes the method (a private one is not overridden).
    fn override_family_impls(&self, root: &str, method_key: &str, is_static: bool) -> Vec<String> {
        let mut impls = Vec::new();
        for name in self.override_family_members(root, method_key, is_static) {
            let info = &self.classes[&name];
            let owners = if is_static { &info.static_method_impl_classes } else { &info.method_impl_classes };
            let owner = owners.get(method_key).cloned().unwrap_or(name);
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

/// Returns true when two return types travel in different physical representations.
fn return_shapes_disagree(left: &PhpType, right: &PhpType) -> bool {
    let left = left.codegen_repr();
    let right = right.codegen_repr();
    left != right && !matches!((&left, &right), (PhpType::Object(_), PhpType::Object(_)))
}
