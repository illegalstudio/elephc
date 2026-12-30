//! Purpose:
//! Gives a program global that a body uses by reference a managed reference cell.
//! The global's symbol owns the same cell, so the name then follows every
//! ordinary by-reference path instead of the symbol-only global path.
//!
//! Called from:
//! - Function body lowering, `global` declarations, `unset()`, and by-reference rebinding.
//!
//! Key details:
//! - A function binds the name at its `global` declaration; main binds it before the body.
//! - In main the name IS the global: rebinding it by reference also rebinds the symbol, and
//!   `unset()` detaches the symbol before the name starts a new, unassigned value.
//! - A function's `$name = &$other` and `unset($name)` only change that frame, as in PHP.

use super::context::LoweringContext;
use super::expr::variables_in_source_order;
use crate::ir::{Immediate, IrType, LocalKind, Op, Ownership};
use crate::parser::ast::Stmt;
use crate::span::Span;
use crate::types::PhpType;

impl LoweringContext<'_, '_> {
    /// Binds main's by-reference globals before any statement can read, write or alias them.
    ///
    /// The bindings must dominate the whole body because a reference taken on one branch or in
    /// a loop is observed by statements lowered earlier. The names' slots are therefore not in
    /// PHP's order, so scope listings follow the order in which `body` names its variables.
    pub(crate) fn bind_main_reference_globals(&mut self, body: &[Stmt]) {
        if !self.in_main {
            return;
        }
        let mut names: Vec<_> = self.globals_used_by_reference.iter().cloned().collect();
        names.sort();
        for name in names {
            if self.global_can_own_ref_cell(&name) {
                self.bind_global_ref_cell(&name, None);
            }
        }
        if !self.global_cell_locals.is_empty() {
            self.main_variable_order = variables_in_source_order(body, self.functions, self.classes);
        }
    }

    /// Returns the sort key of `name` in a scope listing, given the first slot that carried it.
    ///
    /// PHP fills the top-level symbol table with the superglobals, `argv` and `argc` first, then
    /// with the script's variables in source order. Without early bindings slots have that order.
    pub(crate) fn scope_listing_key(&self, name: &str, first_slot: u32) -> (usize, u32) {
        if self.main_variable_order.is_empty() || crate::superglobals::is_superglobal(name)
            || matches!(name, "argc" | "argv")
        {
            return (0, first_slot);
        }
        let last = self.main_variable_order.len();
        (1 + self.main_variable_order.get(name).copied().unwrap_or(last), first_slot)
    }

    /// Returns whether `global $name` must bind the local to the global's reference cell.
    ///
    /// A name this body already lowered as an ordinary local keeps the symbol-only alias.
    pub(crate) fn global_needs_ref_cell(&self, name: &str) -> bool {
        self.globals_used_by_reference.contains(name)
            && self.eval_scope_read_param.is_none()
            && self.global_can_own_ref_cell(name)
            && (!self.has_local_slot(name) || self.global_cell_locals.contains(name))
    }

    /// Returns whether the global's symbol holds a box a reference cell can share.
    fn global_can_own_ref_cell(&self, name: &str) -> bool {
        !crate::superglobals::is_superglobal(name)
            && self.extern_global_type(name).is_none()
            && self.global_alias_type(name) == PhpType::Mixed
    }

    /// Returns whether a local of this body was bound to its global's reference cell.
    pub(crate) fn is_global_cell_local(&self, name: &str) -> bool {
        self.global_cell_locals.contains(name)
    }

    /// Binds the local `name` to a managed cell sharing the global's value.
    pub(crate) fn bind_global_ref_cell(&mut self, name: &str, span: Option<Span>) {
        self.local_kinds.insert(name.to_string(), LocalKind::PhpLocal);
        self.global_cell_locals.insert(name.to_string());
        self.adopt_global_ref_cell(name, name, span);
        self.set_local_type(name, PhpType::Mixed);
    }

    /// Makes `target` own a lease on the global's reference cell.
    pub(crate) fn adopt_global_ref_cell(&mut self, target: &str, global: &str, span: Option<Span>) {
        self.declare_local(target, PhpType::Mixed);
        self.declare_ref_cell_owner(target, PhpType::Mixed);
        let global = self.intern_global_name(global);
        let cell = self.emit_value(
            Op::AcquireGlobalRefCell, Vec::new(), Some(Immediate::GlobalName(global)),
            PhpType::Pointer(None), Op::AcquireGlobalRefCell.default_effects(), span,
        );
        // Adopting retires the cell a previous execution of this binding left behind.
        self.adopt_returned_ref_cell_into(target, cell, PhpType::Mixed, span);
    }

    /// Creates a hidden reference variable for a global whose name is not bound to its cell.
    ///
    /// A superglobal keeps its value in the symbol only, never in the frame slot declared under
    /// the same name, so binding or promoting `name` itself would leave it out of the new
    /// reference set. The caller retires the alias with `release_ref_cell_owner`. Returns `None`
    /// for a name that is an ordinary variable or has no boxed global storage.
    pub(crate) fn stage_global_reference_alias(
        &mut self, name: &str, span: Option<Span>,
    ) -> Option<String> {
        if !self.local_uses_global_storage(name)
            || self.is_ref_bound_local(name)
            || self.extern_global_type(name).is_some()
            || self.should_load_from_eval_scope(name)
            || self.global_alias_type(name) != PhpType::Mixed
        {
            return None;
        }
        // PHP creates an undefined variable when a reference binds it, so later reads of the name
        // must not take the undefined-variable path.
        self.declare_local(name, PhpType::Mixed);
        if !crate::superglobals::is_superglobal(name) {
            self.mark_global_written(name, span);
        }
        let (alias, _owner) = self.predeclare_returned_ref_cell_staging();
        self.adopt_global_ref_cell(&alias, name, span);
        Some(alias)
    }

    /// Ends the binding of `$target` that `$target = &$source` replaces, at a site the checker
    /// recorded.
    ///
    /// The name then gets a fresh slot whose storage can follow `$source`. A function's global
    /// always needs one; an ordinary alias only when its slot describes another payload.
    pub(crate) fn detach_rebound_reference(&mut self, target: &str, source: &str, span: Span) {
        if target == source || self.rebinds_main_global(target)
            || !self.is_ref_bound_local(target) || !self.detaches_reference_at(target, span)
        {
            return;
        }
        let holds_source_payload = self.has_local_slot(target) && {
            let slot = self.declare_local(target, self.local_type(target));
            self.builder.local_php_type(slot).codegen_repr()
                == self.local_reference_payload_type(source).codegen_repr()
        };
        if holds_source_payload && !self.is_global_cell_local(target) {
            return;
        }
        let null = self.emit_value(
            Op::ConstNull, Vec::new(), None, PhpType::Void, Op::ConstNull.default_effects(), Some(span),
        );
        self.unset_local(target, null, Some(span));
    }

    /// Defines main's global `name` because a reference to it is being taken.
    ///
    /// PHP creates the variable even while its value stays null, and sharing the cell does not
    /// touch the written marker.
    pub(crate) fn define_referenced_global(&mut self, name: &str, span: Option<Span>) {
        if self.rebinds_main_global(name) {
            self.mark_global_written(name, span);
        }
    }

    /// Returns whether rebinding `name` by reference must also rebind a program global.
    pub(crate) fn rebinds_main_global(&self, name: &str) -> bool {
        self.in_main && self.global_cell_locals.contains(name)
    }

    /// Finishes binding `name` by reference to other storage when it named a global so far.
    ///
    /// In main the global's symbol follows the new binding; in a function only the local moves.
    /// Either way the storage must hold a box: a reference to raw storage, such as one element
    /// of an `array<int>`, has none to share.
    pub(crate) fn settle_global_rebinding(
        &mut self, name: &str, payload: &PhpType, span: Option<Span>,
    ) {
        if !self.is_global_cell_local(name) {
            return;
        }
        if payload.codegen_repr() != PhpType::Mixed {
            super::diagnostics::refuse(span.unwrap_or_else(Span::dummy), &format!(
                "Global ${name} cannot become a reference to storage of type {payload}: \
                 a variable that functions share through `global ${name}` holds a `mixed` value. \
                 Use a different variable name for the reference",
            ));
            return;
        }
        if !self.in_main {
            return;
        }
        let slot = self.declare_local(name, PhpType::Mixed);
        let cell = self.emit_value(
            Op::LoadLocalRefCellPtr, Vec::new(), Some(Immediate::LocalSlot(slot)),
            PhpType::Pointer(None), Op::LoadLocalRefCellPtr.default_effects(), span,
        );
        let global = self.intern_global_name(name);
        self.builder.emit_with_effects(
            Op::BindGlobalRefCell, vec![cell.value], Some(Immediate::GlobalName(global)),
            IrType::Void, PhpType::Void, Ownership::NonHeap,
            Op::BindGlobalRefCell.default_effects(), span,
        );
    }

    /// Lowers `unset($name)` in main for a global bound to a reference cell.
    ///
    /// The symbol leaves the reference set first, so other aliases keep the value, and the name
    /// is then bound to the fresh unassigned global a later store will define.
    pub(crate) fn unset_main_reference_global(&mut self, name: &str, span: Option<Span>) {
        self.unset_program_global(name, span);
        self.bind_global_ref_cell(name, span);
    }

    /// Refuses a typed scalar parameter that would address a global's boxed value.
    pub(crate) fn refuse_typed_global_reference(&self, name: &str, param: &PhpType, span: Span) {
        super::diagnostics::refuse(span, &crate::types::typed_global_reference_message(name, param));
    }
}
