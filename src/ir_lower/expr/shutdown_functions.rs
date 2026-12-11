//! Purpose:
//! Lowers direct `register_shutdown_function()` calls into a typed Core EIR operation that
//! queues a callable descriptor and its argument container, and shares that lowering with the
//! tick functions.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls` before generic builtin lowering.
//! - `crate::ir_lower::expr::tick_functions`, for `register_tick_function()` and
//!   `unregister_tick_function()`.
//!
//! Key details:
//! - The callback is evaluated first and rooted while the extra arguments are evaluated, because
//!   those expressions can throw. The arguments become the same container `call_user_func()`
//!   builds, so named arguments and spreads after the callback reach the callback when it runs.
//! - The callback is validated and normalized into a descriptor after its arguments, as php-src
//!   checks it only once the call's arguments are evaluated. A value `is_callable()` rejects in
//!   the registering scope raises php-src's `TypeError`, with the reason php-src gives.
//! - php-src forwards only positional extra arguments. A written-out named one is rejected by the
//!   checker like any unknown builtin parameter; one a string-keyed spread supplies raises
//!   php-src's `ArgumentCountError` here.
//! - The backend takes its own owners of the descriptor and a boxed copy of the container; the
//!   EIR temporaries are released right after the operation.

use super::*;

/// A builtin that registers a callable descriptor with its argument container for later calls.
pub(super) struct CallbackRegistration {
    /// The PHP function name, as php-src's diagnostics spell it.
    pub(super) function: &'static str,
    /// The Core operation that takes the descriptor and the container.
    pub(super) operation: crate::ir::CoreBuiltinOp,
    /// The PHP result type of the call.
    pub(super) result: PhpType,
    /// php-src's `ArgumentCountError` for a string key in the spread arguments, which depends on
    /// how the function parses its parameters.
    pub(super) named_argument_error: &'static str,
}

/// `register_shutdown_function()`: queues the callback for the end of the script.
const SHUTDOWN_REGISTRATION: CallbackRegistration = CallbackRegistration {
    function: "register_shutdown_function",
    operation: crate::ir::CoreBuiltinOp::RegisterShutdownFunction,
    result: PhpType::Void,
    // Fast ZPP's `Z_PARAM_VARIADIC` rejects collected named arguments.
    named_argument_error: "Internal function register_shutdown_function() does not accept named variadic arguments",
};

/// The callback of a direct call, rooted for validation and normalization.
pub(super) struct StagedCallback {
    /// The rooted closure value, when the callback already is a descriptor.
    callback: Option<LoweredValue>,
    /// The owner slot to retire once the call no longer needs the callback.
    owner: Option<crate::ir::LocalSlotId>,
    /// The hidden local holding any other callback value, as a PHP variable.
    staged: Option<String>,
}

/// Lowers `register_shutdown_function($callback, ...$args)` when the callback is a positional or
/// `callback:` named argument. A callback taken from a spread declines, and builtin lowering
/// reports it.
pub(super) fn lower_register_shutdown_function(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != SHUTDOWN_REGISTRATION.function {
        return None;
    }
    lower_callback_registration(ctx, &SHUTDOWN_REGISTRATION, args, expr)
}

/// Returns the callback expression of a direct call: the first positional argument or the
/// `callback:` named one. A spread or another named argument declines.
pub(super) fn direct_callback_expr(args: &[Expr]) -> Option<&Expr> {
    match &args.first()?.kind {
        ExprKind::Spread(_) => None,
        ExprKind::NamedArg { name, value } if php_symbol_key(name) == "callback" => {
            Some(value.as_ref())
        }
        ExprKind::NamedArg { .. } => None,
        _ => Some(&args[0]),
    }
}

/// Evaluates a callback and roots it while the rest of the call is evaluated.
///
/// A closure is already a descriptor. Any other value is boxed into an owned hidden local,
/// which the validity check reads as a PHP variable and the normalization reads back.
pub(super) fn stage_callback(
    ctx: &mut LoweringContext<'_, '_>,
    callback_expr: &Expr,
    span: Span,
) -> StagedCallback {
    let callback = lower_expr(ctx, callback_expr);
    if ctx.builder.value_php_type(callback.value).codegen_repr() == PhpType::Callable {
        let (callback, owner) = root_owned_call_operand(ctx, callback, span);
        StagedCallback { callback: Some(callback), owner, staged: None }
    } else {
        let name = ctx.declare_hidden_temp(PhpType::Mixed);
        super::merge_temps::store_value_into_temp(ctx, &name, PhpType::Mixed, callback, span);
        let slot = ctx.local_slots[&name];
        register_owned_call_operand(ctx, slot, span);
        StagedCallback { callback: None, owner: Some(slot), staged: Some(name) }
    }
}

/// Validates a staged callback in the calling scope and normalizes it into an owned descriptor.
/// A value `is_callable()` rejects raises php-src's `TypeError` for `function`.
pub(super) fn normalize_staged_callback(
    ctx: &mut LoweringContext<'_, '_>,
    staged: &StagedCallback,
    function: &str,
    span: Span,
) -> LoweredValue {
    let normalizable = match (&staged.staged, staged.callback) {
        (Some(name), _) => {
            require_valid_callback(ctx, name, function, span);
            ctx.load_local(name, Some(span))
        }
        (None, Some(callback)) => callback,
        (None, None) => unreachable!("an unstaged callback is a rooted closure"),
    };
    ctx.emit_owned_value(
        Op::NormalizeCallable,
        vec![normalizable.value],
        None,
        PhpType::Callable,
        Op::NormalizeCallable.default_effects(),
        Some(span),
    )
}

/// Retires the owner slot that rooted a staged callback.
pub(super) fn retire_staged_callback(
    ctx: &mut LoweringContext<'_, '_>,
    staged: StagedCallback,
    span: Span,
) {
    if let Some(slot) = staged.owner {
        retire_owned_call_operand(ctx, slot, span);
    }
}

/// Lowers a direct call of a callback-registration builtin into its Core operation.
pub(super) fn lower_callback_registration(
    ctx: &mut LoweringContext<'_, '_>,
    registration: &CallbackRegistration,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let callback_expr = direct_callback_expr(args)?;
    let span = expr.span;
    let signature = callable_descriptor_signature_for_expr(ctx, callback_expr);
    let staged = stage_callback(ctx, callback_expr, span);
    let extra = &args[1..];
    let container = lower_descriptor_invoker_arg_container_for_call_user_func(
        ctx,
        extra,
        signature.as_ref(),
        false,
        span,
    );
    let (container, container_owner) = root_owned_call_operand(ctx, container, span);
    if descriptor_args_need_runtime_unpack_keys(extra) {
        // The spread binds integer keys positionally, so only a string key breaks the list.
        let positional = ctx.emit_value(
            Op::RuntimeCall,
            vec![container.value],
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(
                crate::ir::RuntimeFnId::ArrayIsList,
            ))),
            PhpType::Bool,
            crate::ir_lower::effects_lookup::runtime_effects(),
            Some(span),
        );
        super::array_push_spread::require(
            ctx,
            positional,
            "ArgumentCountError",
            registration.named_argument_error,
            true,
            span,
        );
    }
    let descriptor = normalize_staged_callback(ctx, &staged, registration.function, span);
    let operation = registration.operation;
    let result = ctx.emit_value(
        Op::CoreBuiltin,
        vec![descriptor.value, container.value],
        Some(Immediate::I64(operation.as_i64())),
        registration.result.clone(),
        operation.effects(),
        Some(span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, descriptor, Some(span));
    if let Some(slot) = container_owner {
        retire_owned_call_operand(ctx, slot, span);
    } else if ctx.value_is_owning_temporary(container) {
        crate::ir_lower::ownership::release_if_owned(ctx, container, Some(span));
    }
    retire_staged_callback(ctx, staged, span);
    Some(result)
}

/// Raises php-src's invalid-callback `TypeError` for `function` unless the staged callback can
/// be called from the registering scope. `is_callable()` answers from that same scope, so a
/// private method registered inside its own class passes.
fn require_valid_callback(ctx: &mut LoweringContext<'_, '_>, name: &str, function: &str, span: Span) {
    use crate::synthetic_class::{e_call, e_concat, e_str, e_var};
    let value = e_var(name);
    let callable = lower_expr(ctx, &e_call("is_callable", vec![value.clone()]));
    let valid = ctx.builder.create_named_block("shutdown.callback.valid", Vec::new());
    let invalid = ctx.builder.create_named_block("shutdown.callback.invalid", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: callable.value,
        then_target: valid,
        then_args: Vec::new(),
        else_target: invalid,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(invalid);
    let prefix = format!("{function}(): Argument #1 ($callback) must be a valid callback, ");
    let message = e_concat(e_str(&prefix), invalid_callback_reason(&value));
    let error = lower_expr(ctx, &Expr::new(ExprKind::NewObject {
        class_name: Name::unqualified("TypeError"),
        args: vec![message],
    }, span));
    ctx.builder.terminate(Terminator::Throw { value: error.value });
    ctx.builder.position_at_end(valid);
}

/// Builds the reason `zend_is_callable_error()` gives for a value that is not callable, in
/// php-src's order: the string forms, then the array shape, the class and the method.
///
/// A method that exists but that the registering scope cannot call (private, protected, or an
/// instance method named statically) reports `class C does not have a method "m"`: telling it
/// apart needs method metadata a running program does not keep.
pub(super) fn invalid_callback_reason(value: &Expr) -> Expr {
    use crate::synthetic_class::{
        e_binop, e_bool, e_call, e_concat_all, e_index, e_int, e_not, e_str, e_ternary,
    };
    let call = |name: &str, args: Vec<Expr>| e_call(name, args);
    let member = |index: i64| e_index(value.clone(), e_int(index));
    // `"C::m"` splits at its first `::`, as php-src does.
    let part = |index: i64| e_index(
        call("explode", vec![e_str("::"), value.clone(), e_int(2)]),
        e_int(index),
    );
    let class_exists = |class: Expr| call("is_a", vec![class.clone(), class, e_bool(true)]);
    let missing_method = |class: Expr, method: Expr| e_concat_all(vec![
        e_str("class "), class, e_str(" does not have a method \""), method, e_str("\""),
    ]);
    let missing_class = |class: Expr| e_concat_all(vec![e_str("class \""), class, e_str("\" not found")]);
    let named_class = |class: Expr, method: Expr| e_ternary(
        class_exists(class.clone()),
        missing_method(class.clone(), method),
        missing_class(class),
    );
    let string_reason = e_ternary(
        call("str_contains", vec![value.clone(), e_str("::")]),
        named_class(part(0), part(1)),
        e_concat_all(vec![
            e_str("function \""), value.clone(), e_str("\" not found or invalid function name"),
        ]),
    );
    let array_reason = e_ternary(
        e_binop(call("count", vec![value.clone()]), BinOp::StrictNotEq, e_int(2)),
        e_str("array callback must have exactly two members"),
        e_ternary(
            e_binop(
                e_not(call("array_key_exists", vec![e_int(0), value.clone()])),
                BinOp::Or,
                e_not(call("array_key_exists", vec![e_int(1), value.clone()])),
            ),
            e_str("array callback has to contain indices 0 and 1"),
            e_ternary(
                e_binop(
                    e_not(call("is_string", vec![member(0)])),
                    BinOp::And,
                    e_not(call("is_object", vec![member(0)])),
                ),
                e_str("first array member is not a valid class name or object"),
                e_ternary(
                    e_not(call("is_string", vec![member(1)])),
                    e_str("second array member is not a valid method"),
                    e_ternary(
                        call("is_object", vec![member(0)]),
                        missing_method(call("get_class", vec![member(0)]), member(1)),
                        named_class(member(0), member(1)),
                    ),
                ),
            ),
        ),
    );
    e_ternary(
        call("is_string", vec![value.clone()]),
        string_reason,
        e_ternary(
            call("is_array", vec![value.clone()]),
            array_reason,
            e_str("no array or string given"),
        ),
    )
}
