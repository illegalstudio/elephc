//! Purpose:
//! Declares the internal field hydration operation for PostgreSQL results.
//!
//! Called from:
//! - The pg_fetch_object prelude.
//!
//! Key details:
//! - Stores a database column before invoking the row constructor.
builtin! {
    contract: "__elephc_pg_hydrate_property",
    semantics: crate::semantics::runtime_fn_semantics(elephc_ir::RuntimeFnId::ElephcPgHydrateProperty),
}
