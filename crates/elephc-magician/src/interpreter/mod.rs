//! Purpose:
//! Interprets EvalIR against a materialized caller scope.
//! The interpreter is generic over runtime value operations so it can execute
//! by manipulating opaque elephc runtime-cell handles.
//!
//! Called from:
//! - Future `crate::__elephc_eval_execute()` implementation.
//! - `cargo test -p elephc-magician` for scope/value-flow validation.
//!
//! Key details:
//! - This module does not own PHP values. Constants and operations are delegated
//!   to `RuntimeValueOps`, which will be backed by elephc runtime hooks.

mod array_literals;
mod argument_value_owners;
mod call_argument_owners;

use argument_value_owners::*;
use call_argument_owners::*;
pub(crate) mod array_references;
pub mod builtin_metadata;
mod builtin_interfaces;
mod builtins;
mod constant_eval;
mod constants;
mod context_calls;
pub use context_calls::*;
mod bytecode;
mod control;
mod dynamic_functions;
mod expressions;
mod generics;
mod include_exec;
mod operands;
mod libc_shims;
mod null_object_boundaries;
mod reflection;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod repl;
mod return_type_compat;
mod return_values;
mod runtime_ops;
pub(crate) use runtime_ops::{EVAL_TAG_BOOL, EVAL_TAG_FLOAT, EVAL_TAG_INT, EVAL_TAG_NULL, EVAL_TAG_STRING};
mod scope_cells;
mod persistent_references;
mod superglobals;
mod statements;
#[cfg(not(test))]
mod output_handlers;
#[cfg(not(test))]
mod pcntl_escape;
mod throwables;

use crate::context::{
    ElephcEvalContext, ElephcEvalExecutionScope, EvalArrayCursor, EvalArrayReferenceKey,
    EvalReferenceTarget, EvalClosure, EvalClosureCaptureBinding, EvalClosureObjectTarget,
    NativeCallableDefault, NativeCallableSignature, NativeFunction,
};
use crate::diagnostic_site::{self, SiteGuard};
use crate::errors::{EvalParseError, EvalStatus};
use crate::eval_ir::{
    EvalArrayElement, EvalAttribute, EvalAttributeArg, EvalBinOp, EvalCallArg, EvalCatch,
    EvalCastType, EvalClass, EvalClassConstant, EvalClassMethod, EvalClassProperty, EvalConst,
    EvalEnum, EvalEnumBackingType, EvalEnumCase, EvalExpr, EvalFunction, EvalInstanceOfTarget,
    EvalInterface, EvalInterfaceMethod, EvalInterfaceProperty, EvalMagicConst, EvalMatchArm,
    EvalParameterType, EvalParameterTypeVariant, EvalProgram, EvalStmt, EvalSwitchCase, EvalTrait,
    EvalTraitAdaptation, EvalUnaryOp, EvalVisibility,
};
#[cfg(test)]
use crate::parser::parse_fragment;
use crate::scope::{ElephcEvalScope, ScopeCellOwnership, ScopeEntry};
use crate::value::RuntimeCellHandle;
use array_literals::*;
pub(crate) use array_literals::eval_numeric_string_array_key;
use array_references::eval_owned_reference_target_value;
use builtin_interfaces::*;
use builtins::*;
use constant_eval::*;
use constants::*;
pub(crate) use bytecode::with_executable_cache_key;
pub use control::EvalOutcome;
use control::{
    BoundMethodArg, BoundNativeFunctionArgs, BoundNativeFunctionRefSlot,
    EvalByRefBindingMode, EvalControl, EvalPredefinedConstant, EvalSprintfSpec,
    EvaluatedCallArg, EvaluatedCallable,
};
use dynamic_functions::*;
use expressions::*;
use generics::*;
use include_exec::*;
use operands::*;
use libc_shims::*;
use null_object_boundaries::*;
use reflection::*;
use return_type_compat::*;
use return_values::*;
pub use runtime_ops::{
    NativeCallableParameterMetadata, NativeCallableSignatureMetadata, RuntimeValueOps,
};
use runtime_ops::*;
#[cfg(not(test))]
pub(crate) use pcntl_escape::value_contains_foreign_pcntl_callable;
use scope_cells::*;
use persistent_references::*;
#[cfg_attr(test, allow(unused_imports))]
pub(crate) use persistent_references::publish_native_references;
#[cfg(not(test))]
pub(crate) use generics::reference_sources::{
    coerce_compiled_reference_write, compiled_write_constraint, CompiledWriteConstraint,
};
use superglobals::*;
pub(crate) use superglobals::reset_unset_superglobals;
#[cfg(not(test))]
pub(crate) use statements::eval_dynamic_destructor_for_object_cell;
#[cfg(not(test))]
pub(crate) use statements::eval_object_clone_with_properties_for_ffi;
#[cfg(not(test))]
pub(crate) use statements::eval_property_set_for_ffi;
#[cfg(not(test))]
pub(crate) use output_handlers::eval_ob_handler_callback;
#[cfg(not(test))]
pub(crate) use output_handlers::release_ob_handler_callbacks;
use statements::*;
use throwables::*;
use std::ffi::{CStr, CString};
use std::mem::MaybeUninit;
use std::net::ToSocketAddrs;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

/// Renders the stack trace of a Throwable that interpreted code is creating.
#[cfg(not(test))]
pub(crate) fn throwable_trace_text(
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> String {
    builtins::eval_throwable_trace_text(context, values)
}

/// Executes an EvalIR program and returns the eval result cell.
pub fn execute_program(
    program: &EvalProgram,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut context = ElephcEvalContext::new();
    execute_program_with_context(&mut context, program, scope, values)
}

/// Executes an EvalIR program with a persistent eval context for dynamic declarations.
pub fn execute_program_with_context(
    context: &mut ElephcEvalContext,
    program: &EvalProgram,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match execute_program_outcome_with_context(context, program, scope, values)? {
        EvalOutcome::Value(result) => Ok(result),
        EvalOutcome::Throwable(error) => {
            context.set_pending_throw(error);
            Err(EvalStatus::UncaughtThrowable)
        }
    }
}

/// Executes an EvalIR program and preserves escaping Throwable cells.
///
/// A fragment that fits the bytecode slice runs there. Any named gap, or a cached
/// gap for the same source, keeps the tree walker.
pub fn execute_program_outcome_with_context(
    context: &mut ElephcEvalContext,
    program: &EvalProgram,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalOutcome, EvalStatus> {
    let previous_strict_types = context.strict_types();
    context.set_strict_types(program.strict_types());
    let site = SiteGuard::enter(diagnostic_site::intern(&context.eval_file_magic()), 1);
    let executed = match bytecode::try_execute(context, program, scope, values) {
        Ok(Some(control)) => Ok(control),
        Ok(None) => execute_program_statements(program, context, scope, values),
        Err(status) => Err(status),
    };
    drop(site);
    context.set_strict_types(previous_strict_types);
    match executed {
        Ok(EvalControl::None | EvalControl::ReturnVoid) => values.null().map(EvalOutcome::Value),
        Ok(EvalControl::Return(result)) => {
            let result = if result.is_borrowed() { values.retain(result)? } else { result };
            Ok(EvalOutcome::Value(result))
        }
        Ok(EvalControl::Throw(result)) => {
            let result = if result.is_borrowed() { values.retain(result)? } else { result };
            Ok(EvalOutcome::Throwable(result))
        }
        Ok(EvalControl::Break | EvalControl::Continue | EvalControl::Goto(_)
            | EvalControl::BreakOuter(_) | EvalControl::ContinueOuter(_)) => {
            Err(EvalStatus::UnsupportedConstruct)
        }
        Err(EvalStatus::UncaughtThrowable) => context
            .take_pending_throw()
            .map(EvalOutcome::Throwable)
            .ok_or(EvalStatus::UncaughtThrowable),
        Err(status) => Err(status),
    }
}

/// Clears the eval `preg_last_error()` code at a `--web` request boundary.
///
/// A worker serves every request on one reused thread, so an error recorded by one request's
/// eval would otherwise be the next request's `preg_last_error()` before it ran any regex.
/// Once the regex provider registered it, the code is the compiled `_preg_last_error`, which
/// the generated request reset also clears; this covers the thread-local fallback slot.
pub(crate) fn reset_request_regex_state() {
    builtins::eval_preg_set_last_error(0);
}

/// Returns the current interpreter availability status for the ABI stub.
pub fn current_stub_status() -> EvalStatus {
    EvalStatus::UnsupportedConstruct
}

#[cfg(test)]
mod tests;
