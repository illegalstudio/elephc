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
//! - The order is php-src's `PHP_FUNCTION(getopt)`: the `$long_options` type check, then `1`
//!   into `$rest_index`, then the parse, whose long option conversions can run PHP code that
//!   reads it, then the final index, and only then what a conversion threw (the settle).
//! - What a conversion threw (`GetoptTakeThrow`) and the runtime's own reference to the long
//!   options (`GetoptTakeLongOptions`) leave their data words right after the call and reach
//!   the settle as operands: the final store can release an object whose destructor calls
//!   `getopt()` again, and that call must neither see nor settle this one's. The settle
//!   releases the long options after the store, as php frees a by-value argument once the
//!   call returned, then throws.

use crate::builtins::semantics::{
    BuiltinArgumentLowering, BuiltinCallablePolicy, BuiltinEffects, BuiltinLowering,
    BuiltinLoweringContext, BuiltinLoweringError, BuiltinRequirements, BuiltinResultOwnership,
    BuiltinResultType, BuiltinRuntimeFunctions, BuiltinSemanticInput, BuiltinSemantics,
    BuiltinTargetStrategy, BuiltinTargetSupport, BuiltinValidation, LoweredBuiltinValue,
    NormalizedBuiltinCall,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::{Effects, Immediate, Op, RuntimeCallTarget, RuntimeFnId, ValueId};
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

/// Checks `$long_options`, assigns 1 to a passed `$rest_index`, parses the options, assigns
/// where the parse stopped, and settles what a long option conversion threw.
///
/// An omitted `$rest_index` arrives in one of two shapes: positional planning passes no third
/// operand, and named-argument planning materializes the `null` default, which has no home
/// to store into. Neither is assigned.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let span = Some(call.span);
    let mut operands = vec![call.operand(0)?];
    let long = if call.operands.len() > 1 {
        Some(call.operand(1)?)
    } else {
        None
    };
    let target = call
        .operands
        .get(2)
        .copied()
        .filter(|target| !is_omitted_output_default(ctx, *target));
    if let Some(long) = long {
        emit_void_runtime_call(ctx, RuntimeFnId::GetoptLongOptionsGuard, vec![long], span);
        operands.push(long);
    }
    if let Some(target) = target {
        let one = ctx.emit_value(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(1)),
            PhpType::Int,
            Op::ConstI64.default_effects(),
            span,
        );
        store_rest_index(ctx, target, one.value, span)?;
    }
    let options = ctx.emit_runtime_call(
        RuntimeCallTarget::Function(RuntimeFnId::Getopt),
        operands,
        PhpType::Mixed,
        RuntimeFnId::Getopt.effects(),
        span,
    );
    let taken = long.map(|_| {
        [RuntimeFnId::GetoptTakeThrow, RuntimeFnId::GetoptTakeLongOptions].map(|take| {
            ctx.emit_runtime_call(
                RuntimeCallTarget::Function(take),
                vec![options.value],
                PhpType::Int,
                take.effects(),
                span,
            )
            .value
        })
    });
    if let Some(target) = target {
        let rest_index = ctx.emit_runtime_call(
            RuntimeCallTarget::Function(RuntimeFnId::GetoptRestIndex),
            vec![options.value],
            PhpType::Int,
            RuntimeFnId::GetoptRestIndex.effects(),
            span,
        );
        store_rest_index(ctx, target, rest_index.value, span)?;
    }
    if let Some([thrown, long_options]) = taken {
        emit_void_runtime_call(
            ctx,
            RuntimeFnId::GetoptSettle,
            vec![options.value, thrown, long_options],
            span,
        );
    }
    Ok(options)
}

/// Emits a runtime operation that answers nothing on `operands`.
fn emit_void_runtime_call(
    ctx: &mut dyn BuiltinLoweringContext,
    function: RuntimeFnId,
    operands: Vec<ValueId>,
    span: Option<crate::span::Span>,
) {
    ctx.emit_runtime_call(
        RuntimeCallTarget::Function(function),
        operands,
        PhpType::Void,
        function.effects(),
        span,
    );
}

/// Assigns `value` to the variable `$rest_index` was passed as.
fn store_rest_index(
    ctx: &mut dyn BuiltinLoweringContext,
    target: ValueId,
    value: ValueId,
    span: Option<crate::span::Span>,
) -> Result<(), BuiltinLoweringError> {
    if ctx.store_operand_local(target, value, PhpType::Int, span) {
        return Ok(());
    }
    Err(BuiltinLoweringError::new(
        "getopt() parameter $rest_index must be a variable the lowering can store into",
    ))
}

/// Returns whether an output operand is the planned default of an omitted argument: the
/// `null` literal, which lowers to a constant typed `Void`.
fn is_omitted_output_default(ctx: &dyn BuiltinLoweringContext, operand: ValueId) -> bool {
    matches!(ctx.value_php_type(operand), PhpType::Void)
}
