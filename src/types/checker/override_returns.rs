//! Purpose:
//! Unifies the inferred return types of untyped methods across an override family.
//! A caller typed as the ancestor reads the ancestor's return representation, so an untyped
//! member whose inferred result travels in another shape than a relative's is boxed as `mixed`.
//!
//! Called from:
//! - `crate::types::checker::method_pass` while it writes inferred method return types.
//!
//! Key details:
//! - Static methods follow the same rule: `static::m()` in an ancestor reads the ancestor's
//!   return representation and dispatches to a descendant's body.
//! - Only undeclared members are widened, including an abstract declaration whose overrides are
//!   all declared. A declared override of an untyped parent keeps its type and is reached through
//!   the retired-slot adapter (`schema::classes::narrowed_slots`), instance or static, which
//!   returns through the parent's final, possibly widened, type.
//! - The method pass repeats until class metadata is stable, so every member of a disagreeing
//!   family converges on `mixed` regardless of the order bodies are inferred in.
//! - Objects share one pointer representation, so object returns of different classes agree.

use std::collections::HashMap;

use crate::parser::ast::Visibility;
use crate::types::{ClassInfo, FunctionSig, PhpType};

use super::Checker;

impl Checker {
    /// Returns whether this untyped method's inferred return `effective` travels in another shape
    /// than an override relative's, so that the whole family has to share `mixed`.
    ///
    /// A method that already infers `mixed` disagrees too: its relatives, an abstract declaration
    /// included, may still carry a narrower type their callers would read the box as.
    ///
    /// `class_name` implements `method_key`; `declared` says whether it carries a return hint.
    pub(super) fn untyped_override_return_disagrees(
        &self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
        declared: bool,
        effective: &PhpType,
    ) -> bool {
        // The engine discards what a constructor, destructor or `__clone()` returns: the runtime
        // calls them through the slot and never releases a result, so a boxed `mixed` result
        // would leak on every object (PHP also forbids any other return type on them).
        if declared || matches!(method_key, "__construct" | "__destruct" | "__clone") {
            return false;
        }
        let family = self.override_family_impls(class_name, method_key, is_static);
        family.iter().filter(|owner| owner.as_str() != class_name).any(|owner| {
            self.classes
                .get(owner)
                .and_then(|info| method_table(info, is_static).get(method_key))
                .is_some_and(|sig| {
                    !sig.by_ref_return && return_shapes_disagree(&sig.return_type, effective)
                })
        })
    }

    /// Returns whether a declared override returning `effective` replaces an untyped ancestor
    /// declaration whose return travels in another shape.
    ///
    /// An abstract untyped declaration is never corrected by body inference, and a concrete
    /// one is only widened when ITS pass runs after the override's declared signature is known —
    /// a check order that is not guaranteed — so with only declared overrides no untyped member
    /// may report the disagreement. Without the widening the narrowed-slot adapter would convert
    /// the override's result through the ancestor's inferred type (#3323).
    pub(super) fn declared_return_disagrees_with_abstract(
        &self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
        effective: &PhpType,
    ) -> bool {
        if matches!(method_key, "__construct" | "__destruct" | "__clone")
            || matches!(effective, PhpType::Never)
        {
            return false;
        }
        let mut current = self.classes.get(class_name).and_then(|info| info.parent.as_deref());
        while let Some(info) = current.and_then(|name| self.classes.get(name)) {
            let visibilities = if is_static { &info.static_method_visibilities } else { &info.method_visibilities };
            // A private ancestor method is not overridden, so it is not part of the family.
            if matches!(visibilities.get(method_key), Some(Visibility::Private)) {
                break;
            }
            let guess_disagrees = method_table(info, is_static).get(method_key).is_some_and(|sig| {
                !sig.declared_return
                    && !sig.by_ref_return
                    && return_shapes_disagree(&sig.return_type, effective)
            });
            if guess_disagrees {
                return true;
            }
            current = info.parent.as_deref();
        }
        false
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
                method_table(info, is_static).contains_key(method_key) && self.class_descends_from(name, &root)
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in members {
            let sig = self.classes.get_mut(&name).and_then(|info| {
                let methods = if is_static { &mut info.static_methods } else { &mut info.methods };
                methods.get_mut(method_key)
            });
            if let Some(sig) = sig {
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
            if !method_table(parent_info, is_static).contains_key(method_key)
                || matches!(parent_info.method_visibilities.get(method_key), Some(Visibility::Private))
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
            if !method_table(info, is_static).contains_key(method_key) || !self.class_descends_from(name, &root) {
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

/// Returns the instance or the static method signatures of `info`.
fn method_table(info: &ClassInfo, is_static: bool) -> &HashMap<String, FunctionSig> {
    if is_static {
        &info.static_methods
    } else {
        &info.methods
    }
}

/// Returns true when two return types travel in different physical representations.
fn return_shapes_disagree(left: &PhpType, right: &PhpType) -> bool {
    let left = left.codegen_repr();
    let right = right.codegen_repr();
    left != right && !matches!((&left, &right), (PhpType::Object(_), PhpType::Object(_)))
}
