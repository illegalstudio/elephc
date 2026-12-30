//! Purpose:
//! Home of the PHP `rawurlencode` builtin and its backend-neutral runtime semantics.
//!
//! Called from:
//! - The builtin registry, checker, optimizer, and AST-to-EIR builtin lowering path.
//!
//! Key details:
//! - The typed runtime target has a validated `Str -> Str` EIR signature.
//! - Concrete helper symbols and registers are selected only by the target backend.

use elephc_ir::{RuntimeCallTarget, UnaryStringRuntime};

builtin! {
    contract: "rawurlencode",
    semantics: crate::semantics::unary_string_runtime(
        RuntimeCallTarget::UnaryString(UnaryStringRuntime::RawUrlEncode),
        elephc_ir::Effects::PURE,
    ),
}
