//! Purpose:
//! Lowers a checked and optimized PHP AST into EIR for the active backend.
//! Owns the AST-to-IR semantic boundary before validation and EIR codegen.
//!
//! Called from:
//! - `crate::pipeline::compile()` before optimization, register allocation, and codegen.
//!
//! Key details:
//! - Lowering preserves PHP source evaluation order by walking the AST in
//!   source order and emitting high-level EIR operations.
//! - EIR is the only production backend; unsupported lowering must fail explicitly.

pub mod array_pointer_scan;
pub mod boxed_array_appends;
pub mod builtin_datetime;
pub mod clone_overrides;
pub mod closure_param_hints;
pub mod keyed_variadic_closures;
pub mod closure_scopes;
pub mod context;
pub mod diagnostics;
pub mod effect_refinement;
pub mod effects_lookup;
pub mod eval_reference_layouts;
pub mod entry_locals;
pub mod expr;
pub mod fibers;
pub mod function;
pub mod initializer_evaluation;
pub mod initializer_reads;
pub mod integer_local_contracts;
pub mod loop_closures;
pub mod numeric_storage;
/// The padding-thunk symbol codegen calls for a dynamic `new` that omits defaulted arguments.
pub use function::dynamic_constructor_thunk_name;
pub use function::eval_native_default_helper_name;
pub use function::is_reflection_default_helper;
pub use function::{lower_array_merge_callable, lower_boxed_usort_callable, lower_prepared_builtin_callable};
pub mod ownership;
pub mod object_boundaries;
pub mod object_boundary_checks;
pub mod program;
pub mod program_eval;
pub mod boxed_operators;
pub mod string_bitwise;
pub mod reference_property_validators;
pub mod reference_storage;
pub use reference_property_validators::enable_native_reference_validation;
pub mod property_initializers;
pub mod property_default_errors;
pub mod reflection_deprecations;
pub mod reflection;
pub mod stmt;
pub mod scoped_writes;
pub mod throwable_constructors;
pub mod throwable_to_string;
pub mod validation_context;
pub mod core_methods;

#[cfg(test)]

pub use expr::body_contains_eval_call;
#[allow(unused_imports)] // used by the binary's pipeline only
pub use program::module_runs_interpreted_code;

use std::fmt;
use std::path::Path;

use elephc_codegen_support::platform::Target;
use elephc_ir::{Module, ValidationError};
use elephc_chopper::syntax::parser::ast::Program;
use elephc_types::CheckResult;

/// Lowers `program` into an EIR module for `target`.
///
/// `web` is the CLI `--web` flag; it is stored on the returned module (see
/// `elephc_ir::Module::web`) so lowering can gate request-superglobal
/// (`$_SERVER`/`$_SESSION`/…) type seeding on it, mirroring the `web` gate
/// `codegen_ir::block_emit::emit_module` already applies to `.comm` storage.
pub fn lower_program(
    program: &Program,
    check_result: &CheckResult,
    target: Target,
    web: bool,
) -> Result<Module, LoweringError> {
    program::lower(program, check_result, target, None, web)
}

/// Lowers `program` into an EIR module and records the main PHP source path.
pub fn lower_program_with_source_path(
    program: &Program,
    check_result: &CheckResult,
    target: Target,
    source_path: &Path,
) -> Result<Module, LoweringError> {
    program::lower(program, check_result, target, Some(source_path), false)
}

/// Lowers `program` into EIR while retaining both source-path and web-mode metadata.
pub fn lower_program_with_source_path_and_web(
    program: &Program,
    check_result: &CheckResult,
    target: Target,
    source_path: &Path,
    web: bool,
) -> Result<Module, LoweringError> {
    program::lower(program, check_result, target, Some(source_path), web)
}

/// Error produced while building or validating EIR.
#[derive(Debug)]
pub enum LoweringError {
    Validation(ValidationError),
    /// Retains the failing function and value metadata for remote validation failures.
    ValidationInFunction { function: String, error: ValidationError, detail: String },
    /// A PHP shape this lowering deliberately refuses, reported as a source diagnostic.
    ///
    /// Lowering refuses instead of emitting code whenever the selected path cannot honor an
    /// ABI contract, most notably a reference binding that would otherwise treat an ordinary
    /// result value as a raw reference-cell pointer.
    Unsupported(elephc_core::errors::CompileError),
}

impl fmt::Display for LoweringError {
    /// Formats the lowering error for CLI diagnostics.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoweringError::Validation(err) => write!(f, "EIR validation failed: {:?}", err),
            LoweringError::ValidationInFunction { function, error, detail } => {
                write!(f, "EIR validation failed in {function}: {error:?}{detail}")
            }
            LoweringError::Unsupported(err) => write!(
                f,
                "unsupported EIR lowering at {}:{}: {}",
                err.span.line, err.span.col, err.message
            ),
        }
    }
}

impl From<ValidationError> for LoweringError {
    /// Converts an EIR validation error into a lowering error.
    fn from(value: ValidationError) -> Self {
        LoweringError::Validation(value)
    }
}
