//! Purpose:
//! Shares with EIR lowering which closures read their variadic collector as an exact `array`.
//!
//! Called from:
//! - `crate::ir_lower::program::lower()` installs the set for one program lowering.
//! - `crate::ir_lower::expr::closures::lower_closure_with_context()` reads it by span.
//!
//! Key details:
//! - The checker typed those bodies against `PhpType::php_array()`, so the frame must hold a
//!   boxed cell; every other closure keeps the raw `array<mixed>` collector.
//! - The set is scoped to one lowering call; a nested lowering restores the outer set on drop.

use std::cell::RefCell;
use std::collections::HashSet;

use crate::span::Span;

thread_local! {
    static KEYED_VARIADIC_CLOSURES: RefCell<HashSet<Span>> = RefCell::new(HashSet::new());
}

/// Installs `closures` for the duration of the returned scope.
pub(crate) fn install(closures: &HashSet<Span>) -> KeyedVariadicClosureScope {
    KeyedVariadicClosureScope {
        previous: KEYED_VARIADIC_CLOSURES.with(|slot| slot.replace(closures.clone())),
    }
}

/// Returns whether the closure at `span` reads its collector as an exact `array`.
pub(super) fn contains(span: Span) -> bool {
    KEYED_VARIADIC_CLOSURES.with(|slot| slot.borrow().contains(&span))
}

/// Restores the previous set when the enclosing lowering finishes.
pub(crate) struct KeyedVariadicClosureScope {
    previous: HashSet<Span>,
}

impl Drop for KeyedVariadicClosureScope {
    /// Restores the set that was active before this lowering scope.
    fn drop(&mut self) {
        let previous = std::mem::take(&mut self.previous);
        KEYED_VARIADIC_CLOSURES.with(|slot| slot.replace(previous));
    }
}
