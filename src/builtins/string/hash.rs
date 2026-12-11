//! Purpose:
//! Home of the PHP `hash` builtin: single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The contract declares PHP's four parameters and caps `max_args` at 3: this native
//!   routine takes `$algo`, `$data` and `$binary`. A direct call that passes `$options` never
//!   reaches it (the name resolver sends it to the hash prelude's `__elephc_hash_opts`), and
//!   the cap keeps a callable wrapper (`hash(...)`, `"hash"`) at the three operands the
//!   backend lowers, so `$options` through a callable is an arity error at compile time.


builtin! {
    contract: "hash",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Hash,
    ),
}
