//! Purpose:
//! Shares with EIR lowering which closures, functions and methods read their by-value variadic
//! collector as an exact `array`.
//!
//! Called from:
//! - `crate::ir_lower::program::lower()` installs the set for one program lowering.
//! - `crate::ir_lower::expr::closures::lower_closure_with_context()` reads it by span.
//! - `crate::ir_lower::function` and `crate::ir_lower::expr::dynamic_spreads` read the functions
//!   and methods by the key `types::checker::callables::keyed_callable_tail` describes.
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
    static KEYED_VARIADIC_CALLABLES: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// Installs `closures` and `callables` for the duration of the returned scope.
pub(crate) fn install(
    closures: &HashSet<Span>,
    callables: &HashSet<String>,
) -> KeyedVariadicClosureScope {
    KeyedVariadicClosureScope {
        previous: KEYED_VARIADIC_CLOSURES.with(|slot| slot.replace(closures.clone())),
        previous_callables: KEYED_VARIADIC_CALLABLES.with(|slot| slot.replace(callables.clone())),
    }
}

/// Returns whether the closure at `span` reads its collector as an exact `array`.
pub(super) fn contains(span: Span) -> bool {
    KEYED_VARIADIC_CLOSURES.with(|slot| slot.borrow().contains(&span))
}

/// Returns whether the function `name` reads its collector as an exact `array`.
pub(super) fn contains_function(name: &str) -> bool {
    KEYED_VARIADIC_CALLABLES.with(|slot| slot.borrow().contains(name))
}

/// Returns whether `method` of `class` reads its collector as an exact `array`.
pub(super) fn contains_method(class: &str, method: &str) -> bool {
    let key = crate::types::checker::callables::keyed_callable_tail::method_key(
        class.trim_start_matches('\\'), method,
    );
    KEYED_VARIADIC_CALLABLES.with(|slot| slot.borrow().contains(&key))
}

/// Restores the previous sets when the enclosing lowering finishes.
pub(crate) struct KeyedVariadicClosureScope {
    previous: HashSet<Span>,
    previous_callables: HashSet<String>,
}

impl Drop for KeyedVariadicClosureScope {
    /// Restores the sets that were active before this lowering scope.
    fn drop(&mut self) {
        let previous = std::mem::take(&mut self.previous);
        KEYED_VARIADIC_CLOSURES.with(|slot| slot.replace(previous));
        let previous = std::mem::take(&mut self.previous_callables);
        KEYED_VARIADIC_CALLABLES.with(|slot| slot.replace(previous));
    }
}
