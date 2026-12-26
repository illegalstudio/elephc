//! Purpose:
//! Home of the internal `__elephc_fiber_hide` builtin, which marks the Fiber that runs an
//! evaluated generator body so that `Fiber::getCurrent()` looks past it.
//!
//! Called from:
//! - The `eval()` generator driver built by `crate::eval_prelude`, through the builtin registry.
//!
//! Key details:
//! - `internal: true`: never PHP-visible.
//! - PHP runs a generator body on its caller's stack, so the Fiber elephc drives it with must
//!   stay invisible, to `Fiber::suspend()` as well.

use crate::builtins::semantics::runtime_fn_semantics;

builtin! {
    contract: "__elephc_fiber_hide",
    semantics: runtime_fn_semantics(crate::ir::RuntimeFnId::ElephcFiberHide),
}
