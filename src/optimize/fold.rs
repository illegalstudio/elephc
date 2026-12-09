//! Purpose:
//! Runs constant folding over expressions and declaration defaults.
//! Delegates scalar, cast, and operator evaluation while preserving PHP-visible runtime failures.
//!
//! Called from:
//! - `crate::optimize::fold_constants()`
//!
//! Key details:
//! - Only fold results that are unambiguous PHP equivalents; division by zero and effectful expressions must remain runtime behavior.

mod array_key;
mod casts;
mod compare;
mod defined;
pub(crate) mod expr;
mod inline_closure;
mod ops;
mod pipes;
mod scalar;

pub(super) use compare::loose_eq_values;
pub(super) use defined::{fold_known_class_constant_defined, with_known_class_constants};
pub(super) use expr::{fold_enum_case, fold_expr, fold_method, fold_params, fold_property};
pub(super) use ops::try_fold_array_access;
pub(crate) use array_key::float_key_is_silent;
pub(super) use scalar::{assigned_array_fact, assigned_scalar_value, scalar_value, ScalarValue};
