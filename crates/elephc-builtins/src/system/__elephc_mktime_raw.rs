//! Purpose:
//! Home of the internal `__elephc_mktime_raw` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - This is an internal builtin (`internal: true`) not exposed as a PHP-visible function.
//!   It is used by the synthetic DateTime body as a raw mktime alias.
//! - The typed runtime target delegates to the same emitter as `mktime`.


builtin! {
    contract: "__elephc_mktime_raw",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ElephcMktimeRaw,
    ),
}
