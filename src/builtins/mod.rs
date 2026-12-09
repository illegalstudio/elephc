//! Purpose:
//! Single source of truth for PHP builtin functions: each builtin is declared
//! once via `builtin!` and collected through `inventory` into a lazy registry
//! that drives the catalog, signatures, type-check, lowering dispatch, and docs.
//!
//! Called from:
//! - Checker, optimizer, EIR lowering, callable wrappers, and `gen_builtins`.
//!
//! Key details:
//! - Homes live under `<area>/<name>.rs` and select backend-neutral EIR semantics.
//! - Backend dispatch consumes typed runtime targets and never PHP function names.

#[macro_use]
mod macros;
pub mod semantics;
pub mod spec;
pub mod registry;
pub mod docs;
pub(crate) mod convert;
mod requirements;
mod array;
mod callables;
mod curl;
mod intl;
mod io;
pub(crate) mod mbstring;
mod mbstring_callback;
mod string;
mod math;
pub(crate) mod gmp;
pub(crate) mod sodium;
mod spl;
mod pointers;
pub(crate) mod proc;
pub(crate) mod system;
pub(crate) use array::array_column::rows_need_generic_helper as array_column_rows_need_generic_helper;
pub(crate) use array::array_merge::indexed_operands_result_type as array_merge_indexed_result_type;
pub(crate) use system::constant::literal_class_constant_expr;
pub(crate) use system::define::literal_define_arguments;
pub(crate) use system::preg_match::{
    capture_output_type as preg_capture_output_type,
    is_capture_matrix as is_preg_capture_matrix,
    passes_parameter_from as preg_passes_parameter_from,
    preg_match_uses_boxed_capture,
    uses_extended_capture as preg_match_uses_extended_capture,
};
mod types;
pub(crate) mod xml;
#[cfg(test)]
mod parity_tests;
