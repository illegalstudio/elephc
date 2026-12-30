//! Purpose:
//! Home of PHP's `openssl_get_cipher_methods` builtin and default-provider inventory target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through the builtin registry.
//!
//! Key details:
//! - The AOT backend returns the managed OpenSSL 3.6.4 default-provider catalog;
//!   `eval()` retains its smaller pure-Rust cipher subset.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "openssl_get_cipher_methods",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::OpensslGetCipherMethods,
    ),
}

/// Returns an indexed string-array type for the method inventory.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}
