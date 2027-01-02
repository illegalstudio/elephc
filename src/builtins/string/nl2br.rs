//! Purpose:
//! Home of the PHP `nl2br` builtin and its backend-neutral runtime semantics.
//!
//! Called from:
//! - The builtin registry, checker, optimizer, and AST-to-EIR builtin lowering path.
//!
//! Key details:
//! - Concrete helper symbols and registers are selected only by the target backend.

builtin! {
    contract: "nl2br",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Nl2br),
}
