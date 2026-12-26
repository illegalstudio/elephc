//! Purpose:
//! Decides which function bodies read a class member whose inferred type moved after they were
//! walked, by comparing the member names a body mentions with the members that changed.
//!
//! Called from:
//! - `crate::types::checker::driver::settle`.
//!
//! Key details:
//! - Members are matched by name, not by receiver class: a false match costs one more walk, while
//!   a missed one keeps a stale signature and miscompiles the caller.
//! - Members PHP reaches without naming them (`offsetGet()`, `getIterator()`, `__get()`, …) are
//!   read by every body.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::magic_constants::walker::{walk_statement, Pass};
use crate::names::php_symbol_key;
use crate::parser::ast::{CallableTarget, Expr, ExprKind, MagicConstant, Stmt};
use crate::span::Span;
use crate::types::{ClassInfo, PhpType};

/// Method keys an expression can reach without spelling their name.
const IMPLICIT_METHODS: [&str; 9] = [
    "__call", "__callstatic", "__get", "__invoke", "current", "getiterator", "key", "offsetget",
    "__tostring",
];

/// The member names one function body mentions, nested closures included.
#[derive(Default)]
pub(super) struct BodyMembers {
    /// Folded method names, and folded string literals that may name a method of a callable.
    methods: HashSet<String>,
    /// Property names, and string literals that may name a dynamic property.
    properties: HashSet<String>,
}

/// Collects member names through the exhaustive AST walker. The rebuilt tree is discarded.
struct Collector(RefCell<BodyMembers>);

impl BodyMembers {
    /// Collects the members named anywhere in `body`.
    pub(super) fn collect(body: &[Stmt]) -> Self {
        let mut collector = Collector(RefCell::default());
        for stmt in body {
            walk_statement(stmt.clone(), &mut collector);
        }
        collector.0.into_inner()
    }
}

impl Pass for Collector {
    /// Records the member an access, call or first-class callable names.
    fn transform_expr(&self, expr: Expr) -> Expr {
        let mut members = self.0.borrow_mut();
        match &expr.kind {
            ExprKind::MethodCall { method, .. }
            | ExprKind::NullsafeMethodCall { method, .. }
            | ExprKind::StaticMethodCall { method, .. }
            | ExprKind::FirstClassCallable(
                CallableTarget::StaticMethod { method, .. } | CallableTarget::Method { method, .. },
            ) => {
                members.methods.insert(php_symbol_key(method));
            }
            ExprKind::PropertyAccess { property, .. }
            | ExprKind::NullsafePropertyAccess { property, .. }
            | ExprKind::StaticPropertyAccess { property, .. } => {
                members.properties.insert(property.clone());
            }
            _ => {}
        }
        drop(members);
        expr
    }

    /// Magic constants are lowered before type checking and name no member.
    fn transform_magic(&self, _span: Span, constant: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(constant)
    }

    /// Records a literal that may name a member: `[$o, 'm']`, `'C::m'`, `$o->{'p'}`.
    fn transform_string(&self, value: String) -> ExprKind {
        let member = value.rsplit("::").next().unwrap_or(&value);
        let mut members = self.0.borrow_mut();
        members.methods.insert(php_symbol_key(member));
        members.properties.insert(member.to_string());
        drop(members);
        ExprKind::StringLiteral(value)
    }
}

/// The members whose inferred type differs between two states of the class table.
pub(super) struct MovedMembers {
    methods: HashSet<String>,
    properties: HashSet<String>,
}

impl MovedMembers {
    /// Compares method returns (callable-return metadata included) and property types.
    pub(super) fn between(
        before: &HashMap<String, ClassInfo>,
        after: &HashMap<String, ClassInfo>,
    ) -> Self {
        let mut moved = Self { methods: HashSet::new(), properties: HashSet::new() };
        for (name, info) in after {
            // A class registered since then had no reader before it existed.
            let Some(old) = before.get(name) else {
                continue;
            };
            for (methods, old_methods) in
                [(&info.methods, &old.methods), (&info.static_methods, &old.static_methods)]
            {
                moved.methods.extend(
                    methods
                        .iter()
                        .filter(|(key, sig)| {
                            old_methods.get(*key).map(|old| &old.return_type)
                                != Some(&sig.return_type)
                                || info.callable_method_return_sigs.get(*key)
                                    != old.callable_method_return_sigs.get(*key)
                                || info.callable_array_method_return_sigs.get(*key)
                                    != old.callable_array_method_return_sigs.get(*key)
                        })
                        .map(|(key, _)| key.clone()),
                );
            }
            moved.record_properties(&old.properties, &info.properties);
            moved.record_properties(&old.static_properties, &info.static_properties);
        }
        moved
    }

    /// Records the properties of one layout whose type changed. Slots keep their order.
    fn record_properties(&mut self, before: &[(String, PhpType)], after: &[(String, PhpType)]) {
        self.properties.extend(
            after
                .iter()
                .enumerate()
                .filter(|(slot, property)| before.get(*slot) != Some(property))
                .map(|(_, (name, _))| name.clone()),
        );
    }

    /// Reports whether a body naming `members` can have read a moved type.
    pub(super) fn are_read_by(&self, members: &BodyMembers) -> bool {
        IMPLICIT_METHODS.iter().any(|method| self.methods.contains(*method))
            || !self.methods.is_disjoint(&members.methods)
            || !self.properties.is_disjoint(&members.properties)
    }
}
