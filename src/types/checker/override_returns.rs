//! Purpose:
//! Unifies the inferred return types of untyped methods across an override family.
//! A caller typed as the ancestor reads the ancestor's return representation, so an untyped
//! member whose inferred result travels in another shape than a relative's is boxed as `mixed`.
//!
//! Called from:
//! - `crate::types::checker::method_pass` while it writes inferred method return types.
//! - `crate::types::checker::driver` around the function pass, which precedes method inference.
//!
//! Key details:
//! - Static methods follow the same rule: `static::m()` in an ancestor reads the ancestor's
//!   return representation and dispatches to a descendant's body.
//! - Only undeclared members are widened; an untyped abstract declaration follows its overrides
//!   (`type_untyped_abstract_returns`). A declared override of an untyped parent keeps its type and is reached through
//!   the retired-slot adapter (`schema::classes::narrowed_slots`), instance or static, which
//!   returns through the parent's final, possibly widened, type.
//! - The method pass repeats until class metadata is stable, so every member of a disagreeing
//!   family converges on `mixed` regardless of the order bodies are inferred in.
//! - Objects share one pointer representation, so object returns of different classes agree.

use std::collections::HashMap;

use crate::names::php_symbol_key;
use crate::parser::ast::Visibility;
use crate::types::{ClassInfo, FunctionSig, PhpType};

use super::inference::syntactic::returns_are_syntactically_exact;
use super::Checker;

/// The syntactic return type `widen_guessed_override_returns` replaced, by class, method key and
/// staticness.
pub(super) type GuessedReturns = HashMap<(String, String, bool), PhpType>;

impl Checker {
    /// Returns whether this untyped method's inferred return `effective` travels in another shape
    /// than an override relative's, so that the whole family has to share `mixed`.
    ///
    /// `class_name` implements `method_key` and returns by value; `declared` says whether it
    /// carries a return hint. A relative that returns by reference counts too: a call through the
    /// by-value ancestor converts its result to the ancestor's type, which must have room for it.
    pub(super) fn untyped_override_return_disagrees(
        &self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
        declared: bool,
        effective: &PhpType,
    ) -> bool {
        if declared || returns_to_the_engine(method_key) {
            return false;
        }
        let family = self.override_family_impls(class_name, method_key, is_static);
        family.iter().filter(|owner| owner.as_str() != class_name).any(|owner| {
            self.classes
                .get(owner)
                .and_then(|info| method_table(info, is_static).get(method_key))
                .is_some_and(|sig| return_shapes_disagree(&sig.return_type, effective))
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
        for name in self.override_family_members(class_name, method_key, is_static) {
            if let Some(sig) = self
                .classes
                .get_mut(&name)
                .and_then(|info| method_table_mut(info, is_static).get_mut(method_key))
            {
                if !sig.declared_return && !sig.by_ref_return {
                    sig.return_type = PhpType::Mixed;
                }
            }
        }
    }

    /// Makes untyped overridden methods read as `mixed` while their return types are guesses,
    /// and returns the replaced types for `restore_guessed_override_returns`.
    ///
    /// Function bodies are checked once, before any method body is inferred, and keep the type
    /// they read. The signatures then only hold what `infer_return_type_syntactic` guessed:
    /// `return $this->s` and a body-less method read as `int`. A family whose untyped bodies
    /// return only literals of one shape is exact already and keeps its type.
    pub(super) fn widen_guessed_override_returns(&mut self) -> GuessedReturns {
        let mut guessed = GuessedReturns::new();
        for is_static in [false, true] {
            let mut families: HashMap<(String, String), Vec<String>> = HashMap::new();
            for (name, info) in &self.classes {
                for key in method_table(info, is_static).keys() {
                    if returns_to_the_engine(key) || is_private(info, key, is_static) {
                        continue;
                    }
                    families
                        .entry((self.override_family_root(name, key, is_static), key.clone()))
                        .or_default()
                        .push(name.clone());
                }
            }
            for ((_, key), members) in families {
                if members.len() < 2 || !self.override_family_is_guessed(&members, &key, is_static)
                {
                    continue;
                }
                for name in members {
                    let Some(sig) = self
                        .classes
                        .get_mut(&name)
                        .and_then(|info| method_table_mut(info, is_static).get_mut(&key))
                    else {
                        continue;
                    };
                    if !sig.declared_return && !sig.by_ref_return {
                        let guess = std::mem::replace(&mut sig.return_type, PhpType::Mixed);
                        guessed.insert((name, key.clone(), is_static), guess);
                    }
                }
            }
        }
        guessed
    }

    /// Puts back the types `widen_guessed_override_returns` replaced, so method inference starts
    /// from them: a `mixed` left on one member would make its whole family disagree for good.
    pub(super) fn restore_guessed_override_returns(&mut self, guessed: GuessedReturns) {
        for ((class_name, method_key, is_static), guess) in guessed {
            if let Some(sig) = self
                .classes
                .get_mut(&class_name)
                .and_then(|info| method_table_mut(info, is_static).get_mut(&method_key))
            {
                sig.return_type = guess;
            }
        }
    }

    /// Returns true when an override family's published types cannot be trusted before method
    /// inference: an untyped member is not exact, or two members already disagree.
    ///
    /// Generators keep a representation of their own, and an internal class's bodies are not
    /// inferred from source, so a family holding one is left alone. A member that returns by
    /// reference counts: call sites convert its result to the by-value declaration they read.
    fn override_family_is_guessed(
        &self,
        members: &[String],
        method_key: &str,
        is_static: bool,
    ) -> bool {
        let mut guessed = false;
        let mut shape: Option<&PhpType> = None;
        for name in members {
            let Some(info) = self.classes.get(name) else { return false };
            let Some(sig) = method_table(info, is_static).get(method_key) else { return false };
            let owner = method_impls(info, is_static).get(method_key).unwrap_or(name);
            let owner_info = self.classes.get(owner).unwrap_or(info);
            if sig.is_generator || info.is_internal || owner_info.is_internal {
                return false;
            }
            guessed |= !sig.declared_return
                && !owner_info
                    .method_decls
                    .iter()
                    .find(|decl| {
                        decl.is_static == is_static && php_symbol_key(&decl.name) == method_key
                    })
                    .is_some_and(|decl| {
                        !decl.is_abstract && returns_are_syntactically_exact(&decl.body)
                    });
            guessed |= shape.is_some_and(|seen| return_shapes_disagree(seen, &sig.return_type));
            shape = Some(&sig.return_type);
        }
        guessed
    }

    /// Gives every untyped abstract method the type its overrides return.
    ///
    /// Overrides that share a shape pass it on, two object classes through their nearest common
    /// ancestor, or as a plain `object` without one. Overrides that differ make it `mixed`: one
    /// override's type would misread its siblings. A class below the declaration, such as an
    /// abstract child, may keep the narrower type of its own overrides only if the shape is the
    /// family's: they all answer calls through the same slot. Method inference never visits a body-less
    /// method, so each round of the method pass ends with this, before it decides whether it is stable.
    pub(super) fn type_untyped_abstract_returns(&mut self) {
        let mut typed = Vec::new();
        for is_static in [false, true] {
            for (name, info) in &self.classes {
                for (key, sig) in method_table(info, is_static) {
                    if sig.declared_return
                        || sig.by_ref_return
                        || method_impls(info, is_static).contains_key(key)
                    {
                        continue;
                    }
                    let root = self.override_family_root(name, key, is_static);
                    let Some(family) = self.shared_override_return(&root, key, is_static) else {
                        continue;
                    };
                    let ty = (root != *name)
                        .then(|| self.shared_override_return(name, key, is_static))
                        .flatten()
                        .filter(|own| !return_shapes_disagree(own, &family))
                        .unwrap_or(family);
                    typed.push((name.clone(), key.clone(), is_static, ty));
                }
            }
        }
        for (name, key, is_static, ty) in typed {
            if let Some(sig) = self
                .classes
                .get_mut(&name)
                .and_then(|info| method_table_mut(info, is_static).get_mut(&key))
            {
                sig.return_type = ty;
            }
        }
    }

    /// Returns the one type every implementation of `method_key` below `class_name` returns
    /// through, or `None` when nothing that returns implements it.
    fn shared_override_return(
        &self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
    ) -> Option<PhpType> {
        let mut overrides: Vec<(u64, &PhpType)> = self
            .classes
            .iter()
            .filter(|(name, info)| {
                method_impls(info, is_static).contains_key(method_key)
                    && self.class_descends_from(name, class_name)
            })
            .filter_map(|(_, info)| {
                let sig = method_table(info, is_static).get(method_key)?;
                Some((info.class_id, &sig.return_type))
            })
            // A `never` override hands nothing over, so it must not type its siblings' callers.
            .filter(|(_, ty)| !matches!(ty, PhpType::Never))
            .collect();
        // Class ids make the choice between equal shapes independent of the map's order.
        overrides.sort_by_key(|(class_id, _)| *class_id);
        let mut types = overrides.into_iter().map(|(_, ty)| ty);
        let mut shared = types.next()?.clone();
        for ty in types {
            shared = match (&shared, ty) {
                (left, right) if left == right => continue,
                (PhpType::Object(left), PhpType::Object(right)) => {
                    PhpType::Object(self.nearest_common_class(left, right).unwrap_or_default())
                }
                (left, right) if return_shapes_disagree(left, right) => {
                    return Some(PhpType::Mixed);
                }
                // One shape, several types (`?string` beside `string|int`): only the shape holds
                // for all of them.
                (left, _) => left.codegen_repr(),
            };
        }
        Some(shared)
    }

    /// Returns the nearest class both `left` and `right` are or inherit from.
    fn nearest_common_class(&self, left: &str, right: &str) -> Option<String> {
        let mut candidate = Some(left.to_string());
        for _ in 0..=self.classes.len() {
            let name = candidate?;
            if self.class_descends_from(right, &name) {
                return Some(name);
            }
            candidate = self.classes.get(&name).and_then(|info| info.parent.clone());
        }
        None
    }

    /// Returns the topmost ancestor of `class_name` that exposes `method_key` to subclasses.
    fn override_family_root(&self, class_name: &str, method_key: &str, is_static: bool) -> String {
        let mut root = class_name.to_string();
        while let Some(parent) = self.classes.get(&root).and_then(|info| info.parent.clone()) {
            let Some(parent_info) = self.classes.get(&parent) else { break };
            if !method_table(parent_info, is_static).contains_key(method_key)
                || is_private(parent_info, method_key, is_static)
            {
                break;
            }
            root = parent;
        }
        root
    }

    /// Lists the classes that declare or inherit `method_key` in `class_name`'s override family.
    ///
    /// The family is rooted at the topmost ancestor that exposes the method to subclasses (a
    /// private ancestor method is not overridden) and spans every class that shares that root, so
    /// a method redeclared below a private one starts a family of its own.
    fn override_family_members(
        &self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
    ) -> Vec<String> {
        let root = self.override_family_root(class_name, method_key, is_static);
        self.classes
            .iter()
            .filter(|(name, info)| {
                method_table(info, is_static).contains_key(method_key)
                    && self.override_family_root(name, method_key, is_static) == root
            })
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Lists the classes whose bodies implement `method_key` in `class_name`'s override family.
    ///
    /// An abstract declaration has no body: its type follows the overrides
    /// (`type_untyped_abstract_returns`) and must not make them disagree.
    fn override_family_impls(
        &self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
    ) -> Vec<String> {
        let mut impls = Vec::new();
        for name in self.override_family_members(class_name, method_key, is_static) {
            let Some(owner) =
                self.classes.get(&name).and_then(|info| method_impls(info, is_static).get(method_key))
            else {
                continue;
            };
            if !impls.contains(owner) {
                impls.push(owner.clone());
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

/// Returns true for the methods the engine calls itself, discarding what they return.
///
/// The runtime calls a constructor, destructor or `__clone()` through the slot and never releases
/// a result, so a boxed `mixed` result would leak on every object (PHP also forbids any other
/// return type on them).
fn returns_to_the_engine(method_key: &str) -> bool {
    matches!(method_key, "__construct" | "__destruct" | "__clone")
}

/// Returns `info`'s static or instance method signatures.
fn method_table(info: &ClassInfo, is_static: bool) -> &HashMap<String, FunctionSig> {
    if is_static { &info.static_methods } else { &info.methods }
}

/// Returns `info`'s static or instance method signatures for writing.
fn method_table_mut(info: &mut ClassInfo, is_static: bool) -> &mut HashMap<String, FunctionSig> {
    if is_static { &mut info.static_methods } else { &mut info.methods }
}

/// Returns the classes implementing `info`'s static or instance methods, by method key.
fn method_impls(info: &ClassInfo, is_static: bool) -> &HashMap<String, String> {
    if is_static { &info.static_method_impl_classes } else { &info.method_impl_classes }
}

/// Returns true when `info`'s `method_key` is private, and so never overridden.
fn is_private(info: &ClassInfo, method_key: &str, is_static: bool) -> bool {
    let visibilities =
        if is_static { &info.static_method_visibilities } else { &info.method_visibilities };
    matches!(visibilities.get(method_key), Some(Visibility::Private))
}

#[cfg(test)]
#[path = "override_returns_tests.rs"]
mod tests;
