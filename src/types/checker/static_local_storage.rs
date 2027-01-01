//! Purpose:
//! Decides the persistent storage of a `static` local whose initializer is a scalar, from every
//! value the body stores into it rather than from the initializer alone.
//!
//! Called from:
//! - `stmt_check::assignments::locals`, at the `static` declaration and at each local store.
//! - `Checker::check_stmt`, for writes that only show up in the environment (`++`, `list()`,
//!   `foreach`, by-reference arguments).
//! - The body walk drivers (functions, methods, closures through their enclosing body, and the
//!   top level), which repeat a walk that widened a static.
//!
//! Key details:
//! - A `static` local is a loop-carried local whose loop is the sequence of calls: the value a
//!   call reads at the declaration is the one an EARLIER call stored further down. The type of
//!   that read is only known once the whole body was walked, hence the repeated walk.
//! - A contract only widens (scalar, then `int|float`, then `mixed`), which bounds the repetition.
//! - A null initializer names no type for later stores, and `ir_lower::stmt::declarations::
//!   lower_static_var` always boxes it, so it reads as `mixed` from the declaration on. Tracking
//!   its stores would miss `$s[] = 1` and by-reference arguments, which leave the environment null.
//! - Passing a static to a by-reference parameter with boxed storage widens it, whatever its
//!   initializer: the callee can store any value, which the next call then reads.
//! - Empty-array initializers are boxed there too; arrays and objects keep their own rules.

use crate::types::{loop_storage_scope_is_within, PhpType, TypeEnv};

use super::Checker;

impl Checker {
    /// Registers a `static` declaration and returns the type its storage holds at that point:
    /// the initializer's type, the wider contract an earlier walk of this body recorded, or `mixed`
    /// for a null initializer.
    ///
    /// `rebinds` says the name was already bound when the statement was reached. A null static
    /// that takes over a parameter or another variable keeps its null type: lowering reuses that
    /// variable's slot, so a `mixed` read there would return the value the static replaced. A
    /// declaration a loop reaches again is already a static of this body and rebinds nothing.
    ///
    /// `aliased` says the body gives the static a second name. A store through that name is not
    /// seen as a store into the static, so a scalar one is `mixed` from the start.
    pub(crate) fn declare_static_local_storage(
        &mut self,
        name: &str,
        init_ty: PhpType,
        rebinds: bool,
        aliased: bool,
    ) -> PhpType {
        let redeclared = self.static_local_contracts.remove(name).is_some();
        if init_ty == PhpType::Void && (redeclared || !rebinds) {
            self.static_local_contracts.insert(name.to_string(), PhpType::Mixed);
            return PhpType::Mixed;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        let contract = match self.widened_static_locals.get(&key) {
            Some(widened) => widened.clone(),
            None if aliased && is_scalar_storage(&init_ty) => {
                self.widened_static_locals.insert(key, PhpType::Mixed);
                PhpType::Mixed
            }
            None if is_scalar_storage(&init_ty) => init_ty,
            None => return init_ty,
        };
        self.static_local_contracts.insert(name.to_string(), contract.clone());
        contract
    }

    /// Widens the contract of static local `name` when it cannot hold a stored `ty` unchanged,
    /// and returns the widened contract. Returns `None` when `name` is not a scalar static of
    /// this body or its contract already holds every such value.
    pub(crate) fn widen_static_local_for_store(&mut self, name: &str, ty: &PhpType) -> Option<PhpType> {
        let contract = self.static_local_contracts.get(name)?;
        if *ty == PhpType::Never || self.type_contains_values(contract, ty) {
            return None;
        }
        let numeric = |ty: &PhpType| {
            matches!(ty, PhpType::Int | PhpType::Float) || ty.is_int_float_union()
        };
        let widened = if numeric(contract) && numeric(ty) {
            PhpType::Union(vec![PhpType::Int, PhpType::Float])
        } else {
            PhpType::Mixed
        };
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        self.widened_static_locals.insert(key, widened.clone());
        self.static_local_contracts.insert(name.to_string(), widened.clone());
        Some(widened)
    }

    /// Gives static local `name` a `mixed` contract because a boxed by-reference parameter binds
    /// it. Returns false when `name` is not a static of this body.
    pub(crate) fn widen_static_local_for_reference(&mut self, name: &str) -> bool {
        if !self.static_local_names.contains_key(name) {
            return false;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        self.widened_static_locals.insert(key, PhpType::Mixed);
        self.static_local_contracts.insert(name.to_string(), PhpType::Mixed);
        true
    }

    /// Widens every static local whose environment type after a statement escapes its contract.
    /// A type installed by a flow guard describes a read, not a store, and is ignored.
    pub(crate) fn widen_static_locals_from_env(&mut self, env: &TypeEnv) {
        if self.static_local_contracts.is_empty() {
            return;
        }
        let names: Vec<String> = self.static_local_contracts.keys().cloned().collect();
        for name in names {
            let Some(ty) = env.get(&name) else { continue };
            let guard_view = self
                .narrowed_local_origins
                .get(&name)
                .is_some_and(|origin| origin.view.as_ref() == Some(ty));
            if !guard_view {
                self.widen_static_local_for_store(&name, ty);
            }
        }
    }

    /// Measures how far the statics of `scope` and its lexical closures have widened. The value
    /// only grows, so a body walk that leaves it unchanged saw the final contracts.
    pub(crate) fn static_local_widening_within(&self, scope: &str) -> usize {
        self.widened_static_locals
            .iter()
            .filter(|((walked, _), _)| loop_storage_scope_is_within(walked, scope))
            .map(|(_, ty)| if *ty == PhpType::Mixed { 2 } else { 1 })
            .sum()
    }

    /// Measures the static-local widening of the whole program, for the method fixed point.
    pub(crate) fn static_local_widening(&self) -> usize {
        self.widened_static_locals
            .values()
            .map(|ty| if *ty == PhpType::Mixed { 2 } else { 1 })
            .sum()
    }
}

/// Returns whether a static initialized with `ty` would get unboxed scalar storage.
fn is_scalar_storage(ty: &PhpType) -> bool {
    matches!(
        ty,
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str
    )
}
