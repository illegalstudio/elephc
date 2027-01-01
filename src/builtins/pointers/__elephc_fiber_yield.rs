//! Purpose:
//! Home of the internal `__elephc_fiber_yield` builtin, which suspends the Fiber that runs an
//! evaluated generator body so that the generator's driver receives what was yielded.
//!
//! Called from:
//! - The `eval()` yield helper built by `crate::eval_prelude`, through the builtin registry.
//!
//! Key details:
//! - `internal: true`: never PHP-visible.
//! - `Fiber::suspend()` steps over that hidden Fiber, so this is the only way to suspend it.

use crate::builtins::semantics::runtime_fn_semantics;

builtin! {
    contract: "__elephc_fiber_yield",
    semantics: runtime_fn_semantics(crate::ir::RuntimeFnId::ElephcFiberYield),
}
