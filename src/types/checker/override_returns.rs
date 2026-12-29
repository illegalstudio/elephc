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
//! - Only undeclared members are widened. A declared override of an untyped parent keeps its
//!   type and is reached through the retired-slot adapter (`schema::classes::narrowed_slots`),
//!   which returns through the parent's final, possibly widened, type.
//! - An abstract declaration has no body to infer. It takes the type its overrides share, or
//!   `mixed` when they travel differently and it declares no type itself.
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

    /// Gives every abstract method declaration the return type its overrides share.
    ///
    /// A call typed as the abstract class reads the declaration's type. When the overrides travel
    /// in different shapes no single one of them describes the result, so an untyped declaration
    /// becomes `mixed` and a declared one keeps its hint; the declared overrides are reached
    /// through their adapters. A declared `array` is still sharpened to an override's element
    /// layout, because array overrides of it keep the inherited slot.
    ///
    /// The method pass runs this before each walk for untyped declarations, so that callers are
    /// inferred from the type they will read. `include_declared` also narrows declared ones; it
    /// is only sound once, after the pass, since narrowing replaces the hint's own type.
    pub(super) fn propagate_abstract_return_types(&mut self, include_declared: bool) {
        for is_static in [false, true] {
            for (class_name, method_key, return_type) in
                self.abstract_return_types(is_static, include_declared)
            {
                let sig = self.classes.get_mut(&class_name).and_then(|info| {
                    let methods = if is_static { &mut info.static_methods } else { &mut info.methods };
                    methods.get_mut(&method_key)
                });
                if let Some(sig) = sig {
                    sig.return_type = return_type;
                }
            }
        }
    }

    /// Computes the return type of each abstract declaration that has overrides, as
    /// `(class, method key, type)`.
    fn abstract_return_types(
        &self,
        is_static: bool,
        include_declared: bool,
    ) -> Vec<(String, String, PhpType)> {
        // The lowest class id comes last and wins among overrides that travel alike.
        let mut classes: Vec<_> = self.classes.values().collect();
        classes.sort_by_key(|info| std::cmp::Reverse(info.class_id));
        let mut overrides: HashMap<(&str, &str), Vec<&PhpType>> = HashMap::new();
        for info in classes {
            let mut ancestor = info.parent.as_deref();
            while let Some((name, parent)) =
                ancestor.and_then(|name| self.classes.get_key_value(name))
            {
                for (key, parent_sig) in method_table(parent, is_static) {
                    if method_impls(parent, is_static).contains_key(key)
                        || !method_impls(info, is_static).contains_key(key)
                        || (parent_sig.declared_return && !include_declared)
                    {
                        continue;
                    }
                    let Some(sig) = method_table(info, is_static).get(key) else { continue };
                    // A `never` override yields no value, and a reference-returning one is
                    // converted to the caller's type where it is dispatched.
                    if sig.return_type != PhpType::Never && sig.by_ref_return == parent_sig.by_ref_return {
                        overrides.entry((name.as_str(), key.as_str())).or_default().push(&sig.return_type);
                    }
                }
                ancestor = parent.parent.as_deref();
            }
        }
        overrides
            .into_iter()
            .filter_map(|((class_name, key), types)| {
                let parent_sig = method_table(&self.classes[class_name], is_static).get(key)?;
                let shared = *types.last()?;
                let agrees = !types.iter().any(|ty| return_shapes_disagree(ty, shared));
                let sharpens_array = parent_sig.return_type.is_php_array()
                    || matches!(parent_sig.return_type, PhpType::Array(_) | PhpType::AssocArray { .. });
                let return_type = if agrees || (parent_sig.declared_return && sharpens_array) {
                    shared.clone()
                } else if parent_sig.declared_return {
                    return None;
                } else {
                    PhpType::Mixed
                };
                Some((class_name.to_string(), key.to_string(), return_type))
            })
            .collect()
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

/// Returns the classes whose bodies implement each static or instance method of `info`.
fn method_impls(info: &ClassInfo, is_static: bool) -> &HashMap<String, String> {
    if is_static { &info.static_method_impl_classes } else { &info.method_impl_classes }
}

/// Returns true when two return types travel in different physical representations.
fn return_shapes_disagree(left: &PhpType, right: &PhpType) -> bool {
    let left = left.codegen_repr();
    let right = right.codegen_repr();
    left != right && !matches!((&left, &right), (PhpType::Object(_), PhpType::Object(_)))
}
