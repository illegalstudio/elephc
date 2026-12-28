//! Purpose:
//! Chooses the storage of `static` locals from every store in the body, not from the
//! initializer alone.
//!
//! Called from:
//! - `numeric_storage::lower_body`, for the first lowering of every body.
//! - `LoweringContext::store_local_impl`, for each store into a static local.
//!
//! Key details:
//! - A static outlives the call, so a read lowered ABOVE a store sees that store's value on the
//!   next call. `static $n = 0; echo $n; $n = [3, 4];` cannot read `$n` as an integer.
//! - The stored types are only known once the body is lowered. A static with a store of another
//!   representation is therefore recorded in `boxed_static_locals` and the body lowered again
//!   with boxed `Mixed` storage and `Mixed` reads from the declaration on.
//! - The set only grows, by at least one static per repetition, which bounds the repetition.

use std::collections::HashMap;

use crate::ir::{Function, Immediate, LocalKind, LocalSlotId, Op};
use crate::parser::ast::Stmt;
use crate::span::Span;
use crate::types::PhpType;

use super::context::{LoweredValue, LoweringContext, LoweringSnapshot};

/// Lowers `body` until every static local's storage holds every value stored into it.
///
/// `checkpoint` is the state before the body; the context is left holding the final lowering.
pub(super) fn lower_body(
    ctx: &mut LoweringContext<'_, '_>,
    body: &[Stmt],
    checkpoint: &LoweringSnapshot,
) {
    loop {
        super::numeric_storage::lower_stmts(ctx, body);
        let retyped = retyped_statics(ctx.builder.function());
        let known = ctx.boxed_static_locals.len();
        ctx.boxed_static_locals.extend(retyped);
        if ctx.boxed_static_locals.len() == known {
            return;
        }
        ctx.restore(checkpoint.clone());
    }
}

/// Returns the statics some store gives a value their declared storage does not represent.
fn retyped_statics(function: &Function) -> Vec<String> {
    let mut declared: HashMap<LocalSlotId, PhpType> = HashMap::new();
    let mut stores: Vec<(LocalSlotId, PhpType)> = Vec::new();
    for inst in &function.instructions {
        if !matches!(inst.op, Op::InitStaticLocal | Op::StoreStaticLocal) {
            continue;
        }
        let (Some(Immediate::LocalSlot(slot)), Some(&operand)) =
            (&inst.immediate, inst.operands.first())
        else {
            continue;
        };
        let Some(value) = function.value(operand) else {
            continue;
        };
        let ty = value.php_type.codegen_repr();
        if inst.op == Op::InitStaticLocal {
            // A null initializer already has boxed storage (`stmt::lower_static_var`).
            declared.insert(*slot, if ty == PhpType::Void { PhpType::Mixed } else { ty });
        } else {
            stores.push((*slot, ty));
        }
    }
    stores
        .into_iter()
        .filter(|(slot, ty)| {
            declared
                .get(slot)
                .is_some_and(|declared| !storage_represents(declared, ty))
        })
        .filter_map(|(slot, _)| function.locals[slot.as_raw() as usize].name.clone())
        .collect()
}

/// Returns whether storage typed `declared` holds a `stored` value without changing its meaning.
fn storage_represents(declared: &PhpType, stored: &PhpType) -> bool {
    declared == stored
        || matches!(declared, PhpType::Mixed | PhpType::Union(_))
        || match (declared, stored) {
            // An empty array has no element slots, so any indexed layout describes it.
            (PhpType::Array(_), PhpType::Array(element)) => {
                matches!(element.codegen_repr(), PhpType::Never | PhpType::Void)
            }
            // Every pointer is one raw word; address 0 is a `?ptr<T>` null.
            (PhpType::Pointer(_), PhpType::Pointer(_) | PhpType::Void) => true,
            _ => false,
        }
}

impl LoweringContext<'_, '_> {
    /// Returns whether `name` is a static local whose stores forced boxed storage.
    pub(crate) fn is_boxed_static_local(&self, name: &str) -> bool {
        self.boxed_static_locals.contains(name)
            && self.local_kinds.get(name).copied().unwrap_or(LocalKind::StaticLocal)
                == LocalKind::StaticLocal
    }

    /// Boxes a value stored into a static local with boxed storage, and returns the value and
    /// the type the local has after the store.
    ///
    /// Every store into a static boxed because of its stores goes through here, so a read below
    /// the store uses the same `Mixed` view as a read above it. A static boxed because of its
    /// null or empty-array initializer keeps the stored type as a flow fact; only the payloads
    /// a `Mixed` read cannot lend back in their own representation are boxed for it.
    pub(super) fn box_static_local_store(
        &mut self,
        name: &str,
        value: LoweredValue,
        php_type: PhpType,
        span: Option<Span>,
    ) -> (LoweredValue, PhpType) {
        let slot = match self.local_slots.get(name) {
            Some(slot) if self.local_kinds.get(name) == Some(&LocalKind::StaticLocal) => *slot,
            _ => return (value, php_type),
        };
        if self.local_uses_global_storage(name)
            || self.builder.local_php_type(slot).codegen_repr() != PhpType::Mixed
        {
            return (value, php_type);
        }
        let stored = self.builder.value_php_type(value.value).codegen_repr();
        let detached = matches!(
            stored,
            PhpType::Str | PhpType::TaggedScalar | PhpType::Callable
        );
        if !detached && !self.is_boxed_static_local(name) {
            return (value, php_type);
        }
        if stored == PhpType::Mixed {
            return (value, PhpType::Mixed);
        }
        (self.box_value_as_mixed(value, PhpType::Mixed, span), PhpType::Mixed)
    }
}
