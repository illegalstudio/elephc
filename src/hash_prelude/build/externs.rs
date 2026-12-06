//! Purpose:
//! The `extern "elephc_crypto"` block of the hash prelude: one declaration per C-ABI
//! entry point of `crates/elephc-crypto/src/prelude_abi.rs`.
//!
//! Called from:
//! - `crate::hash_prelude::build::hash_declarations`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::hash_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - Every integer crosses the boundary as `int` (C `i64`), and a string argument is
//!   passed with its byte length, so NUL bytes survive.
//! - The signatures must match the bridge crate; `crate::hash_prelude::tests` checks the
//!   names against its source.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Declares the bridge extern `elephc_crypto_operand`.
pub(super) fn decl_extern_elephc_crypto_operand() -> Stmt {
    extern_fn("elephc_crypto_operand", "elephc_crypto")
        .param("index", CType::Int)
        .param("bytes", CType::Str)
        .param("length", CType::Int)
        .returns(CType::Void)
        .build()
}

/// Declares the bridge extern `elephc_crypto_out_ptr`.
pub(super) fn decl_extern_elephc_crypto_out_ptr() -> Stmt {
    extern_fn("elephc_crypto_out_ptr", "elephc_crypto")
        .returns(CType::Ptr)
        .build()
}

/// Declares the bridge extern `elephc_crypto_algo_kind`.
pub(super) fn decl_extern_elephc_crypto_algo_kind() -> Stmt {
    extern_fn("elephc_crypto_algo_kind", "elephc_crypto")
        .param("algo", CType::Str)
        .param("algo_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_crypto_algo_name`.
pub(super) fn decl_extern_elephc_crypto_algo_name() -> Stmt {
    extern_fn("elephc_crypto_algo_name", "elephc_crypto")
        .param("index", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_crypto_algo_size`.
pub(super) fn decl_extern_elephc_crypto_algo_size() -> Stmt {
    extern_fn("elephc_crypto_algo_size", "elephc_crypto")
        .param("algo", CType::Str)
        .param("algo_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_crypto_pbkdf2`.
pub(super) fn decl_extern_elephc_crypto_pbkdf2() -> Stmt {
    extern_fn("elephc_crypto_pbkdf2", "elephc_crypto")
        .param("algo", CType::Str)
        .param("algo_len", CType::Int)
        .param("iterations", CType::Int)
        .param("length", CType::Int)
        .param("binary", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_crypto_hkdf`.
pub(super) fn decl_extern_elephc_crypto_hkdf() -> Stmt {
    extern_fn("elephc_crypto_hkdf", "elephc_crypto")
        .param("algo", CType::Str)
        .param("algo_len", CType::Int)
        .param("length", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_crypto_mhash_count`.
pub(super) fn decl_extern_elephc_crypto_mhash_count() -> Stmt {
    extern_fn("elephc_crypto_mhash_count", "elephc_crypto")
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_crypto_mhash_algo`.
pub(super) fn decl_extern_elephc_crypto_mhash_algo() -> Stmt {
    extern_fn("elephc_crypto_mhash_algo", "elephc_crypto")
        .param("id", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_crypto_mhash_name`.
pub(super) fn decl_extern_elephc_crypto_mhash_name() -> Stmt {
    extern_fn("elephc_crypto_mhash_name", "elephc_crypto")
        .param("id", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_crypto_mhash_s2k`.
pub(super) fn decl_extern_elephc_crypto_mhash_s2k() -> Stmt {
    extern_fn("elephc_crypto_mhash_s2k", "elephc_crypto")
        .param("id", CType::Int)
        .param("length", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Declares the bridge extern `elephc_crypto_open_error`.
pub(super) fn decl_extern_elephc_crypto_open_error() -> Stmt {
    extern_fn("elephc_crypto_open_error", "elephc_crypto")
        .param("path", CType::Str)
        .param("path_len", CType::Int)
        .returns(CType::Int)
        .build()
}
