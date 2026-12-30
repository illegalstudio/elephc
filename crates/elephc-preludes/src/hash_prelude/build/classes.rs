//! Purpose:
//! The `HashContext` class of the hash prelude: PHP 8's incremental hashing object.
//!
//! Called from:
//! - `crate::hash_prelude::build::hash_declarations`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::hash_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - The object holds the Mixed context cell in `$__elephc_ctx` and adds no
//!   retain/release of its own; see `crate::hash_prelude` for the ownership model.
//! - `__clone()` gives the copy its own native context, so a clone and its source
//!   diverge like the two sides of `hash_copy()`.

use elephc_chopper::syntax::parser::ast::*;
use crate::synthetic_class::*;

/// Builds the `HashContext` class, transcribed from the PHP form.
pub fn decl_class_hashcontext() -> Stmt {
    class("HashContext")
        .final_()
        .prop("algo", TypeExpr::Str, Some(e_str("")))
        .prop("__elephc_ctx", t_mixed(), Some(e_null()))
        .prop("__elephc_finalized", TypeExpr::Bool, Some(e_bool(false)))
        .method(
            method("__construct")
                .private(),
        )
        .method(
            method("__elephc_wrap")
                .static_()
                .param("algo", TypeExpr::Str)
                .param("raw", t_mixed())
                .returns(t_class("HashContext"))
                .body(vec![
                    s_assign("ctx", e_new_self(vec![])),
                    s_prop_assign(e_var("ctx"), "algo", e_var("algo")),
                    s_prop_assign(e_var("ctx"), "__elephc_ctx", e_var("raw")),
                    s_return(e_var("ctx")),
                ]),
        )
        .method(
            method("__clone")
                .body(vec![
                    s_if(
                        e_this_prop("__elephc_finalized"),
                        vec![
                            s_throw(e_new_fq("ValueError", vec![e_str("Cannot clone a finalized HashContext")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("_raw", e_this_prop("__elephc_ctx")),
                    s_prop_assign(e_this(), "__elephc_ctx", e_call("__elephc_hash_ctx_copy", vec![e_var("_raw")])),
                ]),
        )
        .method(
            method("__debugInfo")
                .returns(t_array())
                .body(vec![
                    s_return(e_array_assoc(vec![(e_str("algo"), e_this_prop("algo"))])),
                ]),
        )
        .method(
            method("__serialize")
                .returns(t_array())
                .body(vec![
                    s_throw(e_new_fq("Exception", vec![e_str("Serialization of 'HashContext' is not supported: the native hashing state cannot be captured")])),
                ]),
        )
        .build()
}
