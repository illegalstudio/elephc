//! Purpose:
//! Shares with EIR lowering which callables read their variadic collector as an exact `array`.
//!
//! Called from:
//! - `crate::ir_lower::program::lower()` installs the set for one program lowering.
//! - `crate::ir_lower::expr::closures::lower_closure_with_context()` reads it by span.
//! - `crate::ir_lower::function` reads it by function name or `Class::folded_method`.
//!
//! Key details:
//! - The checker typed those bodies against `PhpType::php_array()`, so the frame must hold a
//!   boxed cell; every other body keeps the raw `array<mixed>` collector.
//! - The set is scoped to one lowering call; a nested lowering restores the outer set on drop.

use std::cell::RefCell;

use crate::span::Span;
use crate::types::ExactCollectors;

thread_local! {
    static EXACT_COLLECTORS: RefCell<ExactCollectors> = RefCell::new(ExactCollectors::default());
}

/// Installs `collectors` for the duration of the returned scope.
pub(crate) fn install(collectors: &ExactCollectors) -> ExactCollectorScope {
    ExactCollectorScope {
        previous: EXACT_COLLECTORS.with(|slot| slot.replace(collectors.clone())),
    }
}

/// Returns whether the closure at `span` reads its collector as an exact `array`.
pub(super) fn contains_closure(span: Span) -> bool {
    EXACT_COLLECTORS.with(|slot| slot.borrow().closures.contains(&span))
}

/// Returns whether the function `name`, or the method `Class::folded_method`, reads its
/// collector as an exact `array`.
pub(super) fn contains_callable(name: &str) -> bool {
    EXACT_COLLECTORS.with(|slot| slot.borrow().callables.contains(name))
}

/// Restores the previous set when the enclosing lowering finishes.
pub(crate) struct ExactCollectorScope {
    previous: ExactCollectors,
}

impl Drop for ExactCollectorScope {
    /// Restores the set that was active before this lowering scope.
    fn drop(&mut self) {
        let previous = std::mem::take(&mut self.previous);
        EXACT_COLLECTORS.with(|slot| slot.replace(previous));
    }
}
