//! Purpose:
//! Home of the PHP `getopt` builtin: its declaration, checker hook and EIR lowering.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_getopt` parses the process arguments as php-src's `php_getopt()` does and returns
//!   a fresh `Mixed` cell, so the result type is pinned to `Mixed` for the checker and EIR.
//! - `$rest_index` is a write-only by-reference output, so PHP code does not predeclare it.
//!   Only a checker hook can accept an undefined variable there (the `similar_text()` model):
//!   `lazy_check` leaves it uninferred, the checker types it `int` after the call
//!   (`effects::scalar_output_type`), and the lowering assigns the index the runtime left in
//!   its data word through `store_operand_local`, which routes by storage kind.
//! - A property or array element is rejected at check time: PHP accepts them, but the
//!   lowering has no way to write back into one.

use crate::builtins::semantics::{
    BuiltinArgumentLowering, BuiltinCallablePolicy, BuiltinEffects, BuiltinLowering,
    BuiltinLoweringContext, BuiltinLoweringError, BuiltinRequirements, BuiltinResultOwnership,
    BuiltinResultType, BuiltinRuntimeFunctions, BuiltinSemanticInput, BuiltinSemantics,
    BuiltinTargetStrategy, BuiltinTargetSupport, BuiltinValidation, LoweredBuiltinValue,
    NormalizedBuiltinCall,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::{Effects, RuntimeCallTarget, RuntimeFnId, ValueId};
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::PhpType;

builtin! {
    contract: "getopt",
    check: check,
    lazy_check: true,
    semantics: BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Shared(mixed_result),
        effects: BuiltinEffects::Static(CALL_EFFECTS),
        result_ownership: BuiltinResultOwnership::Fresh,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirGraph,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::One(RuntimeFnId::Getopt),
        argument_lowering: BuiltinArgumentLowering::WriteOnlyMixedOutputs(&[2]),
        callable: BuiltinCallablePolicy::StaticOnly(
            "getopt() writes a by-reference output into a caller variable",
        ),
        lowering: BuiltinLowering::Eir(lower),
    },
}

/// What a call can do: read the process arguments, publish where the parse stopped, build
/// the result, assign `$rest_index`, and run arbitrary PHP while converting a long option to
/// string (`__toString()`, a warning handler), which can throw. Only network and blocking I/O
/// are left out, as for `implode()`.
const CALL_EFFECTS: Effects = Effects::from_bits_retain(
    Effects::all().bits() & !Effects::BLOCKING_IO.bits() & !Effects::NETWORK_IO.bits(),
);

/// Returns Mixed because the result is an array, or `false` where no arguments exist.
fn mixed_result(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Mixed
}

/// Returns the expression behind a possibly named argument.
fn argument_value(arg: &Expr) -> &Expr {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => value,
        _ => arg,
    }
}

/// Returns whether an argument binds `$rest_index`: by name when named, else by position.
fn binds_rest_index(arg: &Expr, index: usize) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { name, .. } => php_symbol_key(name) == "rest_index",
        _ => index == 2,
    }
}

/// Infers the option specifications and requires a plain variable for the write-only
/// `$rest_index`, which is left uninferred because it may not exist before the call.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    for (index, arg) in cx.args.iter().enumerate() {
        let value = argument_value(arg);
        if !binds_rest_index(arg, index) {
            cx.checker.infer_type(value, cx.env)?;
            continue;
        }
        if !matches!(value.kind, ExprKind::Variable(_)) {
            return Err(CompileError::new(
                value.span,
                "getopt() parameter $rest_index must be passed a variable",
            ));
        }
    }
    Ok(PhpType::Mixed)
}

/// Parses the options and, when `$rest_index` was passed, assigns where the parse stopped.
///
/// An omitted `$rest_index` arrives in one of two shapes: positional planning passes no third
/// operand, and named-argument planning materializes the `null` default, which has no home
/// to store into. Neither reads the index.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let mut operands = vec![call.operand(0)?];
    if call.operands.len() > 1 {
        operands.push(call.operand(1)?);
    }
    let options = ctx.emit_runtime_call(
        RuntimeCallTarget::Function(RuntimeFnId::Getopt),
        operands,
        PhpType::Mixed,
        RuntimeFnId::Getopt.effects(),
        Some(call.span),
    );
    let Some(target) = call.operands.get(2).copied() else {
        return Ok(options);
    };
    if is_omitted_output_default(ctx, target) {
        return Ok(options);
    }
    let rest_index = ctx.emit_runtime_call(
        RuntimeCallTarget::Function(RuntimeFnId::GetoptRestIndex),
        vec![options.value],
        PhpType::Int,
        RuntimeFnId::GetoptRestIndex.effects(),
        Some(call.span),
    );
    // The `$rest_index` store can run a destructor that throws; pin the call result in the
    // unwind chain across it so the unwinder releases it exactly once instead of leaking it
    // when the store's exception escapes (#3136).
    let pins = ctx.pin_unwind_owners(&[options.value], call.span);
    let stored = ctx.store_operand_local(target, rest_index.value, PhpType::Int, Some(call.span));
    ctx.unpin_unwind_owners(pins, call.span);
    if !stored {
        return Err(BuiltinLoweringError::new(
            "getopt() parameter $rest_index must be a variable the lowering can store into",
        ));
    }
    Ok(options)
}

/// Returns whether an output operand is the planned default of an omitted argument: the
/// `null` literal, which lowers to a constant typed `Void`.
fn is_omitted_output_default(ctx: &dyn BuiltinLoweringContext, operand: ValueId) -> bool {
    matches!(ctx.value_php_type(operand), PhpType::Void)
}
