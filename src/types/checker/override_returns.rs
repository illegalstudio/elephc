//! Purpose:
//! Gives every member of a class vtable slot one physical return type once method
//! inference has converged. A call through an ancestor dispatches to whichever override
//! the object carries, so all of them must hand back the representation the caller reads.
//!
//! Called from:
//! - `crate::types::checker::method_pass::type_check_methods_until_stable()`.
//! - `crate::types::checker::driver::check_types_pass()`, provisionally, before bodies are checked.
//!
//! Key details:
//! - A slot is a method key plus the topmost non-private ancestor declaring it; private
//!   methods never join an inherited slot.
//! - Agreeing members are left alone (object returns may narrow to a subclass). An abstract
//!   untyped member has no body to infer from and takes the agreed type, or the nearest
//!   common class of sibling object returns.
//! - `static` returns and members implementing a declared interface method are left alone:
//!   late-static rebinding and interface wrappers read the member's own type.
//! - Disagreeing members all return the root's declared type, or `Mixed` when the root is
//!   untyped. Declared members keep their own type in `ClassInfo::override_return_guards`
//!   so EIR lowering still verifies it before converting to the shared representation.
//! - Widening is recorded in `Checker::override_return_slot_types` and never undone, which
//!   keeps the surrounding fixed point monotone.
//! - A provisional pass on syntactic signatures runs before function bodies are checked,
//!   because those bodies are not walked again after the method pass. It reads untyped
//!   abstract members as `Mixed` unless every override declares its return type.

use std::collections::BTreeMap;

use crate::parser::ast::Visibility;
use crate::types::{ClassInfo, FunctionSig, PhpType};

use super::Checker;

/// One slot: `(root class, method key, is_static)`.
type SlotKey = (String, String, bool);

/// How `unify_override_return_slots` treats a slot whose members disagree.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UnifyMode {
    /// Before any body is checked: only published signatures widen, on syntactic types.
    Provisional,
    /// After a stable method pass: disagreeing slots widen for good.
    Permanent,
    /// The permanent pass's round budget is spent: a slot whose untyped abstract member
    /// would change type again widens for good instead, which always converges.
    Force,
}

/// What one class contributes to a slot.
struct SlotMember {
    class_name: String,
    /// The class whose body runs for this class, or `None` for an abstract declaration.
    impl_class: Option<String>,
    declared: bool,
    /// The member's own return type (its declared type for a declared member), or `None`
    /// for an untyped abstract member, whose return is unknown.
    own_type: Option<PhpType>,
    /// Whether `own_type` is exact before method inference: declared, abstract, or an untyped
    /// body returning only literals (`infer_return_type_syntactic` guesses `int` otherwise).
    syntactically_exact: bool,
}

impl Checker {
    /// Unifies the return type of every inherited vtable slot whose members disagree.
    ///
    /// In `Permanent` and `Force` mode a disagreeing slot is widened for good: every member's
    /// signature and body return the shared physical type. In `Provisional` mode (before any
    /// body is checked) only the untyped members' published signatures widen, for a slot that
    /// disagrees or whose untyped members' syntactic types are guesses, so function bodies
    /// checked before the method pass read its result as `Mixed` rather than as one member's
    /// guessed type; the method pass then re-infers every concrete member and the permanent
    /// pass decides.
    ///
    /// Returns `true` when any class signature changed, so the caller re-runs method inference
    /// with the widened signatures.
    pub(super) fn unify_override_return_slots(&mut self, mode: UnifyMode) -> bool {
        let mut slots: BTreeMap<SlotKey, Vec<String>> = BTreeMap::new();
        for (class_name, info) in &self.classes {
            for is_static in [false, true] {
                let (methods, visibilities) = method_tables(info, is_static);
                for key in methods.keys() {
                    if visibilities.get(key) == Some(&Visibility::Private) {
                        continue;
                    }
                    let root = self.override_slot_root(class_name, key, is_static);
                    slots
                        .entry((root, key.clone(), is_static))
                        .or_default()
                        .push(class_name.clone());
                }
            }
        }
        let mut changed = false;
        for ((root, key, is_static), classes) in slots {
            if classes.len() > 1 {
                changed |=
                    self.unify_override_return_slot(&root, &key, is_static, &classes, mode);
            }
        }
        changed
    }

    /// Walks up from `class_name` to the topmost ancestor whose non-private `key` this
    /// class's method overrides or inherits.
    fn override_slot_root(&self, class_name: &str, key: &str, is_static: bool) -> String {
        let mut root = class_name.to_string();
        let mut seen = std::collections::HashSet::new();
        while seen.insert(root.clone()) {
            let Some(parent) = self.classes.get(&root).and_then(|info| info.parent.clone()) else {
                break;
            };
            let Some(parent_info) = self.classes.get(&parent) else {
                break;
            };
            let (methods, visibilities) = method_tables(parent_info, is_static);
            if !methods.contains_key(key) || visibilities.get(key) == Some(&Visibility::Private) {
                break;
            }
            root = parent;
        }
        root
    }

    /// Unifies one slot; returns `true` when a signature changed.
    fn unify_override_return_slot(
        &mut self,
        root: &str,
        key: &str,
        is_static: bool,
        classes: &[String],
        mode: UnifyMode,
    ) -> bool {
        let permanent = mode != UnifyMode::Provisional;
        let mut members = Vec::with_capacity(classes.len());
        for class_name in classes {
            let Some(member) = self.override_slot_member(class_name, key, is_static) else {
                // A reference-returning, generator, generic or internal member keeps its
                // own contract; the slot is left exactly as it was.
                return false;
            };
            members.push(member);
        }
        let slot_already_widened = members.iter().any(|member| {
            member.impl_class.as_ref().is_some_and(|impl_class| {
                self.override_return_slot_types.contains_key(&(
                    impl_class.clone(),
                    key.to_string(),
                    is_static,
                ))
            })
        });
        if mode == UnifyMode::Provisional
            && members.iter().any(|member| !member.syntactically_exact)
        {
            // An untyped member's syntactic type is a guess (`return $this->s` reads as
            // `int`), and the function bodies this pass serves are never walked again.
            let mut changed = false;
            for member in members.iter().filter(|member| !member.declared) {
                changed |=
                    self.set_override_return(&member.class_name, key, is_static, &PhpType::Mixed);
            }
            return changed;
        }
        let mut agreed = if slot_already_widened {
            None
        } else {
            self.agreed_override_return(&members)
        };
        if mode == UnifyMode::Force {
            if let Some(Some(agreed_type)) = &agreed {
                let would_change = members.iter().any(|member| {
                    member.own_type.is_none()
                        && self.override_return_of(&member.class_name, key, is_static)
                            != Some(agreed_type)
                });
                if would_change {
                    agreed = None;
                }
            }
        }
        let mut changed = false;
        match agreed {
            Some(agreed) => {
                // Only an untyped abstract member has no type of its own to keep.
                let Some(mut agreed) = agreed else {
                    return false;
                };
                // A syntactic signature is a guess for any untyped body (`return $this->s`
                // reads as `int`), and the function bodies this provisional pass serves are
                // never walked again. An untyped abstract member therefore reads as `Mixed`
                // until the method pass has inferred every override.
                if !permanent && members.iter().any(|member| !member.declared) {
                    agreed = PhpType::Mixed;
                }
                for member in members.iter().filter(|member| member.own_type.is_none()) {
                    changed |= self.set_override_return(&member.class_name, key, is_static, &agreed);
                    if permanent {
                        self.override_unified_abstracts.insert((
                            member.class_name.clone(),
                            key.to_string(),
                            is_static,
                        ));
                    }
                }
            }
            None if !permanent => {
                for member in members.iter().filter(|member| !member.declared) {
                    changed |= self.set_override_return(
                        &member.class_name,
                        key,
                        is_static,
                        &PhpType::Mixed,
                    );
                }
            }
            None => {
                // PHP's override rules make every member's type a subtype of a declared root's,
                // so that type holds them all. A declared `array` may carry a body-refined
                // element type, which is not such a bound, so container roots box instead.
                let physical = members
                    .iter()
                    .find(|member| member.class_name == root)
                    .filter(|member| member.declared)
                    .and_then(|member| member.own_type.clone())
                    .filter(|ty| !matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }))
                    .unwrap_or(PhpType::Mixed);
                for member in &members {
                    changed |=
                        self.set_override_return(&member.class_name, key, is_static, &physical);
                    if member.impl_class.is_none() {
                        self.override_unified_abstracts.insert((
                            member.class_name.clone(),
                            key.to_string(),
                            is_static,
                        ));
                    }
                    let (Some(impl_class), Some(own_type)) = (&member.impl_class, &member.own_type)
                    else {
                        continue;
                    };
                    if member.declared && own_type != &physical {
                        if let Some(info) = self.classes.get_mut(&member.class_name) {
                            info.override_return_guards
                                .insert((key.to_string(), is_static), own_type.clone());
                        }
                    }
                    self.override_return_slot_types.insert(
                        (impl_class.clone(), key.to_string(), is_static),
                        physical.clone(),
                    );
                }
            }
        }
        changed
    }

    /// Describes `class_name`'s contribution to a slot, or `None` when the slot must not be
    /// rewritten because this member's return contract is not a plain value.
    fn override_slot_member(
        &self,
        class_name: &str,
        key: &str,
        is_static: bool,
    ) -> Option<SlotMember> {
        let info = self.classes.get(class_name)?;
        let (methods, _) = method_tables(info, is_static);
        let sig = methods.get(key)?;
        let is_abstract = if is_static {
            info.abstract_static_methods.contains(key)
        } else {
            info.abstract_methods.contains(key)
        };
        let impl_class = if is_abstract {
            None
        } else {
            let impl_map = if is_static {
                &info.static_method_impl_classes
            } else {
                &info.method_impl_classes
            };
            Some(impl_map.get(key).cloned().unwrap_or_else(|| class_name.to_string()))
        };
        let owner = impl_class.as_deref().unwrap_or(class_name);
        let owner_info = self.classes.get(owner)?;
        if !override_return_is_plain_value(sig)
            || self.override_return_is_late_static(info, key, is_static)
            || self.override_return_is_interface_typed(info, key, is_static)
            || owner_info.is_internal
            || info.is_internal
            || owner.contains('<')
        {
            return None;
        }
        let own_type = if sig.declared_return {
            Some(
                info.override_return_guards
                    .get(&(key.to_string(), is_static))
                    .cloned()
                    .unwrap_or_else(|| sig.return_type.clone()),
            )
        } else if is_abstract {
            None
        } else {
            Some(sig.return_type.clone())
        };
        let syntactically_exact = sig.declared_return
            || is_abstract
            || owner_info
                .method_decls
                .iter()
                .find(|decl| {
                    decl.is_static == is_static && crate::names::php_symbol_key(&decl.name) == key
                })
                .is_some_and(|decl| {
                    super::inference::syntactic::returns_are_syntactically_exact(&decl.body)
                });
        Some(SlotMember {
            syntactically_exact,
            class_name: class_name.to_string(),
            impl_class,
            declared: sig.declared_return,
            own_type,
        })
    }

    /// Whether `info`'s `key` declares a late-static (`static`) return, which call sites rebind
    /// to the receiver's class from the return syntax rather than from the signature.
    fn override_return_is_late_static(&self, info: &ClassInfo, key: &str, is_static: bool) -> bool {
        if is_static {
            info.late_static_static_method_returns.contains_key(key)
        } else {
            info.late_static_method_returns.contains_key(key)
        }
    }

    /// Whether an interface `info` implements declares `key` with a non-boxed return. Calls
    /// through that interface read the implementation's result with the interface's type, and
    /// its method-table wrapper only boxes narrower results into `Mixed`, never unboxes.
    fn override_return_is_interface_typed(
        &self,
        info: &ClassInfo,
        key: &str,
        is_static: bool,
    ) -> bool {
        !is_static
            && info.interfaces.iter().any(|name| {
                self.interfaces.get(name).and_then(|iface| iface.methods.get(key)).is_some_and(
                    |sig| !matches!(sig.return_type.codegen_repr(), PhpType::Mixed),
                )
            })
    }

    /// Returns `Some(agreed)` when every member already returns a representation its
    /// ancestors' callers read correctly; the inner value is the type an untyped abstract
    /// member should take (the members' single known type, or the nearest common class or
    /// interface of their object returns), or `None` when no member has one to offer.
    /// Returns `None` when the slot must widen.
    fn agreed_override_return(&self, members: &[SlotMember]) -> Option<Option<PhpType>> {
        let by_class: BTreeMap<&str, &SlotMember> = members
            .iter()
            .map(|member| (member.class_name.as_str(), member))
            .collect();
        for member in members {
            let Some(child_type) = &member.own_type else {
                continue;
            };
            let mut current = self
                .classes
                .get(&member.class_name)
                .and_then(|info| info.parent.clone());
            let mut seen = std::collections::HashSet::new();
            while let Some(ancestor) = current {
                if !seen.insert(ancestor.clone()) {
                    break;
                }
                let Some(ancestor_member) = by_class.get(ancestor.as_str()) else {
                    break;
                };
                if let Some(ancestor_type) = &ancestor_member.own_type {
                    if !self.override_return_fits(child_type, ancestor_type) {
                        return None;
                    }
                }
                current = self.classes.get(&ancestor).and_then(|info| info.parent.clone());
            }
        }
        let has_unknown = members.iter().any(|member| member.own_type.is_none());
        if !has_unknown {
            return Some(None);
        }
        // An untyped abstract member is called with whatever its descendants return, so they
        // must agree exactly (a `never` member returns nothing and agrees with anything).
        let mut known = members
            .iter()
            .filter_map(|member| member.own_type.as_ref())
            .filter(|ty| **ty != PhpType::Never);
        let Some(first) = known.next() else {
            return Some(None);
        };
        let mut agreed = first.clone();
        for ty in known {
            agreed = match (&agreed, ty) {
                _ if agreed == *ty => agreed,
                // Sibling `return $this` overrides keep one object representation; the
                // abstract member reads them as their nearest common class or interface.
                (PhpType::Object(left), PhpType::Object(right)) => {
                    self.common_object_type(left, right)?
                }
                _ => return None,
            };
        }
        Some(Some(agreed))
    }

    /// Whether a caller expecting `ancestor` reads a `child` return correctly: the same type,
    /// `never`, an object of the same class family, or a union whose members pair up that way
    /// (`?Kind` under `?UnitEnum`), which keeps the same representation.
    fn override_return_fits(&self, child: &PhpType, ancestor: &PhpType) -> bool {
        if child == ancestor || *child == PhpType::Never {
            return true;
        }
        match (child, ancestor) {
            (PhpType::Object(child_class), PhpType::Object(ancestor_class)) => {
                self.object_is_a(child_class, ancestor_class)
            }
            (PhpType::Union(child_members), PhpType::Union(ancestor_members))
                if child_members.len() == ancestor_members.len() =>
            {
                // Members pair up one-to-one in any order (`Kind|null` under `?UnitEnum`).
                let mut unused: Vec<&PhpType> = ancestor_members.iter().collect();
                child_members.iter().all(|child| {
                    let found = unused.iter().position(|ancestor| {
                        child == *ancestor || self.override_return_fits(child, ancestor)
                    });
                    found.map(|index| unused.swap_remove(index)).is_some()
                })
            }
            _ => false,
        }
    }

    /// The published return type of `class_name::key`.
    fn override_return_of(&self, class_name: &str, key: &str, is_static: bool) -> Option<&PhpType> {
        let info = self.classes.get(class_name)?;
        method_tables(info, is_static).0.get(key).map(|sig| &sig.return_type)
    }

    /// Sets the published return type of `class_name::key`; returns `true` when it changed.
    fn set_override_return(
        &mut self,
        class_name: &str,
        key: &str,
        is_static: bool,
        return_type: &PhpType,
    ) -> bool {
        let Some(info) = self.classes.get_mut(class_name) else {
            return false;
        };
        let methods = if is_static {
            &mut info.static_methods
        } else {
            &mut info.methods
        };
        match methods.get_mut(key) {
            Some(sig) if sig.return_type != *return_type => {
                sig.return_type = return_type.clone();
                true
            }
            _ => false,
        }
    }
}

/// The method signatures and visibilities of one dispatch kind.
fn method_tables(
    info: &ClassInfo,
    is_static: bool,
) -> (
    &std::collections::HashMap<String, FunctionSig>,
    &std::collections::HashMap<String, Visibility>,
) {
    if is_static {
        (&info.static_methods, &info.static_method_visibilities)
    } else {
        (&info.methods, &info.method_visibilities)
    }
}

/// Whether a member returns an ordinary value this pass may re-represent. Reference returns
/// carry a cell, and generators return a coroutine whose body ABI is fixed elsewhere.
fn override_return_is_plain_value(sig: &FunctionSig) -> bool {
    !sig.by_ref_return && !sig.is_generator
}

#[cfg(test)]
#[path = "override_returns_tests.rs"]
mod tests;
