//! Purpose:
//! Binds the `static` locals that are used as PHP references to their persistent storage.
//!
//! Called from:
//! - `stmt::declarations::lower_static_var`, for each `static` declaration.
//!
//! Key details:
//! - `types::static_local_references` decides which statics these are; `numeric_storage` stores
//!   its answer in the context before a body is lowered. Every other static keeps its value
//!   inline in its symbol (`LocalKind::StaticLocal`).
//! - The symbol owns a managed cell (`LocalKind::StaticLocalCell`) and the name is an ordinary
//!   local bound to that cell, so every reference operation, `unset` included, works on it as on
//!   any other reference.
//! - The cell always holds a boxed `Mixed`: a write through any alias, in any call, can change
//!   the type that a read above it sees on the next call.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::ir::{Immediate, LocalKind, Op};
use crate::parser::ast::Expr;
use crate::span::Span;
use crate::types::PhpType;

use super::context::{value_ir_type, LoweringContext};

thread_local! {
    /// `CheckResult::reference_methods` of the program being lowered.
    static REFERENCE_METHODS: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
}

/// Restores the previous program's method facts when a lowering run ends.
pub(crate) struct ReferenceMethodsScope {
    previous: HashMap<String, bool>,
}

impl Drop for ReferenceMethodsScope {
    /// Puts back the facts that were active before this lowering run.
    fn drop(&mut self) {
        REFERENCE_METHODS.with(|slot| slot.replace(std::mem::take(&mut self.previous)));
    }
}

/// Publishes which methods take references for the duration of the returned scope.
///
/// The checker saw every class, while lowering sees only the reachable ones. Both must agree on
/// which statics own a reference cell, because the checker types those as `mixed`.
pub(crate) fn install_reference_methods(methods: &HashMap<String, bool>) -> ReferenceMethodsScope {
    ReferenceMethodsScope { previous: REFERENCE_METHODS.with(|slot| slot.replace(methods.clone())) }
}

/// Returns whether a class the checker saw declares `method` with a by-reference parameter, or
/// `None` when none declares the method.
pub(super) fn checked_method_takes_references(method: &str) -> Option<bool> {
    REFERENCE_METHODS.with(|slot| slot.borrow().get(method).copied())
}

impl LoweringContext<'_, '_> {
    /// Returns whether the `static` local `name` keeps its value in a managed reference cell.
    ///
    /// A top-level static the program also reads through `global` already lives in the global
    /// symbol, which has its own reference protocol.
    pub(crate) fn static_local_needs_ref_cell(&self, name: &str) -> bool {
        self.referenced_static_locals.contains(name) && !self.local_uses_global_storage(name)
    }

    /// Lowers `static $name = init;` for a static whose storage owns a reference cell.
    ///
    /// The first call moves the initializer into a new cell owned by the static's symbol. Every
    /// call then binds `$name` to that cell with an owner of its own, so `unset` and `=&` detach
    /// the name while the symbol keeps the cell for the next call.
    pub(crate) fn bind_static_local_ref_cell(&mut self, name: &str, init: &Expr, span: Span) {
        let slot = crate::ir_lower::stmt::lower_static_initializer_once(self, span, |ctx| {
            let value = crate::ir_lower::expr::lower_expr(ctx, init);
            let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span));
            // The storage is not the PHP variable, so it is registered under no local name. `#`
            // cannot appear in one, which keeps the symbol distinct as well.
            let slot = ctx.builder.add_local(
                Some(format!("{name}#static")),
                value_ir_type(&PhpType::Mixed),
                PhpType::Mixed,
                LocalKind::StaticLocalCell,
            );
            (slot, boxed)
        });
        let cell = self.emit_value(
            Op::LoadStaticLocalRefCell,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            PhpType::Pointer(None),
            Op::LoadStaticLocalRefCell.default_effects(),
            Some(span),
        );
        self.bind_owned_local_ref_cell_ptr(name, cell, PhpType::Mixed, Some(span));
        self.clear_static_callable_locals();
    }

    /// Returns whether `name` has frame storage for boxed cells: a store gives its cell another
    /// type (`boxed_storage`), it is a referenced static, or it is currently bound to a boxed
    /// cell in a body that has one.
    fn is_boxed_static_alias(&self, name: &str) -> bool {
        self.needs_boxed_storage(name)
            || self.static_local_needs_ref_cell(name)
            || (!self.referenced_static_locals.is_empty()
                && self.is_ref_bound_local(name)
                && self.local_type(name).codegen_repr() == PhpType::Mixed)
    }

    /// Prepares `$target = &$source` when `$target` is, or aliases, a referenced static.
    ///
    /// Every cell a name is bound to must have the payload its frame slot was laid out for, and
    /// that is a boxed `Mixed` here. An ordinary source variable is boxed before it is shared; a
    /// source already bound to a typed cell cannot be, because its other names read that cell.
    pub(super) fn share_boxed_payload_with_static_alias(
        &mut self,
        target: &str,
        source: &str,
        span: Option<Span>,
    ) {
        // A `global` name is lowered as the program's symbol, which cannot be re-pointed here.
        if self.static_local_needs_ref_cell(source)
            && !self.in_main
            && self.local_uses_global_storage(target)
        {
            super::diagnostics::refuse(
                span.unwrap_or_else(Span::dummy),
                &format!(
                    "The global variable ${target} cannot be bound by reference to the static \
                     variable ${source}. Use a local name for the reference"
                ),
            );
        }
        if self.is_boxed_static_alias(target) && !self.is_ref_bound_local(source) {
            self.promote_local_mixed_ref_cell(source, span);
        }
        self.refuse_typed_cell_for_static_alias(target, &self.local_type(source), span);
    }

    /// Refuses to bind a name laid out for boxed cells to a cell with a typed payload, which
    /// it would read and overwrite in the wrong shape.
    pub(in crate::ir_lower) fn refuse_typed_cell_for_static_alias(
        &self,
        target: &str,
        payload: &PhpType,
        span: Option<Span>,
    ) {
        if payload.codegen_repr() != PhpType::Mixed && self.is_boxed_static_alias(target) {
            super::diagnostics::refuse(
                span.unwrap_or_else(Span::dummy),
                &format!(
                    "${target} cannot be bound by reference to this `{payload}` storage: \
                     ${target} is stored as a boxed `mixed` value, because it holds or shares a \
                     static variable or a variable whose type changes. Use another variable name \
                     for the reference"
                ),
            );
        }
    }
}
