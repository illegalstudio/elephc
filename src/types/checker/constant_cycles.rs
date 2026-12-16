//! Purpose:
//! Finds class-like constants whose initializers lead back to themselves.
//!
//! Called from:
//! - Scoped-constant inference, which refuses a checked read of such a constant.
//! - Typed-constant validation, which leaves an unread cycle alone.
//! - `LoweringContext::scoped_constant_value`, for reads the checker does not infer, such as an
//!   untyped property default.
//!
//! Key details:
//! - PHP evaluates an initializer on the first read and throws `Cannot declare self-referencing
//!   constant` there, so a cycle that nothing reads is legal.
//! - Inference and lowering follow initializers without a bound, so both ask here first.
//! - The reported reference is the one PHP names: the first constant met a second time while the
//!   initializer is evaluated. The constant being read does not count as met.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::parser::ast::{Expr, ExprKind, StaticReceiver};
use crate::span::Span;
use crate::types::{ClassInfo, EnumInfo, InterfaceInfo};

use super::loop_storage::visit_child_expressions;

/// A constant identified by the class or interface that declares it.
type ConstantKey<'a> = (&'a str, &'a str);

/// The declared class-like types a constant reference resolves through.
pub(crate) struct ConstantScopes<'a> {
    pub(crate) classes: &'a HashMap<String, ClassInfo>,
    pub(crate) interfaces: &'a HashMap<String, InterfaceInfo>,
    pub(crate) enums: &'a HashMap<String, EnumInfo>,
    pub(crate) finite: &'a FiniteConstants,
}

/// Constants already proven to reach a value, by declaring class, kept across walks so a chain
/// of constants is followed once.
#[derive(Default)]
pub(crate) struct FiniteConstants(RefCell<HashMap<String, HashSet<String>>>);

impl FiniteConstants {
    /// Returns whether an earlier walk proved this constant.
    fn contains(&self, (owner, name): ConstantKey<'_>) -> bool {
        self.0.borrow().get(owner).is_some_and(|names| names.contains(name))
    }

    /// Records the constants one walk proved.
    fn extend<'a>(&self, keys: impl Iterator<Item = ConstantKey<'a>>) {
        let mut proven = self.0.borrow_mut();
        for (owner, name) in keys {
            proven.entry(owner.to_string()).or_default().insert(name.to_string());
        }
    }
}

/// The constants whose initializers are being followed, and those known to end.
#[derive(Default)]
struct InitializerWalk<'a> {
    open: HashSet<ConstantKey<'a>>,
    finished: HashSet<ConstantKey<'a>>,
    /// A reference named nothing declared so far, which a later declaration may still provide.
    unresolved: bool,
}

/// What a constant reference names.
enum Declaration<'a> {
    /// An initializer and the class or interface that declares it.
    Initializer(&'a str, &'a Expr),
    /// An enum case, a value of its own.
    EnumCase,
}

impl<'a> ConstantScopes<'a> {
    /// Returns PHP's message and the reference that closes the cycle when evaluating
    /// `class_name::name` never reaches a value.
    pub(crate) fn self_reference(&self, class_name: &str, name: &str) -> Option<(String, Span)> {
        let Declaration::Initializer(owner, value) = self.declaration(class_name, name)? else {
            return None;
        };
        if self.finite.contains((owner, name)) {
            return None;
        }
        self.self_reference_in(owner, value)
    }

    /// Does the same for an initializer written in `owner`, which may be a trait: a trait's
    /// constants are in no table here.
    pub(crate) fn self_reference_in(&self, owner: &'a str, value: &'a Expr) -> Option<(String, Span)> {
        let mut walk = InitializerWalk::default();
        let closing = self.follow(owner, value, &mut walk);
        if !walk.unresolved {
            self.finite.extend(walk.finished.into_iter());
        }
        let closing = closing?;
        let reference = crate::types::deferred_defaults::source_constant_name(closing)?;
        Some((format!("Cannot declare self-referencing constant {reference}"), closing.span))
    }

    /// Follows every constant `value` reads, in source order, with `self` naming `owner`.
    fn follow(&self, owner: &'a str, value: &'a Expr, walk: &mut InitializerWalk<'a>) -> Option<&'a Expr> {
        if let ExprKind::ScopedConstantAccess { receiver, name } = &value.kind {
            let (declaring, initializer) = match self.read(owner, receiver, name) {
                Some(Declaration::Initializer(declaring, initializer)) => (declaring, initializer),
                Some(Declaration::EnumCase) => return None,
                None => {
                    walk.unresolved = true;
                    return None;
                }
            };
            let key = (declaring, name.as_str());
            if walk.finished.contains(&key) || self.finite.contains(key) {
                return None;
            }
            if !walk.open.insert(key) {
                return Some(value);
            }
            let closing = self.follow(declaring, initializer, walk);
            walk.open.remove(&key);
            if closing.is_none() {
                walk.finished.insert(key);
            }
            return closing;
        }
        let mut children = Vec::new();
        visit_child_expressions(value, &mut |child| children.push(child));
        children.into_iter().find_map(|child| self.follow(owner, child, walk))
    }

    /// Resolves one reference written in a constant of `owner`.
    fn read(&self, owner: &str, receiver: &StaticReceiver, name: &str) -> Option<Declaration<'a>> {
        match receiver {
            StaticReceiver::Named(class) => {
                self.declaration(class.as_canonical().trim_start_matches('\\'), name)
            }
            StaticReceiver::Self_ | StaticReceiver::Static => self.declaration(owner, name),
            StaticReceiver::Parent => self.declaration(self.classes.get(owner)?.parent.as_deref()?, name),
            StaticReceiver::Generic(_) | StaticReceiver::Dynamic(_) => None,
        }
    }

    /// Finds what `class_name::name` names, searching parent classes first and then interfaces.
    fn declaration(&self, class_name: &str, name: &str) -> Option<Declaration<'a>> {
        if self.enums.get(class_name)
            .is_some_and(|info| info.cases.iter().any(|case| case.name == name))
        {
            return Some(Declaration::EnumCase);
        }
        let mut current = Some(class_name);
        while let Some((class, info)) = current.and_then(|class| self.classes.get_key_value(class)) {
            if let Some(value) = info.constants.get(name) {
                return Some(Declaration::Initializer(class, value));
            }
            current = info.parent.as_deref();
        }
        let mut pending: Vec<&str> = vec![class_name];
        if let Some(info) = self.classes.get(class_name) {
            pending.extend(info.interfaces.iter().map(String::as_str));
        }
        let mut visited = HashSet::new();
        while let Some(interface) = pending.pop() {
            let Some((declaring, info)) = self.interfaces.get_key_value(interface) else { continue };
            if !visited.insert(declaring) {
                continue;
            }
            if let Some(value) = info.constants.get(name) {
                let owner = info.constant_declaring_interfaces.get(name).unwrap_or(declaring);
                return Some(Declaration::Initializer(owner, value));
            }
            pending.extend(info.parents.iter().map(String::as_str));
        }
        None
    }
}

impl super::Checker {
    /// Returns PHP's message and the closing reference when `class_name::name` is circular.
    pub(super) fn self_referencing_constant(&self, class_name: &str, name: &str) -> Option<(String, Span)> {
        self.constant_scopes().self_reference(class_name, name)
    }

    /// Returns whether an initializer written in `owner` reaches a circular constant.
    pub(super) fn initializer_is_circular(&self, owner: &str, value: &Expr) -> bool {
        self.constant_scopes().self_reference_in(owner, value).is_some()
    }

    /// Borrows the declared tables a constant reference resolves through.
    fn constant_scopes(&self) -> ConstantScopes<'_> {
        ConstantScopes {
            classes: &self.classes,
            interfaces: &self.interfaces,
            enums: &self.enums,
            finite: &self.finite_constants,
        }
    }
}
