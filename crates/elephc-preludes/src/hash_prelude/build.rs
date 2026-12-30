//! Purpose:
//! Assembles the hash prelude: the bridge externs, the `HashContext` class, the internal
//! helpers and the PHP-visible functions, in the order of the PHP form.
//!
//! Called from:
//! - `crate::hash_prelude::hash_declarations`.
//!
//! Key details:
//! - One builder function per declaration, transcribed from
//!   `crate::hash_prelude::fragments`; the oracle test in `crate::hash_prelude` compares
//!   the result with the parse of that PHP form.
//! - Every declaration gets a synthetic span, which is how type resolution tells a
//!   PHP-surface `array` parameter from an internal raw packed-array ABI.

mod classes;
mod externs;
mod functions;
mod helpers;

use elephc_chopper::syntax::parser::ast::{Program, Stmt, StmtKind};
use elephc_chopper::syntax::span::Span;
use crate::synthetic_class::internal_declarations;

/// Builds the whole hash surface, one declaration per helper.
pub fn hash_declarations() -> Program {
    let mut declarations = internal_declarations(|| {
        vec![
            externs::decl_extern_elephc_crypto_operand(),
            externs::decl_extern_elephc_crypto_out_ptr(),
            externs::decl_extern_elephc_crypto_algo_kind(),
            externs::decl_extern_elephc_crypto_algo_name(),
            externs::decl_extern_elephc_crypto_algo_size(),
            externs::decl_extern_elephc_crypto_pbkdf2(),
            externs::decl_extern_elephc_crypto_hkdf(),
            externs::decl_extern_elephc_crypto_mhash_count(),
            externs::decl_extern_elephc_crypto_mhash_algo(),
            externs::decl_extern_elephc_crypto_mhash_name(),
            externs::decl_extern_elephc_crypto_mhash_s2k(),
            externs::decl_extern_elephc_crypto_open_error(),
            classes::decl_class_hashcontext(),
            helpers::decl_fn_elephc_hash_out(),
            helpers::decl_fn_elephc_hash_type_name(),
            helpers::decl_fn_elephc_hash_algo(),
            helpers::decl_fn_elephc_hash_spec(),
            helpers::decl_fn_elephc_hash_path(),
            helpers::decl_fn_elephc_hash_open(),
            helpers::decl_fn_elephc_hash_read_failed(),
            helpers::decl_fn_elephc_hash_read_failed_throwing(),
            helpers::decl_fn_elephc_hash_feed(),
            helpers::decl_fn_elephc_hash_stream_digest(),
            helpers::decl_fn_elephc_hash_live(),
            helpers::decl_fn_elephc_hash_arity(),
            helpers::decl_fn_elephc_hash_unset(),
            helpers::decl_fn_elephc_hash_string(),
            helpers::decl_fn_elephc_hash_binary(),
            helpers::decl_fn_elephc_hash_opts(),
            helpers::decl_fn_elephc_hash_file_opts(),
            functions::decl_fn_hash_init(),
            functions::decl_fn_hash_update(),
            functions::decl_fn_hash_update_file(),
            functions::decl_fn_hash_update_stream(),
            functions::decl_fn_hash_final(),
            functions::decl_fn_hash_copy(),
            functions::decl_fn_hash_hmac_algos(),
            functions::decl_fn_hash_hmac_file(),
            functions::decl_fn_hash_pbkdf2(),
            functions::decl_fn_hash_hkdf(),
            functions::decl_fn_md5_file(),
            functions::decl_fn_sha1_file(),
            functions::decl_fn_mhash_count(),
            functions::decl_fn_mhash_get_block_size(),
            functions::decl_fn_mhash_get_hash_name(),
            functions::decl_fn_mhash_keygen_s2k(),
            functions::decl_fn_mhash(),
        ]
    });
    for stmt in &mut declarations {
        mark_synthetic(stmt);
    }
    declarations
}

/// Gives a built declaration, and the members of a class, a synthetic non-zero span.
///
/// The builders create nodes with `Span::dummy()`. Type resolution reads
/// `span.line != 0` to tell a PHP-surface `array` (packed or hash) from an internal raw
/// packed-array ABI, so every declaration needs a synthetic span before checking. The
/// oracle strips spans and is unaffected.
fn mark_synthetic(stmt: &mut Stmt) {
    let span = Span::synthetic();
    match &mut stmt.kind {
        StmtKind::FunctionDecl { .. } | StmtKind::ExternFunctionDecl { .. } => {
            stmt.span = span;
        }
        StmtKind::ClassDecl {
            properties,
            methods,
            constants,
            ..
        } => {
            stmt.span = span;
            for property in properties {
                property.span = span;
            }
            for method in methods {
                method.span = span;
            }
            for constant in constants {
                constant.span = span;
            }
        }
        _ => {}
    }
}
