//! Purpose:
//! Home of the PHP `phpcredits` builtin: its declaration and backend-neutral EIR lowering.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The credits are static text (`crate::phpcredits_text`), printed in the PHP CLI's text
//!   form, also under `--web`, as `phpinfo()` is.
//! - Flags known at compile time print one string holding the selected sections. Flags known
//!   only at run time print the heading, then every section through the Core operation
//!   `EchoIfFlagSet`, which writes it when the flags select its bit.
//! - A run-time value that is not an `int` (a boxed `mixed`) is converted as `intval()` does,
//!   like the other compiled builtins with an `int` parameter; PHP's `TypeError` for a
//!   non-numeric value is the general gap of issue #2796.

use crate::builtins::semantics::{
    BuiltinCallablePolicy, BuiltinEffects, BuiltinLowering, BuiltinLoweringContext,
    BuiltinLoweringError, BuiltinRequirements, BuiltinResultOwnership, BuiltinResultType,
    BuiltinRuntimeFunctions, BuiltinSemantics, BuiltinTargetStrategy, BuiltinTargetSupport,
    BuiltinValidation, LoweredBuiltinValue, NormalizedBuiltinCall,
};
use crate::ir::{CoreBuiltinOp, Immediate, IrType, Op};
use crate::types::PhpType;

/// php-src's `PHP_CREDITS_ALL`, the default flags.
const CREDITS_ALL: i64 = 4_294_967_295;

builtin! {
    contract: "phpcredits",
    semantics: BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        // An output handler can throw while the text is written.
        effects: BuiltinEffects::Static(crate::ir::Effects::OUTPUT.union(crate::ir::Effects::MAY_THROW)),
        result_ownership: BuiltinResultOwnership::NonHeap,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirGraph,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        argument_lowering: crate::builtins::semantics::BuiltinArgumentLowering::Standard,
        array_key_input: None,
        callable: BuiltinCallablePolicy::StaticOnly("phpcredits() accepts no callback"),
        lowering: BuiltinLowering::Eir(lower),
    },
}

/// Prints the sections the flags select and returns PHP's `true`.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let flags = call.operands.first().copied();
    let constant = match flags {
        None => Some(CREDITS_ALL),
        Some(value) => ctx.constant_i64(value),
    };
    match (flags, constant) {
        (_, Some(selected)) => {
            emit_echo(ctx, &crate::phpcredits_text::render_flags(selected), call);
        }
        (Some(flags), None) => {
            let flags = int_flags(ctx, flags, call);
            emit_echo(ctx, crate::phpcredits_text::HEADER, call);
            let operation = CoreBuiltinOp::EchoIfFlagSet;
            for (bit, text) in crate::phpcredits_text::sections() {
                let mask = ctx.emit_value(
                    Op::ConstI64,
                    Vec::new(),
                    Some(Immediate::I64(bit)),
                    PhpType::Int,
                    Op::ConstI64.default_effects(),
                    Some(call.span),
                );
                let text = emit_const_str(ctx, &text, call);
                ctx.emit_void(
                    Op::CoreBuiltin,
                    vec![flags, mask.value, text],
                    Some(Immediate::I64(operation.as_i64())),
                    operation.effects(),
                    Some(call.span),
                );
            }
        }
        (None, None) => unreachable!("omitted flags take the constant default"),
    }
    Ok(ctx.emit_value(
        Op::ConstBool,
        Vec::new(),
        Some(Immediate::Bool(true)),
        PhpType::Bool,
        Op::ConstBool.default_effects(),
        Some(call.span),
    ))
}

/// Returns the flags as a native `int`, converting any other representation as `intval()` does.
fn int_flags(
    ctx: &mut dyn BuiltinLoweringContext,
    flags: crate::ir::ValueId,
    call: &NormalizedBuiltinCall<'_>,
) -> crate::ir::ValueId {
    if ctx.value_php_type(flags).codegen_repr() == PhpType::Int {
        return flags;
    }
    ctx.emit_value(
        Op::Cast,
        vec![flags],
        Some(Immediate::CastTarget(IrType::I64)),
        PhpType::Int,
        Op::Cast.default_effects(),
        Some(call.span),
    )
    .value
}

/// Emits a string constant and returns its value.
fn emit_const_str(
    ctx: &mut dyn BuiltinLoweringContext,
    text: &str,
    call: &NormalizedBuiltinCall<'_>,
) -> crate::ir::ValueId {
    let data = ctx.intern_string(text);
    ctx.emit_value(
        Op::ConstStr,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Str,
        Op::ConstStr.default_effects(),
        Some(call.span),
    )
    .value
}

/// Writes a constant string to the output.
fn emit_echo(ctx: &mut dyn BuiltinLoweringContext, text: &str, call: &NormalizedBuiltinCall<'_>) {
    let value = emit_const_str(ctx, text, call);
    ctx.emit_void(
        Op::EchoValue,
        vec![value],
        None,
        Op::EchoValue.default_effects(),
        Some(call.span),
    );
}
