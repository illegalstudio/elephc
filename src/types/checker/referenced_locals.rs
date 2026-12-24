//! Purpose:
//! Decides which ordinary locals need a boxed `Mixed` reference cell. A PHP reference has no
//! type: `$x = 0; $a = &$x; $a = 1.5;` leaves a float in `$x`, which an integer cell would
//! truncate.
//!
//! Called from:
//! - `stmt_check::assignments::locals::check_ref_assign`, by-reference closure captures and
//!   `[&$x]` elements, where a local starts to share its cell.
//! - `static_storage`, which reports every value stored through a name of the cell.
//! - `mixed_storage_scan`, which gives a boxed local `Mixed` storage from its first store.
//!
//! Key details:
//! - The first store that does not fit the cell boxes the local, and the body is walked again:
//!   statements before the store already chose the narrower type. A decision is undone at most
//!   once, when a typed by-reference parameter addresses the cell, so the walks end.
//! - A name that `=&` rebinds to a cell of another type gets a fresh frame slot, like
//!   `unset($x); $x = &$y;`. Its old slot may already have been passed to a typed by-reference
//!   parameter, and one slot has one type for the whole frame.
//! - Only cells the body creates itself are tracked. A by-reference parameter, a global, a
//!   declared local or a property alias has a representation another scope relies on.

use std::collections::HashMap;

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::Checker;

/// What the checker knows about the shared cell of one ordinary local.
#[derive(Clone, Debug)]
pub struct ReferencedLocal {
    /// Type the local had when this walk first shared its cell.
    cell: PhpType,
    /// Whether the current walk has reached a statement that shares the cell.
    bound: bool,
    /// Whether some store does not fit the cell, so it must be boxed.
    boxed: bool,
    /// The unboxed cell type when only an array element reference boxed the local.
    element_view: Option<PhpType>,
    /// Whether a typed by-reference parameter addresses the cell; never cleared.
    pinned: bool,
    /// How many times `boxed` changed.
    revisions: usize,
}

impl ReferencedLocal {
    /// Returns how many times the decision for this local changed.
    pub(super) fn revisions(&self) -> usize {
        self.revisions
    }
}

/// `(scope, name)` of each tracked local.
pub(crate) type ReferencedLocals = HashMap<(String, String), ReferencedLocal>;

/// The `boxed_reference_promotion_sites` entry that asks lowering to give `name` a fresh slot at a
/// `=&` statement. The sigil keeps it apart from promotions of a local at the same site.
pub(crate) fn reference_rebind_entry(name: &str) -> String {
    format!("\u{1}rebind:{name}")
}

/// The `string_incdec_locals` key that asks lowering to box parameter `name` on entry.
pub(crate) fn boxed_parameter_key(scope: &str, name: &str) -> (String, String) {
    (scope.to_string(), format!("\u{1}parameter:{name}"))
}

/// Returns whether a cell that holds `cell` cannot represent a stored value of type `stored`.
fn needs_boxed_cell(cell: &PhpType, stored: &PhpType) -> bool {
    use PhpType::{Array, AssocArray, Bool, False, Float, Int, Mixed, Never, Str, TaggedScalar, Void};
    let (cell, stored) = (cell.codegen_repr(), stored.codegen_repr());
    if cell == stored || stored == Never {
        return false;
    }
    match (&cell, &stored) {
        (Bool | False, Bool | False) => false,
        (Int | Float | Str | Bool | False | Void, _) => true,
        (TaggedScalar, Int | Void) => false,
        (TaggedScalar, _) => true,
        // An empty array takes the layout of its first element.
        (Array(from), _) if **from == Never => false,
        (Array(from), Array(to)) => from.codegen_repr() != to.codegen_repr() && **to != Never,
        (Array(_), AssocArray { .. } | Mixed) | (AssocArray { .. }, Array(_) | Mixed) => true,
        (AssocArray { value: from, .. }, AssocArray { value: to, .. }) => {
            from.codegen_repr() != to.codegen_repr() && **from != Never && **to != Never
        }
        _ => false,
    }
}

impl Checker {
    /// Returns whether the body creates the reference cell of `name` itself.
    fn local_owns_its_reference_cell(&self, name: &str) -> bool {
        name != "this"
            && !self.active_statics.contains(name)
            && !self.active_globals.contains(name)
            && !self.active_ref_params.contains(name)
            && !self.typed_local_names.contains_key(name)
            && !self.reference_variadics
                .contains(&(self.current_loop_storage_scope.clone(), name.to_string()))
            && !self.tagged_reference_locals.contains(name)
            && !self.name_is_seeded_program_storage(name)
    }

    /// Records that the expression at `span` shares the cell of local `name`, and returns whether
    /// that cell must be boxed there.
    pub(crate) fn share_local_cell(&mut self, name: &str, span: Span, env: &TypeEnv) -> bool {
        let Some(cell) = env.get(name).cloned() else { return false; };
        if !self.local_owns_its_reference_cell(name) {
            return false;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        let scalar_parameter = self.local_parameter_names.contains(name)
            && (matches!(cell, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str)
                || cell.codegen_repr() == PhpType::TaggedScalar);
        let local = self.referenced_locals.entry(key.clone()).or_insert_with(|| ReferencedLocal {
            cell: cell.clone(), bound: false, boxed: false, element_view: None, pinned: false,
            revisions: 0,
        });
        if !local.bound {
            local.cell = cell;
            local.bound = true;
        }
        let boxed = local.boxed;
        // A loop can read the parameter above the statement that shares its cell.
        let entry = boxed_parameter_key(&key.0, name);
        if boxed && scalar_parameter {
            self.string_incdec_locals.insert(entry);
        } else if !boxed {
            self.string_incdec_locals.remove(&entry);
        }
        if span.identifies_a_node() {
            let site = (key.0, span);
            if boxed {
                self.boxed_reference_promotion_sites.entry(site).or_default().insert(key.1);
            } else if let Some(names) = self.boxed_reference_promotion_sites.get_mut(&site) {
                names.remove(name);
            }
        }
        boxed
    }

    /// Decides at `$target = &<source>` whether `target` needs a fresh frame slot, because the
    /// binding it leaves holds type `old` and the cell it joins holds `new`. `source` names the
    /// local that owns the new cell, if one does.
    ///
    /// Inside a conditional scope the slot must stay and may address either cell afterwards, so
    /// both need one type. When a typed by-reference parameter has the slot's address, `source`
    /// keeps its unboxed cell; otherwise the cells `target` leaves follow the new one.
    pub(crate) fn record_reference_rebind(
        &mut self, target: &str, old: Option<&PhpType>, new: &PhpType, source: Option<&str>,
        span: Span,
    ) {
        let Some(old) = old else { return; };
        let retypes = old.codegen_repr() != new.codegen_repr();
        let cell = old.clone();
        let detachable = !self.body_contains_eval
            && self.local_conditional_depth == 0
            && !self.active_globals.contains(target)
            && !self.typed_local_names.contains_key(target)
            && !self.name_is_seeded_program_storage(target)
            && !self.top_level_binding_is_program_global(target);
        let scope = self.current_loop_storage_scope.clone();
        if !detachable {
            let left = self.statics_named(target);
            if self.typed_reference_arguments.contains(&(scope.clone(), target.to_string())) {
                for key in source.map(|source| self.statics_named(source)).unwrap_or_default() {
                    self.pin_shared_cell(&key, &cell);
                }
            } else if retypes {
                for key in left {
                    self.observe_shared_cell_value(&key, new);
                }
            } else if source.is_none() {
                // The new cell belongs to a property, an element or a callee and keeps its type.
                for key in left {
                    self.pin_shared_cell(&key, &cell);
                }
            }
        }
        if !span.identifies_a_node() {
            return;
        }
        // An include spliced twice repeats the span, and one copy may be conditional.
        let site = (scope, span);
        if !detachable {
            self.fixed_reference_bindings.insert((site.0.clone(), span, target.to_string()));
        }
        let entry = reference_rebind_entry(target);
        if retypes && !self.fixed_reference_bindings.contains(&(site.0.clone(), span, target.to_string())) {
            self.boxed_reference_promotion_sites.entry(site).or_default().insert(entry);
        } else if let Some(names) = self.boxed_reference_promotion_sites.get_mut(&site) {
            names.remove(&entry);
        }
    }

    /// Returns whether only an array element reference boxed the local at `key` so far.
    pub(super) fn shared_cell_has_element_view(&self, key: &(String, String)) -> bool {
        self.referenced_locals.get(key).is_some_and(|local| local.element_view.is_some())
    }

    /// Returns whether the current walk shares the cell of ordinary local `name`.
    pub(super) fn local_cell_is_shared(&self, key: &(String, String)) -> bool {
        self.referenced_locals.get(key).is_some_and(|local| local.bound)
    }

    /// Ends the binding of `name` to its shared cell for the rest of the walk.
    pub(super) fn end_shared_local_cell(&mut self, key: &(String, String)) {
        if let Some(local) = self.referenced_locals.get_mut(key) {
            local.bound = false;
        }
    }

    /// Forgets which cells a previous walk of `scope` shared, keeping what it decided.
    pub(super) fn begin_shared_cell_walk(&mut self, scope: &str) {
        let within = |walked: &str| crate::types::loop_storage_scope_is_within(walked, scope);
        self.static_aliases.retain(|(walked, _), _| !within(walked));
        for ((walked, _), local) in &mut self.referenced_locals {
            local.bound &= !within(walked);
        }
    }

    /// Boxes the local at `key` when its shared cell cannot represent a value of type `ty`.
    pub(super) fn observe_shared_cell_value(&mut self, key: &(String, String), ty: &PhpType) {
        if let Some(local) = self.referenced_locals.get_mut(key) {
            if local.pinned || !needs_boxed_cell(&local.cell, ty) {
                // A boxed local's cell is already `mixed`; a store of the referenced element
                // type changes nothing either.
                if local.element_view.as_ref().is_none_or(|view| !needs_boxed_cell(view, ty)) {
                    return;
                }
                local.element_view = None;
                local.revisions += 1;
            } else if !local.boxed {
                local.boxed = true;
                local.revisions += 1;
            }
        }
    }

    /// Boxes the scalar local that an array literal or element references (`[&$x]`).
    ///
    /// A write through the array can store anything without naming the local. The element itself
    /// keeps the type the local had, as any other element does.
    pub(super) fn box_referenced_element(&mut self, key: &(String, String)) {
        if let Some(local) = self.referenced_locals.get_mut(key) {
            if !local.boxed && !local.pinned && needs_boxed_cell(&local.cell, &PhpType::Mixed) {
                local.element_view = Some(local.cell.clone());
                local.boxed = true;
                local.revisions += 1;
            }
        }
    }

    /// Infers the element type `&$name` contributes to an array: the type the local held before
    /// the reference boxed it, when nothing but the reference did.
    pub(crate) fn infer_reference_element(
        &mut self, place: &Expr, env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let ty = self.infer_type(place, env)?;
        let ExprKind::Variable(name) = &place.kind else { return Ok(ty); };
        let key = (self.current_loop_storage_scope.clone(), name.clone());
        Ok(self.referenced_locals.get(&key)
            .filter(|local| local.boxed)
            .and_then(|local| local.element_view.clone())
            .unwrap_or(ty))
    }

    /// Reports the array types of names that share a cell in `env`. A write through one name can
    /// change the layout that the others still read; a sort updates them all together.
    pub(super) fn observe_shared_layouts(&mut self, env: &TypeEnv) {
        let scope = &self.current_loop_storage_scope;
        let mut changed = Vec::new();
        for ((walked, name), roots) in &self.static_aliases {
            for root in roots.iter().filter(|root| walked == scope && root.0 == *scope) {
                let (Some(alias), Some(original)) = (env.get(name), env.get(&root.1)) else { continue; };
                if needs_boxed_cell(original, alias) || needs_boxed_cell(alias, original) {
                    changed.push(root.clone());
                }
            }
        }
        for key in changed {
            if let Some(local) = self.referenced_locals.get_mut(&key)
                .filter(|local| !local.boxed && !local.pinned
                    && matches!(local.cell, PhpType::Array(_) | PhpType::AssocArray { .. }))
            {
                local.boxed = true;
                local.revisions += 1;
            }
        }
    }

    /// Keeps the cell at `key` unboxed when a by-reference parameter of its type addresses it.
    pub(super) fn pin_shared_cell(&mut self, key: &(String, String), expected: &PhpType) {
        if let Some(local) = self.referenced_locals.get_mut(key) {
            // A boxed local arrives as `mixed`, so its cell no longer names the pinned type.
            if local.pinned || (!local.boxed && local.cell != *expected) {
                return;
            }
            local.pinned = true;
            local.element_view = None;
            if local.boxed {
                local.boxed = false;
                local.revisions += 1;
            }
        }
    }

    /// Returns whether an earlier walk decided that local `name` of this body is boxed.
    pub(crate) fn local_cell_is_boxed(&self, name: &str) -> bool {
        self.referenced_locals
            .get(&(self.current_loop_storage_scope.clone(), name.to_string()))
            .is_some_and(|local| local.boxed)
    }
}
