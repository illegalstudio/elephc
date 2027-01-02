//! Purpose:
//! Home of the PHP `is_callable` builtin: its declaration, checker hook and EIR lowering.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `is_callable($value)` is one runtime function; a passed `$syntax_only` is its second
//!   operand, left out when it is the constant `false` so the call keeps its compile-time
//!   answers.
//! - `$callable_name` is a write-only by-reference output (the `similar_text()` model):
//!   `lazy_check` leaves the variable uninferred, the checker types it `string` after the call
//!   (`effects::scalar_output_type`), and the lowering assigns the text of `IsCallableName`
//!   through `store_operand_local`. Both answers are read before the store, because the
//!   variable can be `$value` itself.
//! - A property or array element is rejected at check time: PHP accepts them, but the lowering
//!   has no way to write back into one.
//! - A runtime-selected call (`array_filter($x, 'is_callable')`) takes `$value` and
//!   `$syntax_only` only.

use crate::builtins::semantics::{
    eir_runtime_semantics, BuiltinArgumentLowering, BuiltinEffects, BuiltinLoweringContext,
    BuiltinLoweringError, BuiltinSemantics, LoweredBuiltinValue, NormalizedBuiltinCall,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::{Effects, Op, RuntimeCallTarget, RuntimeFnId, ValueId};
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::PhpType;

builtin! {
    contract: "is_callable",
    check: check,
    lazy_check: true,
    semantics: semantics(),
}

/// What a call can do beyond the lookup: assigning `$callable_name` writes the caller's
/// variable, which a reference or a widened slot can place on the heap.
const CALL_EFFECTS: Effects = Effects::from_bits_retain(
    RuntimeFnId::IsCallable.effects().bits()
        | Effects::WRITES_LOCAL.bits()
        | Effects::WRITES_HEAP.bits()
        | Effects::ALLOC_HEAP.bits(),
);

/// Builds the descriptor: the runtime function's own policies, with the output lowered here.
const fn semantics() -> BuiltinSemantics {
    let mut semantics = eir_runtime_semantics(RuntimeFnId::IsCallable, lower);
    semantics.effects = BuiltinEffects::Static(CALL_EFFECTS);
    semantics.argument_lowering = BuiltinArgumentLowering::WriteOnlyMixedOutputs(&[2]);
    semantics
}

/// Returns the expression behind a possibly named argument.
fn argument_value(arg: &Expr) -> &Expr {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => value,
        _ => arg,
    }
}

/// Returns whether an argument binds `$callable_name`: by name when named, else by position.
fn binds_callable_name(arg: &Expr, index: usize) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { name, .. } => php_symbol_key(name) == "callable_name",
        _ => index == 2,
    }
}

/// Infers the value and the flag, and requires a plain variable for the write-only
/// `$callable_name`, which is left uninferred because it may not exist before the call.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    for (index, arg) in cx.args.iter().enumerate() {
        let value = argument_value(arg);
        if !binds_callable_name(arg, index) {
            cx.checker.infer_type(value, cx.env)?;
            continue;
        }
        if !matches!(value.kind, ExprKind::Variable(_)) {
            return Err(CompileError::new(
                value.span,
                "is_callable() parameter $callable_name must be passed a variable",
            ));
        }
    }
    Ok(PhpType::Bool)
}

/// Checks the value and, when `$callable_name` was passed, assigns its name.
///
/// An omitted `$callable_name` arrives in one of two shapes: positional planning passes no
/// third operand, and named-argument planning materializes the `null` default, which has no
/// home to store into. Neither computes a name.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let span = Some(call.span);
    let value = call.operand(0)?;
    let target = call
        .operands
        .get(2)
        .copied()
        .filter(|target| !matches!(ctx.value_php_type(*target), PhpType::Void));
    let name = target.map(|_| lower_name(ctx, call, value));
    let mut operands = vec![value];
    if let Some(syntax_only) = call.operands.get(1).copied() {
        if ctx.constant_i64(syntax_only) != Some(0) {
            operands.push(syntax_only);
        }
    }
    let callable = ctx.emit_runtime_call(
        RuntimeCallTarget::Function(RuntimeFnId::IsCallable),
        operands,
        PhpType::Bool,
        RuntimeFnId::IsCallable.effects(),
        span,
    );
    if let (Some(target), Some(name)) = (target, name) {
        if !ctx.store_operand_local(target, name.value, PhpType::Str, span) {
            return Err(BuiltinLoweringError::new(
                "is_callable() parameter $callable_name must be a variable the lowering can store into",
            ));
        }
    }
    Ok(callable)
}

/// Emits the callable name of a value, boxing it for the runtime when it is not boxed yet.
fn lower_name(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    value: ValueId,
) -> LoweredBuiltinValue {
    let span = Some(call.span);
    let boxed = (!matches!(
        ctx.value_php_type(value).codegen_repr(),
        PhpType::Mixed | PhpType::Union(_) | PhpType::DeclaredCallable
    ))
    .then(|| {
        ctx.emit_value(
            Op::MixedBox,
            vec![value],
            None,
            PhpType::Mixed,
            Op::MixedBox.default_effects(),
            span,
        )
        .value
    });
    let name = ctx.emit_runtime_call(
        RuntimeCallTarget::Function(RuntimeFnId::IsCallableName),
        vec![boxed.unwrap_or(value)],
        PhpType::Str,
        RuntimeFnId::IsCallableName.effects(),
        span,
    );
    if let Some(boxed) = boxed {
        ctx.emit_void(Op::Release, vec![boxed], None, Op::Release.default_effects(), span);
    }
    name
}
