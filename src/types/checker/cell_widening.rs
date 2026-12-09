//! Purpose:
//! Boxes the reference cell of a whole alias group when one of its names stores a value the cell's
//! first-store type cannot hold (`null`, another scalar type, an `int|null` read of an unbound
//! local).
//!
//! Called from:
//! - `merge_local_assignment_type` (a store into a name whose storage is a reference cell),
//!   `check_static_var` and the array element write checks, which ask for the widening.
//! - The body walkers (function, method, top level), which walk the body again once a request
//!   was raised.
//!
//! Key details:
//! - A PHP reference has no type, so a `null` stored through `$q` after `$q = &$r` with `$r = 1`
//!   is the value of `$r` too. elephc types a cell by the first store it sees, and a store it
//!   cannot represent used to be either the hard `cannot reassign` error or, worse, a silent
//!   `0` (a `null` into an `int` cell) or a raw box pointer (a string into an `int` cell).
//! - The decision needs the stored value's type, which only the checker's walk knows, and the
//!   cell is typed at its FIRST store, so the body is walked again with the group bound `Mixed`
//!   from the start. One-typed groups never raise a request and keep their unboxed cells.
//! - The group is every name linked to the stored one by a `$a = &$b` between plain locals, plus
//!   the same name in the enclosing body when the name is a `use (&$x)` capture. Both sides must
//!   agree on one boxed cell, or a box pointer would be written through the alias as a scalar.
//! - Only a body walker that can walk again answers a request. Without one the caller keeps the
//!   refusal it had before, which is loud, never a wrong value.

use crate::parser::ast::visit::{walk_nodes, Node};
use crate::parser::ast::{ExprKind, Stmt, StmtKind};
use crate::types::PhpType;

use super::Checker;

/// How many times one body is walked again for widening requests before the checker gives up and
/// keeps the refusal. A request only ever adds names to the forced set, so the walk converges in
/// a handful of rounds; the bound guards a bug, not a real program.
const MAX_CELL_WIDENING_ROUNDS: u8 = 6;

/// State of one body walker's repeat loop, handed back to [`Checker::end_cell_walk`].
pub(crate) struct CellWalk {
    /// The pending flag of the enclosing walker, restored when this one ends.
    saved_pending: bool,
    /// Whether this walker counts as one that can answer a request.
    enabled: bool,
    /// Walks repeated so far.
    rounds: u8,
}

/// Returns whether a body holds a shape that can raise a cell widening request: a `$a = &$b`
/// between plain locals, a `static` declaration, or a closure that captures by reference.
///
/// Syntactic and cheap, so a walker only snapshots its entry environment (to walk again) for the
/// bodies that can need it. Closure bodies are included: a request raised inside one is answered
/// by the walk of the function around it.
pub(crate) fn body_has_cell_shapes(body: &[Stmt]) -> bool {
    let mut found = false;
    walk_nodes(body, &mut |node| {
        if found {
            return;
        }
        found = match node {
            Node::Stmt(stmt) => match &stmt.kind {
                StmtKind::RefAssign { source, .. } => matches!(source.kind, ExprKind::Variable(_)),
                StmtKind::StaticVar { .. } => true,
                _ => false,
            },
            Node::Expr(expr) => matches!(
                &expr.kind,
                ExprKind::Closure { capture_refs, .. } if !capture_refs.is_empty()
            ),
        };
    });
    found
}

impl Checker {
    /// Opens a walker's repeat loop. `enabled` is false for a body that cannot raise a request, so
    /// it costs nothing there.
    pub(crate) fn begin_cell_walk(&mut self, enabled: bool) -> CellWalk {
        let saved_pending = std::mem::replace(&mut self.cell_widen_pending, false);
        if enabled {
            self.cell_widen_walkers += 1;
        }
        CellWalk { saved_pending, enabled, rounds: 0 }
    }

    /// Returns whether the walk that just ended raised a request and must run again. The forced
    /// set is first closed over every alias pair the walk met.
    pub(crate) fn cell_walk_repeats(&mut self, walk: &mut CellWalk) -> bool {
        if !walk.enabled || !self.cell_widen_pending {
            return false;
        }
        self.cell_widen_pending = false;
        if walk.rounds >= MAX_CELL_WIDENING_ROUNDS {
            return false;
        }
        walk.rounds += 1;
        if std::env::var_os("ELEPHC_TRACE_CELLS").is_some() {
            eprintln!("[cell-widen] walk again, round {}", walk.rounds);
        }
        self.close_forced_cells();
        true
    }

    /// Closes a walker's repeat loop and restores the enclosing walker's pending flag.
    pub(crate) fn end_cell_walk(&mut self, walk: CellWalk) {
        if walk.enabled {
            self.cell_widen_walkers -= 1;
        }
        self.cell_widen_pending = walk.saved_pending;
    }

    /// Returns whether `name` is bound to a reference cell the current body cannot re-represent:
    /// the target of a `$a = &$b`, a `static` local, or a `use (&$x)` capture of this closure.
    pub(crate) fn name_is_fixed_cell(&self, name: &str) -> bool {
        self.ref_assign_aliased_locals.contains(name)
            || self.static_local_names.contains(name)
            || self.current_capture_refs.contains(name)
    }

    /// Returns whether `name` is, or is `=&`-aliased to, the by-reference variadic parameter of the
    /// body. That parameter's slot holds the raw array of the callers' reference markers, which is
    /// the ABI and cannot become a boxed cell, so a group containing it keeps its typed cells.
    fn cell_group_has_ref_variadic(&self, name: &str) -> bool {
        let Some(variadic) = self.current_ref_variadic.as_deref() else {
            return false;
        };
        let scope = &self.current_loop_storage_scope;
        let mut seen = vec![name.to_string()];
        let mut index = 0;
        while index < seen.len() {
            let current = seen[index].clone();
            index += 1;
            if current == variadic {
                return true;
            }
            for (pair_scope, a, b) in &self.ref_alias_pairs {
                if pair_scope != scope {
                    continue;
                }
                let other = if *a == current { b } else if *b == current { a } else { continue };
                if !seen.contains(other) {
                    seen.push(other.clone());
                }
            }
        }
        false
    }

    /// Returns whether `name`'s cell is already forced boxed `Mixed` in the current scope.
    pub(crate) fn cell_is_forced_mixed(&self, name: &str) -> bool {
        !self.forced_mixed_cells.is_empty()
            && self
                .forced_mixed_cells
                .contains(&(self.current_loop_storage_scope.clone(), name.to_string()))
    }

    /// Returns whether `name` is a shared cell that a walker can still ask to be boxed.
    pub(crate) fn cell_can_widen(&self, name: &str) -> bool {
        self.cell_widen_walkers > 0
            && !self.strict_locals
            && !self.cell_group_has_ref_variadic(name)
            && self.name_is_fixed_cell(name)
            && !self.cell_is_forced_mixed(name)
            && !self.alias_group_holds_raw_array_ref_param(name)
            && !self
                .non_variable_ref_targets
                .contains(&(self.current_loop_storage_scope.clone(), name.to_string()))
    }

    /// Returns whether `name`, or a name `$a = &$b` links it to, is a by-reference parameter that
    /// arrives as a raw array (a by-reference variadic collector). Its slot is part of the call
    /// ABI, so the group's cell stays a raw-array cell: boxing it `Mixed` left the parameter
    /// reading `null` (`$alias =& $items; $alias['k'] = 1;`).
    fn alias_group_holds_raw_array_ref_param(&self, name: &str) -> bool {
        if self.raw_array_ref_params.is_empty() {
            return false;
        }
        let scope = &self.current_loop_storage_scope;
        let mut group: Vec<&str> = vec![name];
        let mut index = 0;
        while index < group.len() {
            let current = group[index];
            index += 1;
            if self.raw_array_ref_params.contains(current) {
                return true;
            }
            for (pair_scope, a, b) in &self.ref_alias_pairs {
                if pair_scope != scope {
                    continue;
                }
                let other = if a == current {
                    b
                } else if b == current {
                    a
                } else {
                    continue;
                };
                if !group.contains(&other.as_str()) {
                    group.push(other.as_str());
                }
            }
        }
        false
    }

    /// Returns whether storing `stored` into the cell `name` holds as `existing` cannot be done
    /// without boxing the cell: the stored value is another representation, or a `null` that the
    /// cell's raw word cannot hold.
    pub(crate) fn cell_store_needs_widening(
        &self,
        name: &str,
        existing: &PhpType,
        stored: &PhpType,
    ) -> bool {
        self.cell_can_widen(name) && self.cell_store_unrepresentable(name, existing, stored)
    }

    /// Returns whether `stored` does not fit the representation the cell of `name` was bound with
    /// (another scalar kind, an array of another element type, a `null` its raw word cannot hold).
    pub(crate) fn cell_store_unrepresentable(
        &self,
        name: &str,
        existing: &PhpType,
        stored: &PhpType,
    ) -> bool {
        // The cell's representation is the one it was bound with: the environment's own view of
        // the name may have drifted since (`$r += $i` leaves an `int|float` over an `int` cell).
        let birth = self
            .cell_birth_types
            .get(&(self.current_loop_storage_scope.clone(), name.to_string()));
        let existing = birth.unwrap_or(existing);
        let cell = existing.codegen_repr();
        if matches!(cell, PhpType::Mixed | PhpType::Never) {
            return false;
        }
        // A store the merge accepts keeps the representation the program had before this
        // feature (numeric counters that a `+` leaves `int|float`, an int stored into a float
        // cell, ...): only what the merge refuses, or a `null` the cell's word cannot hold,
        // needs a boxed cell.
        match self.merged_assignment_type(existing, stored) {
            None => true,
            Some(_) => {
                let plain = |ty: &PhpType| matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool);
                // A plain scalar of another kind (a float into an int cell, a string into a bool
                // one) is a different representation, whatever the merge makes of the two.
                if plain(stored) && plain(&cell) && stored.codegen_repr() != cell
                    && !(cell == PhpType::Float && *stored == PhpType::Int)
                {
                    return true;
                }
                let carries_null = matches!(stored, PhpType::Void)
                    || Self::union_contains_void(stored);
                let cell_holds_null = matches!(cell, PhpType::TaggedScalar | PhpType::Void)
                    || Self::union_contains_void(existing);
                carries_null && !cell_holds_null
            }
        }
    }

    /// Records that the cell of `name` (and of every name aliased to it) must be boxed `Mixed`,
    /// and asks the enclosing walker to walk the body again. Returns `false`, changing nothing,
    /// when no walker can answer.
    pub(crate) fn request_cell_widening(&mut self, name: &str) -> bool {
        if self.cell_widen_walkers == 0 || self.strict_locals {
            return false;
        }
        let scope = self.current_loop_storage_scope.clone();
        if std::env::var_os("ELEPHC_TRACE_CELLS").is_some() {
            eprintln!("[cell-widen] request {scope} ${name}");
        }
        self.force_cell(&scope, name);
        self.cell_widen_pending = true;
        true
    }

    /// Forces one `(scope, name)` cell and publishes the storage contract EIR lowering reads.
    fn force_cell(&mut self, scope: &str, name: &str) {
        let key = (scope.to_string(), name.to_string());
        if self.forced_mixed_cells.insert(key.clone()) {
            self.by_ref_local_storage_types.insert(key, PhpType::Mixed);
        }
    }

    /// Spreads the forced set along alias pairs and capture links until nothing changes.
    fn close_forced_cells(&mut self) {
        loop {
            let mut added: Vec<(String, String)> = Vec::new();
            for (scope, a, b) in &self.ref_alias_pairs {
                let a_forced = self.forced_mixed_cells.contains(&(scope.clone(), a.clone()));
                let b_forced = self.forced_mixed_cells.contains(&(scope.clone(), b.clone()));
                if a_forced && !b_forced {
                    added.push((scope.clone(), b.clone()));
                } else if b_forced && !a_forced {
                    added.push((scope.clone(), a.clone()));
                }
            }
            for (inner, parent, name) in &self.capture_links {
                if self.forced_mixed_cells.contains(&(inner.clone(), name.clone()))
                    && !self.forced_mixed_cells.contains(&(parent.clone(), name.clone()))
                {
                    added.push((parent.clone(), name.clone()));
                }
            }
            if added.is_empty() {
                return;
            }
            for (scope, name) in added {
                self.force_cell(&scope, &name);
            }
        }
    }

    /// Records the type a shared cell is first bound with, for [`Self::widen_cell_after_element_write`].
    pub(crate) fn note_cell_birth(&mut self, name: &str, ty: &PhpType) {
        self.cell_birth_types
            .entry((self.current_loop_storage_scope.clone(), name.to_string()))
            .or_insert_with(|| ty.clone());
    }

    /// After an element write (`$q[] = $v`, `$q[$k] = $v`) into a name whose storage is a shared
    /// reference cell: when the write changed the array's representation (an `array<int>` that
    /// takes a `null` becomes `array<mixed>`), the cell cannot follow it, so the whole cell is
    /// boxed `Mixed` and the body walked again.
    pub(crate) fn widen_cell_after_element_write(
        &mut self,
        name: &str,
        before: Option<PhpType>,
        env: &mut crate::types::TypeEnv,
    ) {
        let (Some(before), Some(after)) = (before, env.get(name).cloned()) else {
            return;
        };
        // The cell is measured against the type it was bound with, not against the environment's
        // view just before this write, which an earlier loop pass may already have widened.
        let before = self
            .cell_birth_types
            .get(&(self.current_loop_storage_scope.clone(), name.to_string()))
            .cloned()
            .unwrap_or(before);
        if before == after
            || before.codegen_repr() == after.codegen_repr()
            || before.codegen_repr() == PhpType::Mixed
            || !self.cell_can_widen(name)
        {
            return;
        }
        if self.request_cell_widening(name) {
            env.insert(name.to_string(), PhpType::Mixed);
        }
    }
}
