//! Purpose:
//! Tracks which types the stores of a body give its `static` locals, so a read at the start of
//! the next call is not typed from the initializer alone.
//!
//! Called from:
//! - Local, `list()`, `foreach` and increment stores, and the end of every statement, which
//!   record what a static receives (`record_static_store`, `record_static_arrays`).
//! - `stmt_check::assignments::locals::check_static_var`, which binds the declaration to the
//!   recorded type (`static_declaration_type`).
//!
//! Key details:
//! - A static keeps its last value across calls, so its declaration is entered with every type
//!   any store of the body produces, including stores written after it.
//! - Facts are keyed by (scope, name) and only widen, in at most a few steps. They count as walk
//!   denials (`Checker::promotable_view_denials_within`), so the body is walked again until they
//!   are stable and every read and return is typed from the final storage.
//! - EIR lowering boxes the storage on its own evidence (`ir_lower::numeric_storage`); the two
//!   agree on what a read may hold, not on a shared table.
//! - An `int &` parameter needs the raw integer, so it pins a static that only arithmetic
//!   widened (`pin_static_integer`). That happens once per static, after which its facts widen
//!   again as usual, so the walks still converge.
//! - `--strict-locals` keeps refusing a store no merge accepts, so such a store widens nothing.

use super::Checker;
use crate::parser::ast::{BinOp, Expr, ExprKind};
use crate::types::{loop_storage_scope_is_within, PhpType, TypeEnv};

/// The declared type of one static and the wider type its stores need, if any.
#[derive(Clone, Debug)]
pub struct StaticStorageFact {
    initializer: PhpType,
    widened: Option<PhpType>,
    /// Whether every widening so far came from integer arithmetic that may overflow.
    arithmetic_only: bool,
    /// Whether an `int &` parameter addresses the static, so arithmetic keeps it an `int`.
    pinned_int: bool,
    /// Whether the rest of this walk says nothing about the static: `$name = &...` bound the
    /// name to other storage, or the static was just pinned.
    settled: bool,
    revisions: usize,
}

impl Checker {
    /// Returns the type `static $name = <init>` binds, given what earlier walks saw stored.
    pub(crate) fn static_declaration_type(&mut self, name: &str, initializer: PhpType) -> PhpType {
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        let fact = self.static_storage_facts.entry(key).or_insert_with(|| StaticStorageFact {
            initializer: initializer.clone(),
            widened: None,
            arithmetic_only: true,
            pinned_int: false,
            settled: false,
            revisions: 0,
        });
        fact.settled = false;
        fact.initializer = initializer.clone();
        fact.widened.clone().unwrap_or(initializer)
    }

    /// Records an assignment to `name`, telling integer arithmetic from other `mixed` values.
    pub(crate) fn record_static_assignment(
        &mut self, name: &str, stored: &PhpType, value: &Expr, env: &TypeEnv,
    ) {
        if !self.static_local_names.contains(name) {
            return;
        }
        if *stored == PhpType::Mixed && self.is_static_integer_arithmetic(name, value, env) {
            self.record_static_store(name, &PhpType::Union(vec![PhpType::Int, PhpType::Float]));
        } else {
            self.record_static_store(name, stored);
        }
    }

    /// Returns whether `value` adds, subtracts or multiplies integers and the static itself, so
    /// that it is an `int` unless the operation overflows.
    fn is_static_integer_arithmetic(&mut self, name: &str, value: &Expr, env: &TypeEnv) -> bool {
        let ExprKind::BinaryOp { left, op: BinOp::Add | BinOp::Sub | BinOp::Mul, right } = &value.kind
        else {
            return false;
        };
        [left, right].into_iter().all(|operand| match &operand.kind {
            ExprKind::Variable(read) if read == name => env.get(name)
                .is_some_and(|ty| *ty == PhpType::Int || ty.is_int_float_union()),
            ExprKind::BinaryOp { op: BinOp::Add | BinOp::Sub | BinOp::Mul, .. } => {
                self.is_static_integer_arithmetic(name, operand, env)
            }
            _ => matches!(self.infer_type(operand, env), Ok(PhpType::Int)),
        })
    }

    /// Records a value of type `stored` written to `name`, when it is a static of this body.
    pub(crate) fn record_static_store(&mut self, name: &str, stored: &PhpType) {
        if !self.static_local_names.contains(name) {
            return;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        let Some(fact) = self.static_storage_facts.get(&key) else { return; };
        if fact.settled || (fact.pinned_int && stored.is_int_float_union()) {
            return;
        }
        let current = fact.widened.as_ref().unwrap_or(&fact.initializer).clone();
        if same_static_storage(&current, stored) {
            return;
        }
        // `++` on an object with native arithmetic is refused for a static, which needs the
        // object's own type (`Checker::reject_unboxable_native_incdec`).
        if current == PhpType::Void
            && matches!(stored, PhpType::Object(_))
            && crate::types::object_operators::binary_plan_with_classes(
                &BinOp::Add, stored, &PhpType::Int, &self.classes,
            ).is_some()
        {
            return;
        }
        let merged = self.merged_assignment_type(&current, stored);
        if merged.is_none() && self.strict_locals {
            return;
        }
        let numeric = |ty: &PhpType| matches!(ty, PhpType::Int | PhpType::Float) || ty.is_int_float_union();
        let array = |ty: &PhpType| {
            matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }) || ty.is_php_array()
        };
        let widened = match (&current, stored) {
            _ if numeric(&current) && numeric(stored) => {
                PhpType::Union(vec![PhpType::Int, PhpType::Float])
            }
            // Lowering boxes a static whose container type changes, and a write through that box
            // may box its elements or promote it to a hash.
            _ if array(&current) && array(stored) => PhpType::php_array(),
            (PhpType::Object(_), PhpType::Object(_)) if merged.as_ref() == Some(&current) => return,
            // This includes `static $x = null; $x ??= new C();`: guards do not narrow a static,
            // so a `?C` view would refuse the returns and calls that `mixed` checks at run time.
            _ => PhpType::Mixed,
        };
        // Every step leads to a wider entry of a short chain that ends at `mixed`, so the walks
        // converge.
        let fact = self.static_storage_facts.get_mut(&key).expect("the fact was just read");
        fact.revisions += 1;
        fact.arithmetic_only &= stored.is_int_float_union();
        fact.widened = Some(widened);
    }

    /// Records that `$name = &...` replaced the binding, so later stores miss the static.
    pub(crate) fn record_static_rebinding(&mut self, name: &str) {
        if self.local_conditional_depth > 0 || !self.static_local_names.contains(name) {
            return;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        if let Some(fact) = self.static_storage_facts.get_mut(&key) {
            fact.settled = true;
        }
    }

    /// Keeps a static an `int` when an `int &` parameter addresses its storage and only
    /// arithmetic widened it.
    ///
    /// The callee reads and writes the raw integer, so lowering narrows such arithmetic, as it
    /// does for any `int` reference (`LoweringContext::typed_static_cells`).
    pub(crate) fn pin_static_integer(&mut self, expected: &PhpType, arg: &Expr) {
        let ExprKind::Variable(name) = &arg.kind else { return; };
        if *expected != PhpType::Int || !self.static_local_names.contains(name) {
            return;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        if let Some(fact) = self.static_storage_facts.get_mut(&key) {
            if fact.widened.is_some() && fact.arithmetic_only && fact.initializer == PhpType::Int {
                fact.widened = None;
                fact.pinned_int = true;
                // The rest of this walk still computes with the wider type; the next one decides.
                fact.settled = true;
                fact.revisions += 1;
            }
        }
    }

    /// Records the container types the statics of this body hold after a statement, which covers
    /// element writes and mutating builtins that retype their array in place.
    pub(crate) fn record_static_arrays(&mut self, env: &TypeEnv) {
        if self.static_local_names.is_empty() {
            return;
        }
        let mut names: Vec<_> = self.static_local_names.iter().cloned().collect();
        names.sort();
        for name in names {
            if let Some(ty @ (PhpType::Array(_) | PhpType::AssocArray { .. })) = env.get(&name) {
                let key = (self.current_loop_storage_scope.clone(), name.clone());
                let container = self.static_storage_facts.get(&key).is_some_and(|fact| {
                    matches!(fact.initializer, PhpType::Array(_) | PhpType::AssocArray { .. })
                });
                if container {
                    self.record_static_store(&name, &ty.clone());
                }
            }
        }
    }

    /// Returns whether a static of the current body is stored wider than its initializer's type.
    pub(crate) fn body_retypes_static(&self) -> bool {
        self.static_storage_facts.iter()
            .any(|((scope, _), fact)| *scope == self.current_loop_storage_scope && fact.widened.is_some())
    }

    /// Counts how often the statics of `scope` and its lexical closures were widened.
    pub(crate) fn static_storage_revisions_within(&self, scope: &str) -> usize {
        self.static_storage_facts.iter()
            .filter(|((walked, _), _)| loop_storage_scope_is_within(walked, scope))
            .map(|(_, fact)| fact.revisions)
            .sum()
    }

    /// Counts how often any static of the program was widened.
    pub(crate) fn static_storage_revisions(&self) -> usize {
        self.static_storage_facts.values().map(|fact| fact.revisions).sum()
    }
}

/// Returns whether storage typed `current` already describes a value typed `stored`.
fn same_static_storage(current: &PhpType, stored: &PhpType) -> bool {
    current == stored
        || matches!(current, PhpType::Mixed)
        || matches!((current, stored), (PhpType::Bool | PhpType::False, PhpType::Bool | PhpType::False))
        || (current.is_int_float_union() && matches!(stored, PhpType::Int | PhpType::Float))
        || (current.is_php_array() && matches!(stored, PhpType::Array(_) | PhpType::AssocArray { .. }))
        || matches!(current, PhpType::Union(members) if members.contains(stored))
        || matches!(stored, PhpType::Never)
}
