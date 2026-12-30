//! Purpose:
//! Home of the PHP `stream_bucket_make_writeable` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - No check hook: the common registry path infers the single argument and returns `Mixed`.


builtin! {
    contract: "stream_bucket_make_writeable",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::StreamBucketMakeWriteable,
    ),
}
