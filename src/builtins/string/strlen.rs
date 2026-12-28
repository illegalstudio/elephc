//! Purpose:
//! Home of the PHP `strlen` builtin: declaration and backend-neutral EIR semantics.
//!
//! Called from:
//! - The builtin registry, checker, optimizer, and AST-to-EIR builtin lowering path.
//!
//! Key details:
//! - The checker hook accepts `Str`, `Mixed`, `Union`, scalar and Stringable object types (PHP
//!   coerces the argument to a string per standard type-juggling rules); others are rejected.
//! - Dynamic operands use `Cast(Str) -> StrLen -> Release` to retire the detached string copy.

use crate::builtins::semantics::{
    BuiltinCallablePolicy, BuiltinEffects, BuiltinLowering, BuiltinLoweringContext,
    BuiltinResultOwnership, BuiltinResultType, BuiltinRuntimeFunctions, BuiltinSemanticInput,
    BuiltinSemantics, BuiltinRequirements, BuiltinTargetStrategy, BuiltinTargetSupport,
    BuiltinValidation, LoweredBuiltinValue, NormalizedBuiltinCall,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::{Immediate, IrType, Op};
use crate::types::checker::builtins::reject_hooked_array_args_at_string_params;
use crate::types::PhpType;

builtin! {
    contract: "strlen",
    check: check,
    semantics: BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Shared(effects),
        result_ownership: BuiltinResultOwnership::NonHeap,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirGraph,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        array_key_input: None,
        argument_lowering: crate::builtins::semantics::BuiltinArgumentLowering::Standard,
        callable: BuiltinCallablePolicy::Dynamic(
            crate::builtins::semantics::callable_accepts_strlen_source,
        ),
        lowering: BuiltinLowering::Eir(lower),
    },
}

/// Validates the inferred `strlen` argument, consulting the class table for objects.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    reject_hooked_array_args_at_string_params(cx)?;
    let Some(arg) = cx.args.first() else {
        return Err(CompileError::new(cx.span, "strlen() takes exactly 1 argument"));
    };
    let ty = cx.checker.infer_type(arg, cx.env)?;
    // A weakly bound Stringable runs `__toString()`; strict files refuse it as PHP does.
    let stringable = matches!(&ty, PhpType::Object(class) if !cx.checker.strict_types
        && cx.checker.object_type_implements_interface(class, "Stringable"));
    // Accept Str, Mixed, Union, and the coercible scalars — PHP's strlen() coerces its
    // argument to a string per the standard PHP type juggling rules
    // (numbers become their decimal representation, true → "1",
    // false/null → ""). Dynamic inputs first use the ordinary EIR
    // string-cast operation, then the same string-length operation. An unannotated
    // parameter with no call site keeps the checker's `Int` placeholder, and a builtin
    // string parameter is not rewritten by parameter binding, so `Int`/`Float`/`Bool`
    // must be accepted and cast here exactly like `Mixed`.
    if !stringable && !matches!(
        ty,
        PhpType::Str
            | PhpType::Mixed
            | PhpType::Union(_)
            | PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::False
    ) {
        return Err(CompileError::new(
            cx.span,
            "strlen() argument must be string",
        ));
    }
    // The AST optimizer has no types: without the recorded site it takes the call for pure and
    // drops an unused one together with the `__toString()` it runs.
    if stringable || matches!(ty, PhpType::Mixed | PhpType::Union(_)) {
        cx.checker.record_scalar_guard_arg_site(arg.span);
    }
    Ok(PhpType::Int)
}

/// Resolves observable effects for concrete strings versus dynamic string coercion.
fn effects(input: &BuiltinSemanticInput<'_>) -> crate::ir::Effects {
    match input.arg_types.first().map(PhpType::codegen_repr) {
        Some(PhpType::Str) => Op::StrLen.default_effects(),
        // `__toString()` is user code: it can write anything and throw.
        Some(PhpType::Object(_)) => crate::ir::Effects::all(),
        _ => Op::Cast.default_effects() | Op::StrLen.default_effects() | Op::Release.default_effects(),
    }
}

/// Lowers `strlen` to reusable EIR operations with no assembly or ABI knowledge.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, crate::builtins::semantics::BuiltinLoweringError> {
    let value = call.operand(0)?;
    let string = match ctx.value_php_type(value).codegen_repr() {
        PhpType::Str => value,
        PhpType::Mixed
        | PhpType::Union(_)
        | PhpType::Int
        | PhpType::Float
        | PhpType::Bool
        | PhpType::False
        | PhpType::Object(_) => {
            let effects = Op::string_cast_effects(&ctx.value_php_type(value));
            ctx.emit_value(
                Op::Cast,
                vec![value],
                Some(Immediate::CastTarget(IrType::Str)),
                PhpType::Str,
                effects,
                Some(call.span),
            )
            .value
        }
        other => {
            return Err(crate::builtins::semantics::BuiltinLoweringError::new(
                format!("strlen cannot lower checked operand type {:?}", other),
            ));
        }
    };
    let length = ctx.emit_value(
        Op::StrLen,
        vec![string],
        None,
        call.result_type.clone(),
        Op::StrLen.default_effects(),
        Some(call.span),
    );
    if string != value {
        // Mixed string coercion detaches an owned copy. Retire only that copy;
        // the caller still owns the original operand and any aliases of it.
        ctx.emit_void(
            Op::Release,
            vec![string],
            None,
            Op::Release.default_effects(),
            Some(call.span),
        );
    }
    Ok(length)
}
