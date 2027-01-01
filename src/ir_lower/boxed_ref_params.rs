//! Purpose:
//! Shares with EIR lowering which typed by-reference parameters the checker gave a boxed cell.
//!
//! Called from:
//! - `crate::ir_lower::program::lower()` installs the set for one program lowering.
//! - `crate::ir_lower::expr::closures::lower_closure_with_context()` reads it by closure span.
//!
//! Key details:
//! - Functions and methods carry the boxed storage in their checked signature. A closure's
//!   signature is rebuilt from its AST, where only the declared type is written.
//! - The set is scoped to one lowering call; a nested lowering restores the outer set on drop.

use std::cell::RefCell;
use std::collections::HashSet;

use crate::span::Span;

thread_local! {
    static BOXED_REF_PARAMS: RefCell<HashSet<(Span, String)>> = RefCell::new(HashSet::new());
}

/// Installs `params` for the duration of the returned scope.
pub(crate) fn install(params: &HashSet<(Span, String)>) -> BoxedRefParamScope {
    BoxedRefParamScope {
        previous: BOXED_REF_PARAMS.with(|slot| slot.replace(params.clone())),
    }
}

/// Returns the names of the boxed parameters of the closure at `span`.
pub(super) fn of_closure(span: Span) -> HashSet<String> {
    BOXED_REF_PARAMS.with(|slot| {
        slot.borrow().iter()
            .filter(|(declared_at, _)| *declared_at == span)
            .map(|(_, name)| name.clone())
            .collect()
    })
}

/// Restores the previous set when the enclosing lowering finishes.
pub(crate) struct BoxedRefParamScope {
    previous: HashSet<(Span, String)>,
}

impl Drop for BoxedRefParamScope {
    /// Restores the set that was active before this lowering scope.
    fn drop(&mut self) {
        let previous = std::mem::take(&mut self.previous);
        BOXED_REF_PARAMS.with(|slot| slot.replace(previous));
    }
}
