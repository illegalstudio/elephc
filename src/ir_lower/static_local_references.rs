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

    /// Returns whether `name` has frame storage for boxed cells because of a referenced static:
    /// it is one, or it is currently bound to a boxed cell in a body that has one.
    pub(crate) fn is_boxed_static_alias(&self, name: &str) -> bool {
        self.static_local_needs_ref_cell(name)
            || (!self.referenced_static_locals.is_empty()
                && self.is_ref_bound_local(name)
                && self.local_type(name).codegen_repr() == PhpType::Mixed)
    }

    /// Prepares `$target = &$source` when `$target` is, or aliases, a referenced static.
    ///
    /// An ordinary source variable is boxed before it is shared. A source already bound to a
    /// typed cell cannot be, because its other names read that cell; php-src instead DETACHES
    /// the static's name from its boxed cell and aliases the typed storage in its own shape,
    /// while the static's symbol keeps the cell for the next call (#3328). The rebind paths
    /// that call this release the previous binding and re-lay the name out with the source's
    /// payload type, so the typed-payload case needs no refusal here.
    pub(super) fn share_boxed_payload_with_static_alias(
        &mut self,
        target: &str,
        source: &str,
        span: Option<Span>,
    ) {
        // PHP detaches a `global` name from the program symbol when its local name is rebound by
        // reference: `global $w; $w = &$n;` makes the local `$w` alias the static while the
        // program's `$w` keeps its value. The name is lowered as the program's symbol while it
        // is a global alias, so retype it to an ordinary frame local before the alias is
        // published (#3328).
        if self.static_local_needs_ref_cell(source)
            && !self.in_main
            && self.local_uses_global_storage(target)
        {
            self.local_kinds.insert(target.to_string(), LocalKind::PhpLocal);
        }
        if self.is_boxed_static_alias(target) && !self.is_ref_bound_local(source) {
            self.promote_local_mixed_ref_cell(source, span);
        }
    }
}
