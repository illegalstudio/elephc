//! Purpose:
//! Home of the PHP `quotemeta` builtin and its backend-neutral runtime semantics.
//!
//! Called from:
//! - The builtin registry, checker, optimizer, and AST-to-EIR builtin lowering path.
//!
//! Key details:
//! - The typed runtime target has a validated `Str -> Str` EIR signature.
//! - Escaping never inspects state outside its argument, so the call is `PURE`.
//! - Concrete helper symbols and registers are selected only by the target backend.

use elephc_ir::{RuntimeCallTarget, UnaryStringRuntime};

builtin! {
    contract: "quotemeta",
    semantics: crate::semantics::unary_string_runtime(
        RuntimeCallTarget::UnaryString(UnaryStringRuntime::QuoteMeta),
        elephc_ir::Effects::PURE,
    ),
}
