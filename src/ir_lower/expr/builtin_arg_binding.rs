//! Purpose:
//! Binds a builtin call's scalar arguments by PHP's internal-function parameter rules: a refused
//! value throws `f(): Argument #N ($name) must be of type T, U given`, and `null` binds as
//! `0`/`""`/`false` after PHP's deprecation in coercive mode.
//!
//! Called from:
//! - `array_builtin_args::lower_builtin_call_args`, around the builtin's own argument strategy.
//! - `call_arg_coercion` and `builtin_special_args`, which leave an argument unconverted while
//!   [`keeps_raw`] says its check is still to come.
//!
//! Key details:
//! - PHP evaluates every argument, then binds the parameters left to right, and the first refused
//!   one throws. Converting an argument while it is evaluated would hide its original type and
//!   run a `__toString()` too early, so a checked argument stays raw until all are evaluated.
//! - A positional or named argument is checked only when the checker recorded it, so a value the
//!   checker proved well typed costs nothing even when its storage is boxed. Unpacked elements
//!   and calls through a callable value have no record and are decided from the value's type.
//! - An `int` parameter in a `strict_types=1` file takes a float with an integral value unless the
//!   argument is a `float` in PHP too: elephc stores the `int` results of `/` and `**` as floats,
//!   and a valid call must never be refused.
//! - Every owned operand is rooted before the first check: a check can throw, and in coercive
//!   mode it can run a user error handler or a `__toString()`. That code can also replace the
//!   place a borrowed operand was read from, so borrowed operands are pinned as well.

use super::*;
use crate::types::builtin_param_binding::{bound_scalar_param, refused_type_name, scalar_binding_needed};

/// The scalar parameters of the builtin call whose arguments are being lowered.
#[derive(Clone)]
pub(crate) struct BuiltinArgBinding {
    /// The expression depth of the call: nested calls inside an argument bind their own.
    depth: usize,
    /// Per parameter, the scalar PHP binds it to, or `None` when it is not checked.
    params: Vec<Option<PhpType>>,
    /// Per parameter, whether a strict `int` refuses even an integral float: the argument is a
    /// `float` in PHP too (see [`is_php_float`]), or the builtin refuses every float.
    php_floats: Vec<bool>,
    /// The call has one argument, so no later one can change what the check reads.
    lone: bool,
}

/// Starts binding the arguments of a call to builtin `canonical`, returning the enclosing call's
/// binding for [`finish`].
pub(super) fn begin(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Option<BuiltinArgBinding> {
    let unrecorded = std::mem::take(&mut ctx.scalar_guards_unrecorded);
    // A notice raised for an earlier call must not silence this one's.
    ctx.builtin_deprecation_raised = None;
    let binding = plan(ctx, canonical, sig, args, unrecorded);
    std::mem::replace(&mut ctx.builtin_arg_binding, binding)
}

/// Decides which parameters of the call are checked, or `None` when none is.
fn plan(
    ctx: &LoweringContext<'_, '_>,
    canonical: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    unrecorded: bool,
) -> Option<BuiltinArgBinding> {
    if crate::strict_php::is_internal_source() || is_fused_length(canonical, args) {
        return None;
    }
    let sig = sig?;
    let def = crate::builtins::registry::lookup(canonical)?;
    let from_values = unrecorded
        || args.iter().any(|arg| is_spread_arg(arg) && arg.span.is_from_source());
    // Nodes the compiler built share `Span::dummy()`, so a record under it names none of them.
    let recorded = |arg: &Expr| {
        (arg.span.is_from_source() && ctx.scalar_guard_arg_sites.contains(&arg.span))
            || ctx.pipe_guard_arg_span == Some(arg.span)
    };
    let mut php_floats = Vec::new();
    let params = (0..crate::types::call_args::regular_param_count(sig))
        .map(|index| {
            php_floats.push(false);
            let declared = bound_scalar_param(def, index)?;
            let named = args.iter().find_map(|arg| match &arg.kind {
                ExprKind::NamedArg { name, value } if *name == sig.params[index].0 => {
                    Some(value.as_ref())
                }
                _ => None,
            });
            let positional = args.get(index)
                .filter(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. }));
            php_floats[index] = REFUSES_EVERY_FLOAT.contains(&canonical)
                || named.or(positional).is_some_and(is_php_float);
            let checked = from_values || named.or(positional).is_some_and(recorded);
            checked.then_some(declared)
        })
        .collect::<Vec<_>>();
    params.iter().any(Option::is_some)
        .then_some(BuiltinArgBinding {
            depth: ctx.expression_depth,
            params,
            php_floats,
            lone: args.len() == 1 && !is_spread_arg(&args[0]),
        })
}

/// Builtins whose own lowering already refuses every float in a `strict_types=1` file
/// (`emit_builtin_int_argument`); the shared check must not accept more than it does.
const REFUSES_EVERY_FLOAT: &[&str] = &[
    "assert_options", "getrusage", "parse_ini_file", "parse_ini_string", "set_time_limit", "time_nanosleep",
];

/// Whether PHP is certain to hold a `float` for `arg`: a float literal, or a call to a builtin
/// PHP declares `: float`.
///
/// Any other float may be the `int` PHP computes for an exact `/`, `**` or `pow()`: elephc types
/// and tags those results as floats, and they keep the tag through variables, arrays and `mixed`.
fn is_php_float(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::FloatLiteral(_) => true,
        ExprKind::Negate(inner) => is_php_float(inner),
        ExprKind::FunctionCall { name, .. } => {
            crate::builtins::registry::lookup(name.as_str().trim_start_matches('\\')).is_some_and(|def| {
                def.name != "pow"
                    && !def.spec.extension
                    && matches!(def.spec.returns, crate::builtins::spec::TypeSpec::Float)
            })
        }
        _ => false,
    }
}

/// Whether this is a coercive `strlen(mb_ereg_replace(...))`, which `strstr_len_sink` turns into
/// one length-only call. A check between the two calls would hide the pair from that pass, so
/// the `null` an invalid subject yields keeps binding as `""` without the deprecation here.
fn is_fused_length(canonical: &str, args: &[Expr]) -> bool {
    canonical == "strlen"
        && !crate::source::current_strict_types()
        && matches!(args, [Expr { kind: ExprKind::FunctionCall { name, .. }, .. }]
            if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("mb_ereg_replace"))
}

/// Returns the scalar the current builtin call still has to bind operand `index` to, or `None`
/// when its value needs no check.
fn pending_param(
    ctx: &LoweringContext<'_, '_>,
    index: usize,
    value: crate::ir::ValueId,
) -> Option<PhpType> {
    let binding = ctx.builtin_arg_binding.as_ref()?;
    if binding.depth != ctx.expression_depth {
        return None;
    }
    let declared = binding.params.get(index)?.as_ref()?;
    let actual = if is_integer_arithmetic(ctx, value) {
        PhpType::Int
    } else {
        ctx.builder.value_php_type(value)
    };
    scalar_binding_needed(declared, &actual, crate::source::current_strict_types())
        .then(|| declared.clone())
}

/// Whether `value` is the result of checked integer arithmetic, possibly behind the ownership
/// wrapper an argument adds.
///
/// It is boxed as `mixed` only because an overflow yields a `float`; it binds as an `int`, as the
/// checker decides for the same expression. This also covers a loop counter, whose type the
/// checker widens to `mixed`, and keeps `sqrt($i + 1)` visible to the loop reducers.
fn is_integer_arithmetic(ctx: &LoweringContext<'_, '_>, mut value: crate::ir::ValueId) -> bool {
    while let Some(inst) = ctx.builder.value_defining_instruction(value) {
        match inst.op {
            Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul => return true,
            Op::Acquire | Op::Borrow | Op::Move => match inst.operands.first() {
                Some(source) => value = *source,
                None => return false,
            },
            _ => return false,
        }
    }
    false
}

/// Whether argument lowering must leave operand `index` unconverted because [`finish`] checks it
/// once every argument was evaluated.
pub(super) fn keeps_raw(
    ctx: &LoweringContext<'_, '_>,
    index: usize,
    value: crate::ir::ValueId,
) -> bool {
    pending_param(ctx, index, value).is_some()
}

/// Returns an evaluated argument that must stay unconverted until [`finish`], or `None` when it
/// converts now.
///
/// The value is pinned, because a later argument can overwrite the place it was read from. A
/// lone `int` or `float` argument has no later one, and its check yields the scalar in one step.
pub(super) fn hold_raw(
    ctx: &mut LoweringContext<'_, '_>,
    index: usize,
    value: LoweredValue,
    span: Span,
) -> Option<LoweredValue> {
    let declared = pending_param(ctx, index, value.value)?;
    let lone = ctx.builtin_arg_binding.as_ref().is_some_and(|binding| binding.lone);
    if lone && matches!(declared, PhpType::Int | PhpType::Float) {
        return Some(value);
    }
    Some(pin_borrowed_call_argument(ctx, value, span))
}

/// Whether binding the current call's arguments can run user code: in coercive mode a deprecation
/// enters the error handler and a `Stringable` converts through `__toString()`. That code can
/// free a value the call borrows from a property, an element or a shared variable.
pub(super) fn may_run_user_code(ctx: &LoweringContext<'_, '_>) -> bool {
    ctx.builtin_arg_binding.is_some() && !crate::source::current_strict_types()
}

/// Binds the evaluated operands in parameter order and restores the enclosing call's binding.
pub(super) fn finish(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: Option<&FunctionSig>,
    mut operands: Vec<crate::ir::ValueId>,
    span: Span,
    previous: Option<BuiltinArgBinding>,
) -> Vec<crate::ir::ValueId> {
    let pending = operands.iter().enumerate()
        .map(|(index, value)| pending_param(ctx, index, *value))
        .collect::<Vec<_>>();
    let runs_user_code = may_run_user_code(ctx);
    let php_floats = std::mem::replace(&mut ctx.builtin_arg_binding, previous)
        .map_or_else(Vec::new, |binding| binding.php_floats);
    let (Some(sig), Some(last)) = (sig, pending.iter().rposition(Option::is_some)) else {
        return operands;
    };
    let def = crate::builtins::registry::lookup(canonical);
    let deprecated = def.filter(|def| function_calls::builtin_is_deprecated(def));
    for (index, operand) in operands.iter_mut().enumerate() {
        if !sig.ref_params.get(index).copied().unwrap_or(false) {
            let lowered = lowered_value_from_id(ctx, *operand);
            // A checked box never reaches the callee, so its slot can own it outright.
            *operand = if pending[index].is_some() {
                call_operand_owners::move_evaluated_call_argument_into_root(ctx, lowered, span).value
            } else if runs_user_code || deprecated.is_some() {
                pin_borrowed_call_argument(ctx, lowered, span).value
            } else {
                root_evaluated_call_argument(ctx, lowered, span).value
            };
        }
    }
    // PHP reports a deprecated function before it reads the arguments, so before any refusal.
    if let Some(def) = deprecated {
        function_calls::emit_registry_builtin_deprecation(ctx, def, span);
        ctx.builtin_deprecation_raised = Some(def.name);
    }
    let name = def.map_or(canonical, |def| def.name);
    for (index, declared) in pending.into_iter().enumerate() {
        let Some(declared) = declared else { continue };
        let bound = bind_operand(
            ctx, name, &sig.params[index].0, index, operands[index], &declared, !php_floats[index], span,
        );
        // A converted string must survive the checks still to run; after the last one the call
        // owns it like any other operand.
        operands[index] = if index < last {
            root_evaluated_call_argument(ctx, bound, span).value
        } else {
            bound.value
        };
    }
    operands
}

/// Checks one operand against its parameter type and returns the value PHP binds.
/// `integral_float_binds` is the option of [`ScalarGuardEmit`].
#[allow(clippy::too_many_arguments)]
fn bind_operand(
    ctx: &mut LoweringContext<'_, '_>,
    function: &str,
    param: &str,
    index: usize,
    operand: crate::ir::ValueId,
    declared: &PhpType,
    integral_float_binds: bool,
    span: Span,
) -> LoweredValue {
    let value = lowered_value_from_id(ctx, operand);
    // The check reads a boxed cell, which also names a statically typed value's PHP type.
    let value = if matches!(value.ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)) {
        value
    } else {
        let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span));
        call_operand_owners::move_evaluated_call_argument_into_root(ctx, boxed, span)
    };
    // The guard's cold path releases an owned operand only when it refuses it. A deprecation
    // handler that throws relies on the call's argument scope having published every owner.
    debug_assert!(!ctx.value_is_owning_temporary(value), "{function}() binds an unpublished owner");
    let position = index + 1;
    let ty = crate::types::diagnostic_names::php_type_name(declared);
    let refused = refused_type_name(function, index, declared);
    let prefix = format!("{function}(): Argument #{position} (${param}) must be of type {refused}, ");
    // The field after the suffix selects the internal-function rule for `null`.
    let suffix = format!(
        " given\u{1f}{function}(): Passing null to parameter #{position} (${param}) of type {ty} is deprecated"
    );
    let converted = emit_scalar_guard(ctx, value, declared, &prefix, &suffix, span, ScalarGuardEmit {
        release_on_refusal: true,
        also_release: Vec::new(),
        diagnostic_span: span,
        complete: false,
        dispatch_receiver: None,
        integral_float_binds,
    });
    match converted {
        Some(converted) => converted,
        None if *declared == PhpType::Bool => lower_truthy_bool(ctx, value, Some(span)),
        None => coerce_to_string_at_span(ctx, value, Some(span)),
    }
}
