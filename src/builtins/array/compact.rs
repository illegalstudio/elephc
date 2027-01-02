//! Purpose:
//! Home of the PHP `compact` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `compact()` reads variables from the current scope by name, so its lowering runs against
//!   the materialized dynamic symbol table (the eval scope): the call site applies the same
//!   scope barrier as `extract()`, locals are flushed before the call, and every argument —
//!   literal or dynamic — is resolved by name at run time through `__rt_compact_arg`.
//!   The contract's variadic shape owns arity.
//! - The result is always a fresh associative `array<string, mixed>`.
//! - php-src refuses dynamic calls (`zend_forbid_dynamic_call`), so the callable policy stays
//!   static-only.

builtin! {
    contract: "compact",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Compact,
    ),
}
