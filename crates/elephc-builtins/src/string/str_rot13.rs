//! Purpose:
//! Binds PHP `str_rot13` to its typed unary string runtime transform.
//!
//! Called from:
//! - The builtin registry, checker, and AST-to-EIR lowering path.
//!
//! Key details:
//! - The runtime shifts ASCII letters and preserves all other PHP bytes.

use elephc_ir::{RuntimeCallTarget, UnaryStringRuntime};

builtin! {
    contract: "str_rot13",
    semantics: crate::semantics::unary_string_runtime(
        RuntimeCallTarget::UnaryString(UnaryStringRuntime::StrRot13),
        elephc_ir::Effects::PURE,
    ),
}
