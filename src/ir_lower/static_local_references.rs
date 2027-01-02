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
//! - The cell holds a boxed `Mixed`, because a write through any alias, in any call, can change
//!   the type that a read above it sees on the next call. A static that is only passed to
//!   parameters of its own scalar type is the exception: its cell holds the raw scalar those
//!   parameters address, and the checker refuses every store of another type.

use crate::ir::{Immediate, LocalKind, Op};
use crate::parser::ast::Expr;
use crate::span::Span;
use crate::types::PhpType;

use super::context::{value_ir_type, LoweringContext};

impl LoweringContext<'_, '_> {
    /// Returns whether the `static` local `name` keeps its value in a managed reference cell.
    ///
    /// A top-level static the program also reads through `global` already lives in the global
    /// symbol, which has its own reference protocol.
    pub(crate) fn static_local_needs_ref_cell(&self, name: &str) -> bool {
        self.referenced_static_locals.contains_key(name) && !self.local_uses_global_storage(name)
    }

    /// Returns whether the `static` local `name` keeps a boxed value in its reference cell.
    fn static_local_cell_is_boxed(&self, name: &str) -> bool {
        self.static_local_needs_ref_cell(name)
            && self.referenced_static_locals.get(name) == Some(&PhpType::Mixed)
    }

    /// Lowers `static $name = init;` for a static whose storage owns a reference cell.
    ///
    /// The first call moves the initializer into a new cell owned by the static's symbol. Every
    /// call then binds `$name` to that cell with an owner of its own, so `unset` and `=&` detach
    /// the name while the symbol keeps the cell for the next call.
    pub(crate) fn bind_static_local_ref_cell(&mut self, name: &str, init: &Expr, span: Span) {
        // The checker held every store to a raw payload only if it recorded one here. The AST
        // optimizer runs in between and can remove the use that made it choose a boxed cell.
        let payload = self.declared_scalar_store(name, init.span)
            .filter(|declared| self.referenced_static_locals.get(name) == Some(declared))
            .unwrap_or(PhpType::Mixed);
        self.referenced_static_locals.insert(name.to_string(), payload.clone());
        let slot = crate::ir_lower::stmt::lower_static_initializer_once(self, span, |ctx| {
            let value = crate::ir_lower::expr::lower_expr(ctx, init);
            // A raw cell's initializer is a literal of the payload type
            // (`types::static_local_references::scalar_initializer`).
            let value = if payload == PhpType::Mixed {
                ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span))
            } else {
                crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span))
            };
            // The storage is not the PHP variable, so it is registered under no local name. `#`
            // cannot appear in one, which keeps the symbol distinct as well.
            let slot = ctx.builder.add_local(
                Some(format!("{name}#static")),
                value_ir_type(&payload),
                payload.clone(),
                LocalKind::StaticLocalCell,
            );
            (slot, value)
        });
        let cell = self.emit_value(
            Op::LoadStaticLocalRefCell,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            PhpType::Pointer(None),
            Op::LoadStaticLocalRefCell.default_effects(),
            Some(span),
        );
        self.bind_owned_local_ref_cell_ptr(name, cell, payload.clone(), Some(span));
        if payload == PhpType::Int {
            // An overflowing store throws, like one into a declared `int` local.
            self.integer_local_declarations.insert(name.to_string());
        }
        self.clear_static_callable_locals();
    }

    /// Returns whether `name` has frame storage for boxed cells because of a referenced static:
    /// it is one, or it is currently bound to a boxed cell in a body that has one.
    fn is_boxed_static_alias(&self, name: &str) -> bool {
        self.static_local_cell_is_boxed(name)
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
    pub(super) fn refuse_typed_cell_for_static_alias(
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
                     ${target} holds or shares a static variable, which is stored as a boxed \
                     `mixed` value. Use another variable name for the reference"
                ),
            );
        }
    }
}
