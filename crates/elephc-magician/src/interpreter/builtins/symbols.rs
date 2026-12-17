//! Purpose:
//! Orchestrates symbol, constant, class, and language-construct eval builtins.
//!
//! Called from:
//! - `crate::interpreter::builtins` re-exports used by core call dispatch.
//!
//! Key details:
//! - Concrete builtin behavior lives in focused `symbols/` modules so each
//!   source file stays cohesive and below the ordinary 500 LoC guideline.

use super::super::*;

mod class_alias;
mod class_attribute_args;
mod class_attribute_names;
mod class_exists;
mod class_get_attributes;
mod class_implements;
mod class_parents;
mod class_uses;
mod clone;
mod dispatch;
mod empty;
mod enum_exists;
mod function_exists;
mod get_called_class;
mod get_class;
mod get_class_methods;
mod get_class_vars;
mod get_declared_classes;
mod get_declared_interfaces;
mod get_declared_traits;
mod get_object_vars;
mod get_parent_class;
mod get_resource_id;
mod get_resource_type;
mod interface_exists;
mod is_a;
mod is_callable;
mod is_subclass_of;
mod isset;
mod method_exists;
mod property_exists;
pub(crate) mod spl_autoload;
mod spl_autoload_call;
mod spl_autoload_extensions;
mod spl_autoload_functions;
#[cfg(not(test))]
pub(crate) use spl_autoload_functions::eval_registered_spl_autoload_functions_result;
mod spl_autoload_register;
mod spl_autoload_unregister;
mod spl_classes;
mod spl_object_hash;
mod spl_object_id;
mod trait_exists;
mod unset;

pub(in crate::interpreter) use dispatch::{eval_builtin_symbols_call, eval_symbols_values_result};
pub(in crate::interpreter) use class_attribute_names::{
    eval_class_attribute_args_result, eval_reflection_attribute_array_result,
};
pub(in crate::interpreter) use class_implements::{
    eval_class_relation_eval_class_interface_names, eval_class_relation_result,
};
pub(in crate::interpreter) use function_exists::{
    eval_date_procedural_alias_names, eval_function_probe_exists,
};
pub(in crate::interpreter) use class_exists::eval_class_is_declared;
pub(in crate::interpreter) use get_class::eval_get_class_result;
pub(in crate::interpreter) use get_object_vars::eval_get_object_vars_result;
pub(in crate::interpreter) use get_parent_class::eval_get_parent_class_result;
pub(in crate::interpreter) use is_a::{dynamic_object_is_a, eval_class_like_name_is_instance_of, eval_is_a_relation_result};
/// Gated with its only consumer: `curl_setopt()`'s KIND 8 options are the sole caller
/// outside `is_callable()` itself, and this whole crate compiles curl-free by default.
#[cfg(feature = "curl")]
pub(in crate::interpreter) use is_callable::eval_callable_probe_exists;
pub(in crate::interpreter) use is_callable::{
    eval_builtin_is_callable_call, eval_is_callable_call_with_evaluated_args,
    eval_is_callable_value,
};
pub(in crate::interpreter) use method_exists::eval_member_exists_result;
#[cfg(not(test))]
pub(crate) use is_a::eval_class_name_is_a_bridge;
pub(crate) use spl_autoload::eval_spl_autoload_class;
pub(in crate::interpreter) use spl_autoload::eval_autoload_target_exists;
pub(crate) use spl_autoload::eval_spl_autoload_classlike_definition;
#[cfg(not(test))]
pub(crate) use spl_autoload_register::register_spl_autoload_callback_unchecked;
#[cfg(not(test))]
pub(crate) use spl_autoload_register::runtime_spl_autoload_callback_is_registered;
#[cfg(not(test))]
pub(crate) use spl_autoload_register::unregister_runtime_spl_autoload_callback;
