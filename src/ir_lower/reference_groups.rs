//! Purpose:
//! Boxes the locals whose shared reference can change storage type, and refuses the reference
//! bindings such a local cannot take part in.
//!
//! Called from:
//! - `numeric_storage::lower_body`, before a body is lowered.
//! - `LoweringContext`'s reference binding helpers.
//!
//! Key details:
//! - `types::reference_groups` selects the locals. The context then gives each of them `Mixed`
//!   storage from its first store, so every name of the reference reads the cell's runtime tag.
//! - A cell owned elsewhere (a typed property, a by-reference parameter) keeps its own payload
//!   type. A boxed name would read and overwrite that payload in the wrong shape, so binding the
//!   two is a compile error.

use std::collections::HashMap;

use crate::parser::ast::Stmt;
use crate::span::Span;
use crate::types::reference_groups::{boxed_reference_locals, Incoming, KnownCallees};
use crate::types::PhpType;

use super::context::LoweringContext;

impl LoweringContext<'_, '_> {
    /// Selects the boxed reference locals of `body` and boxes the ones it starts with.
    pub(super) fn box_reference_locals(&mut self, body: &[Stmt]) {
        let by_ref: HashMap<&str, bool> = self
            .builder
            .function()
            .params
            .iter()
            .map(|param| (param.name.as_str(), param.by_ref))
            .collect();
        let locals = boxed_reference_locals(
            KnownCallees {
                function: &|name| {
                    let sig = self.functions.get(name)?;
                    Some((sig.ref_params.as_slice(), sig.param_type_exprs.as_slice()))
                },
                classes: self.classes,
            },
            &|name| {
                if self.extern_globals.contains_key(name) || self.is_ref_bound_local(name) {
                    return Incoming::Borrowed;
                }
                match by_ref.get(name) {
                    Some(true) => Incoming::Borrowed,
                    Some(false) => Incoming::Owned,
                    None if self.has_local_slot(name) => Incoming::Owned,
                    None => Incoming::Unbound,
                }
            },
            body,
        );
        let mut names: Vec<_> = locals.into_keys().collect();
        names.sort();
        for name in &names {
            // The prologue boxes an incoming value whose final frame representation is `Mixed`,
            // without changing the call ABI.
            if let Some(slot) = self.local_slots.get(name).copied() {
                self.builder.widen_local_storage_type(slot, PhpType::Mixed);
                self.set_local_type(name, PhpType::Mixed);
            }
        }
        self.boxed_reference_locals = names.into_iter().collect();
    }

    /// Refuses to bind a boxed name to a cell whose payload is not boxed.
    pub(super) fn refuse_typed_cell_for_boxed_reference(
        &self,
        target: &str,
        payload: &PhpType,
        span: Option<Span>,
    ) {
        if payload.codegen_repr() != PhpType::Mixed && self.boxed_reference_locals.contains(target) {
            super::diagnostics::refuse(
                span.unwrap_or_else(Span::dummy),
                &format!(
                    "${target} cannot be bound by reference to this `{payload}` storage: \
                     ${target} shares another variable whose type can change, so it is stored as \
                     a boxed `mixed` value. Use another variable name for the reference"
                ),
            );
        }
    }

    /// Refuses to bind a name with typed storage of its own to a boxed variable.
    pub(super) fn refuse_boxed_cell_for_typed_local(
        &self,
        target: &str,
        source: &str,
        span: Option<Span>,
    ) {
        if !self.boxed_reference_locals.contains(source) || self.boxed_reference_locals.contains(target) {
            return;
        }
        let Some(slot) = self.local_slots.get(target).copied() else { return };
        let held = self.builder.local_php_type(slot);
        if held.codegen_repr() != PhpType::Mixed {
            super::diagnostics::refuse(
                span.unwrap_or_else(Span::dummy),
                &format!(
                    "${target} has `{held}` storage and cannot be bound by reference to \
                     ${source}, whose type can change. Use another variable name for the reference"
                ),
            );
        }
    }
}
