//! Purpose:
//! Names the synthetic helpers behind builtin arguments whose type is only known at run time, and
//! emits calls to them from builtin lowering hooks.
//!
//! Called from:
//! - The `range`, `min`, `max`, `file_put_contents`, `str_replace` and `str_ireplace` homes.
//! - `crate::ir_lower::builtin_helpers`, which owns the bodies.
//!
//! Key details:
//! - A conversion can call `__toString()`, raise a deprecation or throw, so [`effects`] reports
//!   the plain runtime effects only when every argument is known to need none.
//! - Helper parameters are `mixed`, so [`call`] boxes unboxed operands and keeps those boxes
//!   published for the unwinder: a conversion can throw.
//! - A callable wrapper created during codegen cannot request a helper, because the module's
//!   functions are complete by then. [`available`] tells the two apart.

use crate::builtins::semantics::{
    BuiltinEffects, BuiltinLowerFn, BuiltinLoweringContext, BuiltinSemanticInput, BuiltinSemantics,
    EffectsFn, LoweredBuiltinValue,
};
use crate::ir::{Effects, Immediate, Op, RuntimeFnId, ValueId};
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::PhpType;

/// Symbol prefix shared by every helper; the `@` keeps it out of PHP's reach.
pub(crate) const PREFIX: &str = "__eir_builtin@";

/// One synthetic helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuiltinHelper {
    /// Spells a value's type as PHP's argument errors do.
    ValueName,
    /// Converts one `range()` bound to `string|int|float`.
    RangeInput,
    /// Converts `range()`'s step to `int|float`.
    RangeStep,
    /// Reads a converted `range()` bound as a number when it is one.
    RangeBound,
    /// `range()` over bounds and a step of any type.
    Range,
    /// The values of the array `min()` / `max()` require as their lone argument.
    SoleArrayValues,
    /// `max()` over an argument list unpacked at run time.
    MaxOfList,
    /// `min()` over an argument list unpacked at run time.
    MinOfList,
    /// Converts `abs()`'s argument to `int|float`.
    AbsNumber,
    /// A `number_format()` separator, `null` standing for the default one.
    Separator,
    /// The bytes `file_put_contents()` writes for a value.
    FileData,
    /// One string argument of `str_replace()` / `str_ireplace()`.
    ReplaceArgument,
    /// `str_replace()` over arguments of any type.
    StrReplace,
    /// `str_ireplace()` over arguments of any type.
    StrIreplace,
}

impl BuiltinHelper {
    /// Every helper, each after the ones it calls.
    pub(crate) const ALL: [Self; 14] = [
        Self::ValueName, Self::RangeInput, Self::RangeStep, Self::RangeBound, Self::Range,
        Self::SoleArrayValues, Self::MaxOfList, Self::MinOfList, Self::AbsNumber,
        Self::Separator, Self::FileData, Self::ReplaceArgument, Self::StrReplace, Self::StrIreplace,
    ];

    /// Returns the helper's function name.
    pub(crate) fn symbol(self) -> String {
        let suffix = match self {
            Self::ValueName => "value_name",
            Self::RangeInput => "range_input",
            Self::RangeStep => "range_step",
            Self::RangeBound => "range_bound",
            Self::Range => "range",
            Self::SoleArrayValues => "sole_array_values",
            Self::MaxOfList => "max_of_list",
            Self::MinOfList => "min_of_list",
            Self::AbsNumber => "abs_number",
            Self::Separator => "separator",
            Self::FileData => "file_data",
            Self::ReplaceArgument => "replace_argument",
            Self::StrReplace => "str_replace",
            Self::StrIreplace => "str_ireplace",
        };
        format!("{PREFIX}{suffix}")
    }

    /// Returns the helper a builtin's callable wrapper needs, by the builtin's PHP name.
    pub(crate) fn for_callable(name: &str) -> Option<Self> {
        match crate::names::php_symbol_key(name.trim_start_matches('\\')).as_str() {
            "abs" => Some(Self::AbsNumber),
            "range" => Some(Self::Range),
            "number_format" => Some(Self::Separator),
            "file_put_contents" => Some(Self::FileData),
            "str_replace" => Some(Self::StrReplace),
            "str_ireplace" => Some(Self::StrIreplace),
            _ => None,
        }
    }

    /// Returns the helpers this one's body calls by name, each after its own callees.
    pub(crate) fn dependencies(self) -> &'static [Self] {
        match self {
            Self::RangeInput | Self::RangeStep | Self::SoleArrayValues | Self::AbsNumber => &[Self::ValueName],
            Self::Range => &[Self::ValueName, Self::RangeInput, Self::RangeStep, Self::RangeBound],
            Self::StrReplace | Self::StrIreplace => &[Self::ValueName, Self::ReplaceArgument],
            Self::Separator | Self::ReplaceArgument => &[Self::ValueName],
            _ => &[],
        }
    }
}

/// Builds [`crate::builtins::semantics::eir_runtime_semantics`] with argument-dependent effects.
pub(crate) const fn converting_semantics(
    target: RuntimeFnId,
    lower: BuiltinLowerFn,
    effects: EffectsFn,
) -> BuiltinSemantics {
    let mut semantics = crate::builtins::semantics::eir_runtime_semantics(target, lower);
    semantics.effects = BuiltinEffects::Shared(effects);
    semantics
}

/// Returns `target`'s effects, or those of arbitrary PHP code when an argument may need a
/// conversion. `plain` recognizes the types that never do.
///
/// The AST optimizer passes expressions and guesses a variable's type from the parameter, so a
/// non-literal argument is not trusted there. I/O done by user code is monitored where it runs.
pub(crate) fn effects(
    input: &BuiltinSemanticInput<'_>,
    target: RuntimeFnId,
    plain: fn(&PhpType) -> bool,
) -> Effects {
    let known = input.args.iter().all(is_literal) && input.arg_types.iter().all(plain);
    if known {
        return target.effects();
    }
    Effects::from_bits_retain(
        Effects::all().bits() & !Effects::BLOCKING_IO.bits() & !Effects::NETWORK_IO.bits()
            | target.effects().bits(),
    )
}

/// Returns whether an argument's own form fixes its type.
fn is_literal(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => is_literal(value),
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::BoolLiteral(_)
        | ExprKind::StringLiteral(_) | ExprKind::Null | ExprKind::Negate(_) => true,
        _ => false,
    }
}

/// Returns whether a type is a number, or a bool, which PHP reads as one silently.
pub(crate) fn is_number(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False)
}

/// Returns whether a type is a scalar that converts to a string silently.
pub(crate) fn is_plain_scalar(ty: &PhpType) -> bool {
    is_number(ty) || ty.codegen_repr() == PhpType::Str
}

/// Returns whether the body being lowered can call `helper`.
pub(crate) fn available(ctx: &dyn BuiltinLoweringContext, helper: BuiltinHelper) -> bool {
    ctx.accepts_helper(&helper.symbol())
}

/// Converts an operand to an owned string without a helper; a string is returned as it is.
pub(crate) fn plain_string(
    ctx: &mut dyn BuiltinLoweringContext, value: ValueId, owned: &mut Vec<ValueId>, span: Span,
) -> ValueId {
    if ctx.value_php_type(value).codegen_repr() == PhpType::Str {
        return value;
    }
    let text = ctx.emit_value(Op::Cast, vec![value], Some(Immediate::CastTarget(crate::ir::IrType::Str)),
        PhpType::Str, Op::Cast.default_effects(), Some(span)).value;
    owned.push(text);
    text
}

/// Returns whether a value's storage already is the boxed cell a `mixed` parameter takes.
pub(crate) fn is_boxed(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
}

/// Emits a constant `bool` operand.
pub(crate) fn const_bool(ctx: &mut dyn BuiltinLoweringContext, value: bool, span: Span) -> ValueId {
    ctx.emit_value(Op::ConstBool, Vec::new(), Some(Immediate::Bool(value)), PhpType::Bool,
        Op::ConstBool.default_effects(), Some(span)).value
}

/// Emits a constant `int` operand.
pub(crate) fn const_int(ctx: &mut dyn BuiltinLoweringContext, value: i64, span: Span) -> ValueId {
    ctx.emit_value(Op::ConstI64, Vec::new(), Some(Immediate::I64(value)), PhpType::Int,
        Op::ConstI64.default_effects(), Some(span)).value
}

/// Emits a constant `string` operand.
pub(crate) fn const_str(ctx: &mut dyn BuiltinLoweringContext, value: &str, span: Span) -> ValueId {
    let data = ctx.intern_string(value);
    ctx.emit_value(Op::ConstStr, Vec::new(), Some(Immediate::Data(data)), PhpType::Str,
        Op::ConstStr.default_effects(), Some(span)).value
}

/// Calls `helper` with `mixed` arguments followed by operands of the helper's own types.
///
/// Operands that are not boxed yet are boxed for the call. The caller keeps owning `mixed`; the
/// boxes are released here, or by the unwinder when the helper throws.
pub(crate) fn call(
    ctx: &mut dyn BuiltinLoweringContext,
    helper: BuiltinHelper,
    mixed: &[ValueId],
    typed: &[ValueId],
    result: PhpType,
    span: Span,
) -> LoweredBuiltinValue {
    let mut boxes = Vec::new();
    let mut operands = Vec::with_capacity(mixed.len() + typed.len());
    for &value in mixed {
        if is_boxed(&ctx.value_php_type(value)) {
            operands.push(value);
            continue;
        }
        let boxed = ctx.emit_value(Op::MixedBox, vec![value], None, PhpType::Mixed,
            Op::MixedBox.default_effects(), Some(span)).value;
        boxes.push(boxed);
        operands.push(boxed);
    }
    operands.extend_from_slice(typed);
    ctx.emit_user_call_owning(&helper.symbol(), operands, &boxes, result, Some(span))
}
