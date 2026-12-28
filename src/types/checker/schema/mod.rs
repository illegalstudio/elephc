//! Purpose:
//! Collects and validates declaration schemas before body type checking.
//! Builds function, class, interface, enum, trait, and FFI metadata consumed by later checker phases.
//!
//! Called from:
//! - `crate::types::checker::driver::init`
//!
//! Key details:
//! - Schema checks run before expression inference so all declarations are available for recursive references.

pub(crate) mod validation;
mod attribute_refs;
mod class_constants;
mod defaults;
mod strict_defaults;
mod property_default_selectors;
mod interfaces;
mod repeated_interfaces;
mod classes;
mod enums;
mod const_expr_forms;
mod enum_backing;
mod enum_traits;
mod enum_factories;

pub(crate) use attribute_refs::drop_unresolvable_attribute_arg_refs;
pub(crate) use class_constants::validate_deferred_class_constants;
pub(crate) use defaults::validate_deferred_declaration_defaults;
pub(crate) use strict_defaults::validate_noncoercive_defaults;
pub(crate) use defaults::normalize_signature_default_receivers;
pub(crate) use classes::deferred_default_error;
pub(crate) use defaults::normalize_lexical_callable_default;
pub(crate) use property_default_selectors::collect_globals as collect_global_constants;
pub(crate) use classes::validate_trait_property_defaults;
pub(crate) use classes::{final_internal_class, parent_kind_error};
pub(crate) use interfaces::*;
pub(crate) use classes::*;
pub(crate) use enums::*;
pub(crate) use enum_traits::{
    declaration_positions, declaration_statement_positions, position_of, validate_trait_requirements,
    LinkOrder,
};
