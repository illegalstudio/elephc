//! Purpose:
//! Groups the exported C ABI entry points for the optional eval bridge.
//! Submodules are organized by the handle or operation family they expose.
//!
//! Called from:
//! - `crate` root re-exports for Rust tests and generated-linkage symbols.
//!
//! Key details:
//! - Every exported function installs a panic boundary before touching bridge state.
//! - Helper routines stay private to the FFI layer unless shared across families.

#[cfg(not(test))]
pub mod callables;
pub(crate) mod array_references;
#[cfg(not(test))]
mod mbstring_array_references;
pub mod context;
pub mod declared_symbols;
pub(crate) mod dynamic_destructors;
#[cfg(not(test))]
mod dynamic_properties;
pub(crate) mod ob_handlers;
pub mod execute;
pub(crate) mod global_bridge;
#[cfg(not(test))]
pub mod function_calls;
pub mod native_catalog;
pub mod native_functions;
pub mod native_constants;
pub mod native_methods;
#[cfg(not(test))]
pub mod object_construction;
#[cfg(not(test))]
mod method_lookup;
#[cfg(not(test))]
pub mod object_introspection;
#[cfg(not(test))]
pub mod object_view;
pub mod opcache_status;
#[cfg(not(test))]
pub mod reflection_classes;
pub mod request_reset;
pub mod scope;
mod scope_owners;
#[cfg(not(test))]
pub mod static_members;
pub mod symbols;
pub mod inventories;
pub(crate) mod util;

#[cfg(not(test))]
pub use callables::*;
pub use context::*;
pub use declared_symbols::*;
pub use execute::*;
#[cfg(not(test))]
pub use function_calls::*;
pub use native_catalog::*;
pub use native_functions::*;
pub use native_constants::*;
pub use native_methods::*;
pub use request_reset::*;
#[cfg(not(test))]
pub use object_construction::*;
#[cfg(not(test))]
pub use object_introspection::*;
#[cfg(not(test))]
pub use reflection_classes::*;
pub use scope::*;
#[cfg(not(test))]
pub use static_members::*;
pub use symbols::*;
pub use inventories::*;

#[cfg(test)]
mod tests;
