//! Purpose:
//! Home of the PHP `similar_text` builtin: its declaration, checker hook and EIR lowering.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The matching byte count is `__rt_similar_text`, php-src's `php_similar_char()`.
//! - `$percent` is a write-only by-reference output, so PHP code does not predeclare it.
//!   Only a checker hook can accept an undefined variable there (the `preg_match()` /
//!   `xml_parse_into_struct()` model): `lazy_check` leaves it uninferred, the checker types
//!   it `float` after the call (`effects::similar_text_output_type`), and the lowering
//!   assigns the float through `store_operand_local`, which routes by storage kind
//!   (frame local, `static`, `global`, by-reference parameter, `use (&$v)` capture).
//! - A property or array element is rejected at check time: PHP accepts them, but the
//!   lowering has no way to write back into one.
//! - The runtime function is emitted twice when `$percent` is passed: once for the count
//!   and once, with the count as a third operand, for the percentage derived from it.

use crate::builtins::semantics::{
    BuiltinArgumentLowering, BuiltinCallablePolicy, BuiltinEffects, BuiltinLowering,
    BuiltinLoweringContext, BuiltinLoweringError, BuiltinRequirements, BuiltinResultOwnership,
    BuiltinResultType, BuiltinRuntimeFunctions, BuiltinSemantics, BuiltinTargetStrategy,
    BuiltinTargetSupport, BuiltinValidation, LoweredBuiltinValue, NormalizedBuiltinCall,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::{Effects, RuntimeCallTarget, RuntimeFnId, ValueId};
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::PhpType;

builtin! {
    contract: "similar_text",
    check: check,
    lazy_check: true,
    semantics: BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Static(CALL_EFFECTS),
        result_ownership: BuiltinResultOwnership::NonHeap,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirGraph,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::One(RuntimeFnId::SimilarText),
        array_key_input: None,
        argument_lowering: BuiltinArgumentLowering::WriteOnlyMixedOutputs(&[2]),
        callable: BuiltinCallablePolicy::StaticOnly(
            "similar_text() writes a by-reference output into a caller variable",
        ),
        lowering: BuiltinLowering::Eir(lower),
    },
}

/// What a call can do: the count itself is pure, and assigning `$percent` writes the
/// caller's variable, which a reference or a widened slot can place on the heap.
const CALL_EFFECTS: Effects = Effects::from_bits_retain(
    Effects::WRITES_LOCAL.bits() | Effects::WRITES_HEAP.bits() | Effects::ALLOC_HEAP.bits(),
);

/// Returns the expression behind a possibly named argument.
fn argument_value(arg: &Expr) -> &Expr {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => value,
        _ => arg,
    }
}

/// Returns whether an argument binds `$percent`: by name when named, else by position.
fn binds_percent(arg: &Expr, index: usize) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { name, .. } => php_symbol_key(name) == "percent",
        _ => index == 2,
    }
}

/// Infers the two strings and requires a plain variable for the write-only `$percent`,
/// which is left uninferred because it may not exist before the call.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    for (index, arg) in cx.args.iter().enumerate() {
        let value = argument_value(arg);
        if !binds_percent(arg, index) {
            cx.checker.infer_type(value, cx.env)?;
            continue;
        }
        if !matches!(value.kind, ExprKind::Variable(_)) {
            return Err(CompileError::new(
                value.span,
                "similar_text() parameter $percent must be passed a variable",
            ));
        }
    }
    Ok(PhpType::Int)
}

/// Counts the matching bytes and, when `$percent` was passed, assigns the percentage.
///
/// An omitted `$percent` arrives in one of two shapes: positional planning passes no third
/// operand, and named-argument planning materializes the `null` default, which has no home
/// to store into. Neither computes a percentage.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let first = call.operand(0)?;
    let second = call.operand(1)?;
    let count = ctx.emit_runtime_call(
        RuntimeCallTarget::Function(RuntimeFnId::SimilarText),
        vec![first, second],
        PhpType::Int,
        Effects::PURE,
        Some(call.span),
    );
    let Some(target) = call.operands.get(2).copied() else {
        return Ok(count);
    };
    if is_omitted_output_default(ctx, target) {
        return Ok(count);
    }
    let percent = ctx.emit_runtime_call(
        RuntimeCallTarget::Function(RuntimeFnId::SimilarText),
        vec![first, second, count.value],
        PhpType::Float,
        Effects::PURE,
        Some(call.span),
    );
    if !ctx.store_operand_local(target, percent.value, PhpType::Float, Some(call.span)) {
        return Err(BuiltinLoweringError::new(
            "similar_text() parameter $percent must be a variable the lowering can store into",
        ));
    }
    Ok(count)
}

/// Returns whether an output operand is the planned default of an omitted argument: the
/// `null` literal, which lowers to a constant typed `Void`.
fn is_omitted_output_default(ctx: &dyn BuiltinLoweringContext, operand: ValueId) -> bool {
    matches!(ctx.value_php_type(operand), PhpType::Void)
}
