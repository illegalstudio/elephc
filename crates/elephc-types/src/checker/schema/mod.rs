//! Purpose:
//! Collects and validates declaration schemas before body type checking.
//! Builds function, class, interface, enum, trait, and FFI metadata consumed by later checker phases.
//!
//! Called from:
//! - `crate::checker::driver::init`
//!
//! Key details:
//! - Schema checks run before expression inference so all declarations are available for recursive references.

pub mod validation;
mod attribute_refs;
mod class_constants;
mod defaults;
mod property_default_selectors;
mod interfaces;
mod repeated_interfaces;
mod classes;
mod enums;
mod const_expr_forms;
mod enum_backing;
mod enum_traits;
mod enum_factories;

pub use attribute_refs::drop_unresolvable_attribute_arg_refs;
pub use class_constants::validate_deferred_class_constants;
pub use defaults::validate_deferred_declaration_defaults;
pub use defaults::normalize_signature_default_receivers;
pub use classes::deferred_default_error;
pub use defaults::normalize_lexical_callable_default;
pub use property_default_selectors::collect_globals as collect_global_constants;
pub use classes::validate_trait_property_defaults;
pub use classes::{final_internal_class, parent_kind_error};
pub use interfaces::*;
pub use classes::*;
pub use enums::*;
pub use enum_traits::{
    declaration_positions, declaration_statement_positions, position_of, validate_trait_requirements,
    LinkOrder,
};
