//! Purpose:
//! Groups assignment-statement parsers and re-exports their shared lowering helpers.
//! Separates compound, list, local, postfix, and simple assignment surfaces.
//!
//! Called from:
//! - `crate::syntax::parser::stmt::parse_stmt()`.
//!
//! Key details:
//! - Assignment statement parsing is split to keep PHP l-value and evaluation-order rules localized.

mod compound;
mod list;
mod locals;
mod postfix;
mod runtime_write;
pub(super) use runtime_write::try_parse_runtime_write;
mod simple;

pub(crate) use list::{
    lower_destructuring_assignment_expression,
    parse_destructuring_pattern_unpack,
    starts_destructuring_pattern,
    try_parse_destructuring_assignment_expression_pattern,
};
pub(super) use list::{
    parse_list_construct_unpack,
    parse_list_unpack,
};
pub(super) use locals::{
    looks_like_typed_assign,
    parse_global,
    parse_incdec_stmt,
    parse_static_var,
    parse_typed_assign,
};
pub use postfix::assignment_target_store_stmt;
pub(crate) use postfix::{
    assignment_target_append_stmt, lower_nested_append_assignment,
    can_replay_assignment_target,
    lower_postfix_incdec_assignment, lower_scoped_instance_dimension_incdec,
    update_dimension_base_is_snapshotted,
    update_index_needs_snapshot,
};
pub(crate) use compound::{is_valid_reference_source, vivify_reference_root};
pub(super) use postfix::{
    try_parse_computed_property_element_postfix_incdec,
    try_parse_postfix_assignment,
    try_parse_postfix_incdec,
    try_parse_scoped_postfix_incdec,
    try_parse_scoped_property_assignment,
};
pub(super) use simple::parse_variable_stmt;
