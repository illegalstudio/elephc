//! Purpose:
//! Home of the PHP `preg_quote` builtin and its backend-neutral runtime semantics.
//!
//! Called from:
//! - The builtin registry, checker, optimizer, and AST-to-EIR builtin lowering path.
//!
//! Key details:
//! - The typed runtime target has a validated `Str, ?Str -> Str` EIR signature: the
//!   delimiter operand is optional, and an absent, `null`, or empty delimiter escapes
//!   nothing extra, matching php-src's first-byte delimiter rule.
//! - Escaping never inspects state outside its arguments and php-src validates no
//!   delimiter, so the call is `PURE` and its result is a `Fresh` string, exactly like
//!   `quotemeta()`; concrete helper symbols and registers are backend-selected.

builtin! {
    contract: "preg_quote",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::PregQuote),
}
