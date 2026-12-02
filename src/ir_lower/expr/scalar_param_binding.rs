//! Purpose:
//! Binds a runtime-typed (`mixed` or union) argument to a declared nullable scalar or scalar
//! union parameter (`?string`, `?int`, `string|int|null`, `int|float`) with PHP's by-value
//! parameter rules, as one `Op::ScalarParamBind`.
//!
//! Called from:
//! - `scalar_param_guards::guard_scalar_param`, for every user call path that checks declared
//!   scalar parameters (positional, named, spread; functions, methods, constructors, closures).
//! - Any other binding site that knows the callee's declared parameter, through
//!   [`bind_scalar_union_param`] and a [`ParamBindingSite`].
//!
//! Key details:
//! - Coercive mode converts the value to the member PHP selects (exact member first, then
//!   `int`, `float`, `string`, `bool`; a numeric string by its spelling for `int|float`; a
//!   `Stringable` object through `__toString()`), with the int precision deprecation.
//!   `strict_types=1` keeps exact members and widens only `int` to a `float` member.
//! - A refused value throws PHP's `TypeError` naming the callee, argument, parameter and the
//!   value's runtime type. Codegen shares the typed-property tag plan (`param_binding.rs`).
//! - The result is an owned box; a `?int` declaration stored inline as a tagged scalar gets
//!   that representation instead. An owned temporary operand is released after the binding.

use super::*;

/// Where a parameter binding happens, for the `TypeError` PHP raises when it refuses a value.
#[allow(dead_code)] // Built by binding sites outside call argument lowering.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ParamBindingSite<'a> {
    /// The callee as PHP names it in the message: `f`, `C::m`, `C::__construct`.
    pub(crate) callee: &'a str,
    /// The 1-based argument position PHP reports (`Argument #N`).
    pub(crate) argument: usize,
    /// The declared parameter name, without `$`.
    pub(crate) param_name: &'a str,
    /// The line PHP's "called in F on line L" names: where the call starts.
    pub(crate) call_line: usize,
}

/// Returns whether `declared` is a scalar union this binding implements: two or more members,
/// all of them `int`, `float`, `string`, `bool`, `false` or `null` (`?T` is `T|null`).
pub(crate) fn scalar_union_param_declaration(declared: &PhpType) -> bool {
    matches!(declared, PhpType::Union(members) if members.len() > 1
        && members.iter().all(|member| member_letter(member).is_some()))
}

/// Binds a boxed `mixed`/union `value` to a parameter declared `declared` (see
/// [`scalar_union_param_declaration`]) and returns the value the callee receives, in the
/// parameter's storage. Throws PHP's `TypeError` for a refused value, using `site` for the text.
///
/// Returns `value` unchanged when `declared` is not such a union or `value` is not boxed.
#[allow(dead_code)] // The entry point for binding sites outside call argument lowering.
pub(crate) fn bind_scalar_union_param(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    declared: &PhpType,
    site: &ParamBindingSite<'_>,
    span: Span,
) -> LoweredValue {
    if !scalar_union_param_declaration(declared)
        || !matches!(value.ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union))
    {
        return value;
    }
    let prefix = format!(
        "{}(): Argument #{} (${}) must be of type {}, ",
        site.callee, site.argument, site.param_name,
        crate::types::diagnostic_names::php_type_name(declared),
    );
    let suffix = format!(
        " given, called in {} on line {}",
        ctx.source_path().unwrap_or("unknown"), site.call_line,
    );
    emit_scalar_union_bind(ctx, value, declared, &prefix, &suffix, span, span)
}

/// Emits the binding with a prepared message: `prefix` + the value's PHP type name + `suffix`.
///
/// `diagnostic_span` is where the int precision deprecation is reported (PHP names the
/// parameter's declaration); `span` positions the operand release.
pub(super) fn emit_scalar_union_bind(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    declared: &PhpType,
    prefix: &str,
    suffix: &str,
    span: Span,
    diagnostic_span: Span,
) -> LoweredValue {
    let PhpType::Union(members) = declared else {
        return value;
    };
    let Some(letters) = members.iter().map(member_letter).collect::<Option<String>>() else {
        return value;
    };
    let mode = if crate::source::current_strict_types() { 's' } else { 'w' };
    let data = ctx.intern_string(&format!("{mode}\u{1f}{letters}\u{1f}{prefix}\u{1f}{suffix}"));
    let bound = ctx.emit_owned_value(
        Op::ScalarParamBind,
        vec![value.value],
        Some(Immediate::Data(data)),
        PhpType::Mixed,
        Op::ScalarParamBind.default_effects(),
        Some(diagnostic_span),
    );
    // The bound box replaces the operand. An owned temporary operand has no reader left; its
    // explicit release also keeps codegen from adopting it as the binding's own owner.
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
    if declared.codegen_repr() != PhpType::TaggedScalar {
        return bound;
    }
    // `?int` is stored inline as a payload/tag pair: unbox the accepted int or null into it.
    let tagged = ctx.emit_value(
        Op::RuntimeCall,
        vec![bound.value],
        None,
        PhpType::TaggedScalar,
        effects_lookup::runtime_effects(),
        Some(span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, bound, Some(span));
    tagged
}

/// The immediate's letter for one declared member, or `None` for a non-scalar member.
fn member_letter(member: &PhpType) -> Option<char> {
    Some(match member {
        PhpType::Int => 'i',
        PhpType::Float => 'f',
        PhpType::Str => 's',
        PhpType::Bool => 'b',
        PhpType::False => 'F',
        PhpType::Void => 'n',
        _ => return None,
    })
}
