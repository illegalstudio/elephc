//! Purpose:
//! Static callable resolution, Closure binding, and builtin signature lookup.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.
//! - Closure binding preserves the compiler-owned called-class capture after
//!   replacing an auto-captured `$this`.

use super::*;

/// Returns the `crate::preg_array_prelude` helper a statically bound replacement builtin needs,
/// when its operands may be arrays or it passes `$flags`.
///
/// The positional operands php reads as pattern, replacement and subject are 0, 1 and 2 for
/// `preg_replace()`, and 0 and 2 for `preg_replace_callback()`, whose sixth operand is `$flags`.
fn preg_array_helper_for_callable(
    ctx: &LoweringContext<'_, '_>,
    function_name: &str,
    args: &[Expr],
) -> Option<&'static str> {
    let key = php_symbol_key(function_name.trim_start_matches('\\'));
    let (helper, operands): (&'static str, &[usize]) = match key.as_str() {
        "preg_replace" => (crate::preg_array_prelude::PREG_REPLACE_FULL_NAME, &[0, 1, 2]),
        "preg_replace_callback" => {
            (crate::preg_array_prelude::PREG_REPLACE_CALLBACK_FULL_NAME, &[0, 2])
        }
        _ => return None,
    };
    if args
        .iter()
        .any(|arg| is_spread_arg(arg) || matches!(arg.kind, ExprKind::NamedArg { .. }))
    {
        return None;
    }
    let flagged = key == "preg_replace_callback" && args.len() == 6;
    let may_be_array = operands.iter().any(|index| {
        args.get(*index).is_some_and(|arg| {
            crate::types::checker::builtins::preg_operand_may_be_array(
                &materialized_expr_type_for_merge(ctx, arg).codegen_repr(),
            )
        })
    });
    (flagged || may_be_array).then_some(helper)
}

/// Returns whether `lower_static_callable_call` can lower this binding without descriptor state.
///
/// `LoadRefCell` is the conservative source marker for a capture whose stable cell is not
/// present in the binding. It always covers by-reference captures, and can also match a
/// by-value capture read from an already reference-bound local; descriptor fallback is safe for
/// that extra case. Re-materializing a matched value for a later direct call asks the backend
/// for the source local's current storage address. After `unset($source)`, however, that local
/// has detached from the cell retained by the closure descriptor, so the direct call would read
/// the cleared or rebound local instead of the captured cell. Until static bindings carry the
/// stable captured-cell pointer, that shape has to route through descriptor invocation.
///
/// Callers that must emit owner bookkeeping around the direct call consult this first, so the
/// decision is made before any instruction is emitted rather than by abandoning a half-lowered
/// call.
pub(super) fn static_callable_call_lowers_directly(
    ctx: &LoweringContext<'_, '_>,
    target: &StaticCallableBinding,
) -> bool {
    match target {
        StaticCallableBinding::InstanceMethod { direct_call, .. } => *direct_call,
        StaticCallableBinding::Closure { captures, .. } => !captures.iter().any(|capture| {
            capture.by_ref_local.is_some()
                || ctx.builder.value_defining_op(capture.value) == Some(Op::LoadRefCell)
        }),
        _ => true,
    }
}

/// Returns whether a statically bound builtin lowers a runtime unpack itself and has no
/// descriptor invoker: the class-introspection builtins.
pub(super) fn static_target_plans_its_own_spreads(target: &StaticCallableBinding) -> bool {
    matches!(
        target,
        StaticCallableBinding::Builtin(name)
            if matches!(
                php_symbol_key(name.trim_start_matches('\\')).as_str(),
                "get_class_vars" | "get_class_methods"
            )
    )
}

/// Returns whether a direct static-callable call can bind these arguments: a spread whose
/// elements are not known at compile time needs the descriptor path.
pub(super) fn static_callable_call_accepts_args(callback_args: &[Expr]) -> bool {
    !(callback_args.iter().any(is_spread_arg) && !has_static_call_spread_args(callback_args))
}

/// Returns the static PHP type of one callable argument at this lowering point.
///
/// The checker does not validate the arguments of a `$callable(...)` site; it only knows the
/// callback variable's type. Direct-call lowering therefore has to recover the obvious local
/// types itself, or it hands an object to a string parameter and the callee crashes.
/// Returns the static PHP type of one callable argument at this lowering point.
fn callable_argument_static_type(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> PhpType {
    match &arg.kind {
        ExprKind::Variable(name) => ctx.local_type(name),
        ExprKind::This => ctx
            .current_class
            .as_ref()
            .map(|class| PhpType::Object(class.trim_start_matches('\\').to_string()))
            .unwrap_or(PhpType::Object(String::new())),
        ExprKind::StringLiteral(_) => PhpType::Str,
        ExprKind::IntLiteral(_) => PhpType::Int,
        ExprKind::FloatLiteral(_) => PhpType::Float,
        ExprKind::BoolLiteral(_) => PhpType::Bool,
        ExprKind::Null => PhpType::Void,
        ExprKind::NewObject { class_name, .. } => PhpType::Object(
            class_name.as_canonical().trim_start_matches('\\').to_string(),
        ),
        ExprKind::ArrayLiteral(_) => PhpType::Array(Box::new(PhpType::Mixed)),
        ExprKind::ArrayLiteralAssoc(_) | ExprKind::ArrayLiteralMixed(_) => {
            PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(PhpType::Mixed),
            }
        }
        _ => super::merge_temps::fallback_expr_type(arg),
    }
}

/// Returns whether an argument is clearly outside a parameter's declared PHP type.
///
/// Only clear storage mismatches are rejected here. Scalar-to-scalar coercions stay on the
/// callee's ordinary conversion path, and `Mixed`/union arguments are left alone because this
/// pre-check is intentionally narrower than the checker.
fn callable_argument_is_clearly_incompatible(
    ctx: &LoweringContext<'_, '_>,
    expected: &PhpType,
    actual: &PhpType,
) -> bool {
    if matches!(actual, PhpType::Mixed | PhpType::Union(_)) {
        return false;
    }
    match expected.codegen_repr() {
        PhpType::Mixed => false,
        PhpType::Union(members) => members
            .iter()
            .all(|member| callable_argument_is_clearly_incompatible(ctx, member, actual)),
        PhpType::Object(target) => match actual.codegen_repr() {
            // A non-nullable object parameter rejects null before any callee runs. Intl's
            // synthetic functions cross the bridge without a PHP entry guard, so leaving this
            // to the callee handed null to code expecting an object.
            PhpType::Void => true,
            PhpType::Object(actual) => {
                let target = target.trim_start_matches('\\');
                let actual = actual.trim_start_matches('\\');
                if target.is_empty() {
                    // A bare `object` parameter accepts every object; this arm already
                    // established that the actual storage is an object.
                    return false;
                }
                if actual.is_empty() {
                    // The checker could not name the receiver's class here. That is an unknown,
                    // not a proof of incompatibility; the callee still guards its own boundary.
                    return false;
                }
                if actual.eq_ignore_ascii_case(target)
                    || crate::ir_lower::expr::class_extends_class(ctx, actual, target)
                {
                    return false;
                }
                !ctx.classes
                    .get(actual)
                    .is_some_and(|info| {
                        info.interfaces
                            .iter()
                            .any(|interface| interface.eq_ignore_ascii_case(target))
                    })
            }
            _ => true,
        },
        PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False => {
            matches!(
                actual.codegen_repr(),
                PhpType::Object(_)
                    | PhpType::Array(_)
                    | PhpType::AssocArray { .. }
                    | PhpType::Iterable
            )
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            matches!(
                actual.codegen_repr(),
                PhpType::Object(_)
                    | PhpType::Str
                    | PhpType::Int
                    | PhpType::Float
                    | PhpType::Bool
                    | PhpType::False
                    | PhpType::Void
            )
        }
        _ => false,
    }
}

/// Returns whether an object argument has a PHP string conversion.
///
/// Weak-mode string parameters accept any `Stringable` object. The dynamic Intl callable fast
/// path must cast it before lowering, because the callee signature only carries the string
/// storage ABI.
fn callable_argument_is_stringable(ctx: &LoweringContext<'_, '_>, actual: &PhpType) -> bool {
    let PhpType::Object(class_name) = actual.codegen_repr() else {
        return false;
    };
    let class_name = class_name.trim_start_matches('\\');
    !class_name.is_empty()
        && ctx.classes.get(class_name).is_some_and(|info| {
            info.methods.contains_key(&php_symbol_key("__toString"))
                || info.interfaces.iter().any(|interface| {
                    interface.eq_ignore_ascii_case("Stringable")
                })
        })
}

/// Evaluates every supplied argument for PHP-visible side effects before a guard throws.
///
/// PHP evaluates the argument list before it validates an internal function's arity or types,
/// so `$f(side_effect(), ...)` runs the side effect even when the call is rejected. A value that
/// terminates the block (`throw`, `exit`) stops the remaining arguments, matching PHP.
fn lower_callable_guard_arguments(ctx: &mut LoweringContext<'_, '_>, args: &[Expr]) {
    for arg in args {
        if ctx.builder.insertion_block_is_terminated() {
            return;
        }
        let value = lower_expr(ctx, arg);
        release_discarded_branch_value(ctx, value, arg.span);
    }
}

/// Builds PHP's argument-count message for a dynamic callable guard.
///
/// php-src distinguishes a fixed arity (`expects exactly N arguments`) from a range
/// (`expects at least N arguments` / `expects at most N arguments`).
fn callable_arity_message(function_name: &str, required: usize, maximum: usize, given: usize) -> String {
    let (bound, relation) = if required == maximum {
        (required, "exactly")
    } else if given < required {
        (required, "at least")
    } else {
        (maximum, "at most")
    };
    let noun = if bound == 1 { "argument" } else { "arguments" };
    format!("{function_name}() expects {relation} {bound} {noun}, {given} given")
}

/// Builds php-src's argument-count message for a user function reached through a callable.
///
/// User functions do not use an internal function's `expects ... arguments, N given` wording.
/// PHP names the call site instead: `Too few arguments to function f(), 0 passed in <file> on
/// line <n> and exactly 1 expected`. `at least` replaces `exactly` when a required parameter is
/// followed by optional ones.
fn callable_user_function_arity_message(
    ctx: &LoweringContext<'_, '_>,
    function_name: &str,
    sig: &FunctionSig,
    required: usize,
    given: usize,
    span: Span,
) -> String {
    let regular = crate::types::call_args::regular_param_count(sig);
    let bound = if required < regular { "at least" } else { "exactly" };
    format!(
        "Too few arguments to function {}(), {given} passed in {} on line {} and {bound} {required} expected",
        function_name.trim_start_matches('\\'),
        ctx.source_path().unwrap_or("unknown"),
        span.line,
    )
}

/// Builds PHP's standard parameter type message for a dynamic callable guard.
fn callable_type_message(
    function_name: &str,
    index: usize,
    parameter: &str,
    expected: &PhpType,
    actual: &PhpType,
) -> String {
    format!(
        "{function_name}(): Argument #{} (${parameter}) must be of type {}, {} given",
        index + 1,
        crate::types::diagnostic_names::php_type_name(expected),
        crate::types::diagnostic_names::php_type_name(actual),
    )
}

/// Lowers one resolved static callable target to the corresponding EIR call opcode.
pub(super) fn lower_static_callable_call(
    ctx: &mut LoweringContext<'_, '_>,
    target: StaticCallableBinding,
    callback_args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    // `get_class_vars()`/`get_class_methods()` have no descriptor invoker to fall back to (they
    // answer from compile-time metadata and the calling scope), and their own lowering plans a
    // runtime unpack itself: `call_user_func('get_class_vars', ...$names)` reached the
    // descriptor path and died with "Call to undefined function <dynamic>()".
    if let StaticCallableBinding::Builtin(function_name) = &target {
        if static_target_plans_its_own_spreads(&target)
            && !static_callable_call_accepts_args(callback_args)
        {
            if let Some(value) =
                lower_class_introspection(ctx, function_name, callback_args, expr)
            {
                return Some(value);
            }
        }
    }
    if !static_callable_call_accepts_args(callback_args)
        || !static_callable_call_lowers_directly(ctx, &target)
    {
        return None;
    }
    if !crate::ir_lower::loop_closures::direct_call_is_eligible(ctx, &target, callback_args, expr.span) {
        return None;
    }
    match target {
        StaticCallableBinding::UserFunction(function_name) => {
            let sig = ctx.functions.get(&function_name).cloned();
            // Only the Intl synthetic surface needs this early type guard: its prelude wrappers
            // cross the bridge without a PHP entry guard. Ordinary user functions already carry
            // their own entry guard, which emits PHP's standard "Argument #N ($x) must be of
            // type ..." TypeError and must see the argument side effects first.
            let intl_surface = elephc_builtin_contract::lookup(
                function_name.trim_start_matches('\\'),
            )
            .is_some_and(|contract| {
                contract.module == elephc_builtin_contract::PhpModule::Intl
            });
            // A callable string reaches this path without the checker's arity validation. A
            // hidden argument collector also changes the physical parameter list, so the
            // direct opcode cannot materialize this call; the descriptor path builds the
            // collector and lets the callee raise its own ArgumentCountError.
            let statically_positional = !crate::types::call_args::has_named_args(callback_args)
                && !callback_args.iter().any(is_spread_arg);
            if statically_positional {
                if let Some(sig) = sig.as_ref() {
                    let regular = crate::types::call_args::regular_param_count(sig);
                    // Unlike an internal function, a user function accepts surplus positional
                    // arguments; PHP evaluates them and ignores them unless the callee reads
                    // them through `func_get_args()`. The direct opcode requires one operand per
                    // declared parameter, so a fixed signature with no variadic tail cannot
                    // materialize the extras. Hand those calls to the dynamic descriptor path,
                    // which builds the argument container at runtime. A source variadic — or the
                    // hidden `func_get_args` collector, which is a variadic too — already owns a
                    // tail and keeps the direct call.
                    if sig.variadic.is_none() && callback_args.len() > regular {
                        return None;
                    }
                    let required = crate::types::call_args::required_param_count(sig);
                    if callback_args.len() < required {
                        lower_callable_guard_arguments(ctx, callback_args);
                        let message = if intl_surface {
                            // Intl synthetic functions cross the bridge as PHP internal
                            // functions; php-src uses the "expects at least N arguments"
                            // wording, not the user-function call-site form.
                            callable_arity_message(
                                function_name.trim_start_matches('\\'),
                                required,
                                regular,
                                callback_args.len(),
                            )
                        } else {
                            callable_user_function_arity_message(
                                ctx,
                                &function_name,
                                sig,
                                required,
                                callback_args.len(),
                                expr.span,
                            )
                        };
                        return Some(crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
                            ctx,
                            "ArgumentCountError",
                            &message,
                            expr.span,
                            PhpType::Mixed,
                        ));
                    }
                }
            }
            // A Stringable object is valid for a weak-mode string parameter. Cast it here so
            // the Intl bridge receives the string storage its signature declares; the guard
            // below must see the cast, not the object.
            let mut normalized_args = callback_args.to_vec();
            if intl_surface && statically_positional {
                if let Some(sig) = sig.as_ref() {
                    let regular = crate::types::call_args::regular_param_count(sig);
                    for (index, arg) in normalized_args.iter_mut().enumerate() {
                        if index >= regular { break; }
                        let Some((_, expected)) = sig.params.get(index) else { continue; };
                        if expected.codegen_repr() != PhpType::Str { continue; }
                        let actual = callable_argument_static_type(ctx, arg);
                        if callable_argument_is_stringable(ctx, &actual) {
                            let span = arg.span;
                            *arg = Expr::new(
                                ExprKind::Cast {
                                    target: CastType::String,
                                    expr: Box::new(arg.clone()),
                                },
                                span,
                            );
                        }
                    }
                }
            }
            let callback_args: &[Expr] = &normalized_args;
            let intl_mismatch = if intl_surface && statically_positional {
                sig.as_ref().and_then(|sig| {
                    let regular = crate::types::call_args::regular_param_count(sig);
                    callback_args.iter().enumerate().find_map(|(index, arg)| {
                        if index >= regular {
                            return None;
                        }
                        let (parameter, expected) = sig.params.get(index)?;
                        let actual = callable_argument_static_type(ctx, arg);
                        callable_argument_is_clearly_incompatible(ctx, expected, &actual)
                            .then(|| (index, parameter.clone(), expected.clone(), actual))
                    })
                })
            } else {
                None
            };
            if let Some((index, parameter, expected, actual)) = intl_mismatch {
                lower_callable_guard_arguments(ctx, callback_args);
                return Some(crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
                    ctx,
                    "TypeError",
                    &callable_type_message(&function_name, index, &parameter, &expected, &actual),
                    expr.span,
                    PhpType::Mixed,
                ));
            }
            let php_type = call_return_type(ctx, &function_name, &[]);
            let return_alias = ctx.return_alias_summaries.function(&function_name)
                .cloned().unwrap_or(ReturnArgAlias::Unknown);
            let reference_staging = begin_reference_return_call(ctx, sig.as_ref(), expr.span);
            // The callable form gets the same result staging the identical direct call gets: the
            // argument roots and evaluation intermediates retire after the call and run PHP
            // destructors that can throw.
            let result_staging = prepublish_user_call_result(
                ctx, sig.as_ref(), &return_alias, &php_type, expr.span,
            );
            let reference_property_guard_mark = ctx.reference_property_guards.len();
            begin_call_argument_evaluation(ctx);
            let previous_description = ctx.call_description.replace(function_name.clone());
            let previous_call_site = ctx.call_site_span.replace(expr.span);
            let mut operands = lower_callable_value_args(ctx, sig.as_ref(), callback_args);
            ctx.call_description = previous_description;
            ctx.call_site_span = previous_call_site;
            let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
            let roots = root_user_call_operands(
                ctx, &mut operands, sig.as_ref(), &return_alias, &php_type, expr.span,
            );
            let data = ctx.intern_function_name(&function_name);
            let call = ctx.emit_value(
                Op::Call,
                operands.clone(),
                Some(Immediate::Data(data)),
                php_type,
                effects_lookup::user_call_effects(&function_name),
                Some(expr.span),
            );
            ctx.invalidate_callable_user_function(&function_name, sig.as_ref(), &operands);
            let call = finish_reference_return_call(
                ctx, call, sig.as_ref(), reference_staging.as_ref(), expr.span,
            );
            stage_call_result(ctx, result_staging.as_ref(), call, expr.span);
            super::enum_argument_guards::drain_reference_property_guards(
                ctx,
                reference_property_guard_mark,
                expr.span,
            );
            release_owned_call_arg_temporaries_with_roots(
                ctx, &operands, Some(call.value), &return_alias, sig.as_ref(), &roots, expr.span,
            );
            retire_call_argument_intermediates(ctx, &evaluation_intermediates);
            let call = take_prepublished_call_result(ctx, result_staging, call, expr.span);
            Some(finish_reference_return_value(ctx, call, reference_staging, expr.span))
        }
        StaticCallableBinding::ExternFunction(function_name) => {
            let sig = ctx
                .extern_functions
                .get(&function_name)
                .map(function_sig_from_extern_for_descriptor);
            begin_call_argument_evaluation(ctx);
            let mut operands = lower_args_with_signature(ctx, sig.as_ref(), callback_args);
            let php_type = call_return_type(ctx, &function_name, &operands);
            let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
            let data = ctx.intern_function_name(&function_name);
            let call = ctx.emit_value(
                Op::ExternCall,
                operands.clone(),
                Some(Immediate::Data(data)),
                php_type,
                Op::ExternCall.default_effects(),
                Some(expr.span),
            );
            // The extern ABI copies returned C strings before freeing C argument copies,
            // so the PHP result never borrows an owned PHP argument temporary.
            release_owned_call_arg_temporaries(
                ctx,
                &operands,
                Some(call.value),
                &ReturnArgAlias::None,
                expr.span,
            );
            retire_call_argument_intermediates(ctx, &evaluation_intermediates);
            Some(call)
        }
        StaticCallableBinding::Builtin(function_name) => {
            let sig = call_signature(
                ctx,
                &function_name,
                source_prefers_extension_builtin(&function_name),
            );
            // A dynamic call site reaches this path with arguments the checker never validated
            // against the builtin's signature (for example a literal-foreach callable). If the
            // count cannot bind, leave the call to the runtime descriptor path so PHP's
            // ArgumentCountError is raised at execution time instead of failing codegen. Named
            // and spread calls keep the direct planner, which owns their binding rules.
            //
            // `clone` is a language-construct builtin: its runtime op validates both operands and
            // must observe argument side effects before raising TypeError, so it stays on the
            // descriptor path instead of the direct-call guard.
            let enforce_signature = function_name != "clone";
            let statically_positional = !crate::types::call_args::has_named_args(callback_args)
                && !callback_args.iter().any(is_spread_arg);
            if enforce_signature && statically_positional {
                if let Some(sig) = sig.as_ref() {
                    let required = crate::types::call_args::required_param_count(sig);
                    let maximum = sig
                        .variadic
                        .is_some()
                        .then_some(usize::MAX)
                        .unwrap_or(sig.params.len());
                    if callback_args.len() < required || callback_args.len() > maximum {
                        lower_callable_guard_arguments(ctx, callback_args);
                        return Some(crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
                            ctx,
                            "ArgumentCountError",
                            &callable_arity_message(
                                &function_name,
                                required,
                                maximum,
                                callback_args.len(),
                            ),
                            expr.span,
                            PhpType::Mixed,
                        ));
                    }
                }
            }
            let builtin_mismatch = if enforce_signature && statically_positional {
                sig.as_ref().and_then(|sig| {
                    let regular = crate::types::call_args::regular_param_count(sig);
                    callback_args.iter().enumerate().find_map(|(index, arg)| {
                        if index >= regular {
                            return None;
                        }
                        let (parameter, expected) = sig.params.get(index)?;
                        let actual = callable_argument_static_type(ctx, arg);
                        callable_argument_is_clearly_incompatible(ctx, expected, &actual)
                            .then(|| (index, parameter.clone(), expected.clone(), actual))
                    })
                })
            } else {
                None
            };
            if let Some((index, parameter, expected, actual)) = builtin_mismatch {
                lower_callable_guard_arguments(ctx, callback_args);
                return Some(crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
                    ctx,
                    "TypeError",
                    &callable_type_message(&function_name, index, &parameter, &expected, &actual),
                    expr.span,
                    PhpType::Mixed,
                ));
            }
            // The array and `$flags` forms of the replacement builtins live in
            // `crate::preg_array_prelude`, exactly as for a direct call
            // (`compat_preludes::lower_backend_gap_builtin_shape`). No checker entry names this
            // call, so the operands' own types decide: `call_user_func_array('preg_replace',
            // ['/e/', 'E', ['a' => 'hello']])` reached the native runtime with a hash subject.
            // A builtin whose direct call of this arity is a helper filling by-reference outputs
            // (`$f = exec(...); $f($c, $out, $code)`) is lowered as that direct call.
            if !callback_args.iter().any(is_spread_arg)
                && crate::ir_lower::by_reference_arity_helper(
                    &php_symbol_key(function_name.trim_start_matches('\\')),
                    callback_args.len(),
                )
                .is_some()
            {
                return Some(lower_function_call(
                    ctx,
                    &crate::names::Name::unqualified(
                        php_symbol_key(function_name.trim_start_matches('\\')),
                    ),
                    callback_args,
                    expr,
                ));
            }
            if let Some(helper) = preg_array_helper_for_callable(ctx, &function_name, callback_args) {
                return Some(lower_function_call(
                    ctx,
                    &crate::names::Name::unqualified(helper),
                    callback_args,
                    expr,
                ));
            }
            if let Some(value) =
                lower_class_introspection(ctx, &function_name, callback_args, expr)
            {
                return Some(value);
            }
            // `call_user_func('array_walk_recursive', ...)` takes the PHP helpers a direct call
            // does: the native walkers only read some element shapes and refused the others.
            if matches!(
                php_symbol_key(function_name.trim_start_matches('\\')).as_str(),
                "array_walk" | "array_walk_recursive"
            ) && (2..=3).contains(&callback_args.len())
                && !callback_args.iter().any(is_spread_arg)
            {
                return Some(lower_function_call(
                    ctx,
                    &crate::names::Name::unqualified(
                        php_symbol_key(function_name.trim_start_matches('\\')),
                    ),
                    callback_args,
                    expr,
                ));
            }
            // The internal-pointer builtins carry their cursor through a lowering of their own
            // (`array_pointer_semantics`), not through the generic runtime-signature call this
            // path emits: `array_map('current', $rows)` (Doctrine's Paginator) produced a
            // one-operand `ArrayPtrValue` call the validator rejects. The direct-call lowering
            // is the one that knows the contract, so the callable form takes it.
            if matches!(
                php_symbol_key(function_name.trim_start_matches('\\')).as_str(),
                "current" | "key" | "reset" | "end" | "next" | "prev" | "pos"
            ) && callback_args.len() == 1
            {
                return Some(lower_function_call(
                    ctx,
                    &crate::names::Name::unqualified(
                        php_symbol_key(function_name.trim_start_matches('\\')),
                    ),
                    callback_args,
                    expr,
                ));
            }
            // `$f = 'array_merge'; $f([1], ['a' => 2])` takes the same key-aware prelude a direct
            // call does. The native packed helpers only copy indexed slots, so a keyed or boxed
            // operand reached them and the backend refused "array_merge for PHP type AssocArray".
            if let Some(value) =
                compat_preludes::lower_gradual_array_merge(ctx, &function_name, callback_args, expr)
            {
                return Some(value);
            }
            if let Some(value) =
                boxed_user_sort::lower_boxed_usort(ctx, &function_name, callback_args, expr)
            {
                return Some(value);
            }
            if let Some(sig) = sig.as_ref() {
                // A callable reaching `array_unshift` binds its property receiver at argument
                // position, exactly like the direct call.
                let name = Name::from(function_name.as_str());
                if let Some(call) = ref_place_args::lower_unshift_property_reference(
                    ctx, &name, sig, callback_args, expr,
                ) {
                    return Some(call);
                }
            }
            if let Some(call) = lower_packed_builtin_call(
                ctx, &function_name, sig.as_ref(), callback_args, expr,
            ) {
                return Some(call);
            }
            // Source-order argument evaluation publishes each owned argument before the next one
            // is evaluated, so a later argument that throws cannot strand an earlier one. The
            // ledger must be balanced on this path too: `emit_builtin_call_value` releases the
            // final operands after a successful call, and only the intermediates it did not
            // consume are retired here.
            begin_call_argument_evaluation(ctx);
            let previous_call_site = ctx.call_site_span.replace(expr.span);
            let mut operands =
                lower_builtin_call_args(ctx, &function_name, sig.as_ref(), callback_args);
            ctx.call_site_span = previous_call_site;
            box_nullable_pointer_builtin_operands(ctx, sig.as_ref(), &mut operands, expr.span);
            let php_type = static_callable_builtin_result_type(
                ctx,
                &function_name,
                &operands,
                expr.span,
            );
            let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
            // Keep literal eval demand instead of requesting the full runtime catalog.
            let eval_literal = eval_literal_fragment(&function_name, callback_args);
            let call = emit_builtin_call_value(
                ctx,
                &function_name,
                operands,
                php_type,
                expr.span,
                eval_literal,
            );
            retire_call_argument_intermediates(ctx, &evaluation_intermediates);
            super::int_keyed_hash_adapters::restore_pending_receiver_hash(ctx, expr.span);
            Some(call)
        }
        StaticCallableBinding::Closure {
            name,
            signature,
            captures,
            return_alias,
            ..
        } => {
            // A capture without a stable cell already refused this binding above, so the direct
            // call below can be lowered without abandoning any emitted instruction.
            let reference_staging = begin_reference_return_call(ctx, Some(&signature), expr.span);
            let php_type = normalize_value_php_type(crate::types::eir_value_php_type(&signature.return_type));
            let result_staging = prepublish_user_call_result(
                ctx,
                Some(&signature),
                &return_alias,
                &php_type,
                expr.span,
            );
            let reference_property_guard_mark = ctx.reference_property_guards.len();
            begin_call_argument_evaluation(ctx);
            let label = ctx.closure_function(&name).and_then(|function| function.display_name.clone())
                .or_else(|| (ctx.builder.function().name == name)
                    .then(|| ctx.builder.function().display_name.clone()).flatten())
                .unwrap_or_else(|| "{closure}".to_string());
            let previous_description = ctx.call_description.replace(label);
            let previous_call_site = ctx.call_site_span.replace(expr.span);
            let mut arg_values = lower_callable_value_args(ctx, Some(&signature), callback_args);
            ctx.call_description = previous_description;
            ctx.call_site_span = previous_call_site;
            let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut arg_values);
            let roots = root_user_call_operands(
                ctx, &mut arg_values, Some(&signature), &return_alias, &php_type, expr.span,
            );
            let mut operands = arg_values.clone();
            append_closure_capture_operands(&mut operands, &captures);
            let data = ctx.intern_function_name(&name);
            let call = ctx.emit_value(
                Op::Call,
                operands.clone(),
                Some(Immediate::Data(data)),
                php_type,
                effects_lookup::user_call_effects(&name),
                Some(expr.span),
            );
            ctx.invalidate_callable_capture_locals(&captures);
            ctx.invalidate_callable_ref_argument_locals(Some(&signature), &operands);
            let call = finish_reference_return_call(
                ctx, call, Some(&signature), reference_staging.as_ref(), expr.span,
            );
            stage_call_result(ctx, result_staging.as_ref(), call, expr.span);
            super::enum_argument_guards::drain_reference_property_guards(
                ctx,
                reference_property_guard_mark,
                expr.span,
            );
            release_owned_call_arg_temporaries_with_roots(
                ctx, &arg_values, Some(call.value), &return_alias,
                Some(&signature), &roots, expr.span,
            );
            retire_call_argument_intermediates(ctx, &evaluation_intermediates);
            let call = take_prepublished_call_result(ctx, result_staging, call, expr.span);
            Some(finish_reference_return_value(ctx, call, reference_staging, expr.span))
        }
        StaticCallableBinding::StaticMethod { receiver, method } => {
            // `$f = 'K::m'; $f($v)`: no recorded argument sites, as for a function alias.
            ctx.scalar_guards_unrecorded = true;
            let call = lower_static_method_call(ctx, &receiver, &method, callback_args, expr);
            ctx.scalar_guards_unrecorded = false;
            Some(call)
        }
        StaticCallableBinding::StaticMethodDescriptor { receiver, method } => {
            Some(lower_static_method_descriptor_call(
                ctx,
                &receiver,
                &method,
                callback_args,
                expr,
            ))
        }
        StaticCallableBinding::InstanceMethod {
            object,
            method,
            direct_call: true,
            ..
        } => {
            // `$f = $o->m(...); $f($v)`: no recorded argument sites, as for a static method.
            ctx.scalar_guards_unrecorded = true;
            let call = lower_method_call(ctx, &object, &method, callback_args, Op::MethodCall, expr, false);
            ctx.scalar_guards_unrecorded = false;
            Some(call)
        }
        StaticCallableBinding::InstanceMethod { .. } => None,
    }
}

/// Keeps invalid positional mbstring callable arities on the boxed runtime diagnostic path.
pub(super) fn builtin_callable_needs_runtime_arity(name: &str, args: &[Expr]) -> bool {
    use crate::builtins::semantics::BuiltinLowering;
    use crate::ir::RuntimeCallTarget;
    if args.iter().any(is_spread_arg) || crate::types::call_args::has_named_args(args) { return false; }
    let Some(definition) = crate::builtins::registry::lookup(name) else { return false; };
    let BuiltinLowering::Runtime(RuntimeCallTarget::Function(target)) = definition.spec.semantics.lowering else { return false; };
    target.mbstring_operation().is_some_and(|operation| !operation.supports_arity(args.len()))
}

/// Resolves a PHP string callback using case-insensitive function lookup rules.
pub(super) fn resolve_static_string_callable(
    ctx: &LoweringContext<'_, '_>,
    callback: &str,
) -> Option<StaticCallableBinding> {
    let callback = callback.trim_start_matches('\\');
    if crate::ftp_prelude::hides_function(ctx.classes, callback) {
        return None;
    }
    if let Some((class_name, method)) = callback.rsplit_once("::") {
        let class_name = lookup_class_name(ctx, class_name.trim_start_matches('\\'))?;
        return resolve_static_method_callable(
            ctx,
            StaticReceiver::Named(Name::from(class_name)),
            method.to_string(),
        );
    }
    if let Some(function_name) = lookup_folded_name(ctx.extern_functions.keys(), callback) {
        return Some(StaticCallableBinding::ExternFunction(function_name));
    }
    // `hash()` / `hash_file()` named by a string take `$options` through the prelude helper the
    // direct call uses: the native routine takes three operands, php accepts a fourth.
    if let Some(helper) = crate::hash_prelude::options_helper(callback) {
        if let Some(function_name) = lookup_folded_name(ctx.functions.keys(), helper) {
            return Some(StaticCallableBinding::UserFunction(function_name));
        }
    }
    if let Some(function_name) = canonical_builtin_function_name(callback) {
        return Some(StaticCallableBinding::Builtin(function_name));
    }
    if let Some(function_name) = lookup_folded_name(ctx.functions.keys(), callback) {
        return Some(StaticCallableBinding::UserFunction(function_name));
    }
    // A PHP function alias held in a string (`$f = "sizeof"`) names its canonical builtin, as the
    // name resolver already rewrites a direct `sizeof(...)` call.
    if let Some(function_name) = crate::name_resolver::canonical_function_alias(callback)
        .and_then(canonical_builtin_function_name)
    {
        return Some(StaticCallableBinding::Builtin(function_name));
    }
    None
}

/// Appends captured closure values after caller-visible operands for hidden ABI params.
pub(super) fn append_closure_capture_operands(operands: &mut Vec<ValueId>, captures: &[ClosureCapture]) {
    operands.extend(captures.iter().map(|capture| capture.value));
}

/// Resolves a static method callback when class and method are compile-time known.
pub(super) fn resolve_static_method_callable(
    ctx: &LoweringContext<'_, '_>,
    receiver: StaticReceiver,
    method: String,
) -> Option<StaticCallableBinding> {
    static_method_implementation_signature(ctx, &receiver, &method)?;
    Some(StaticCallableBinding::StaticMethod { receiver, method })
}

/// Resolves a first-class instance-method callable to signature metadata only.
pub(super) fn resolve_instance_method_callable(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    method: String,
    direct_call: bool,
) -> Option<StaticCallableBinding> {
    let class_name = instance_callable_object_class(ctx, object)?;
    let method_key = php_symbol_key(&method);
    let signature = class_method_signature(ctx, &class_name, &method_key)?.clone();
    Some(StaticCallableBinding::InstanceMethod {
        object: Box::new(object.clone()),
        method,
        signature,
        direct_call,
    })
}

/// Returns a static callable only when it can be lowered without descriptor state.
pub(super) fn direct_static_callable_binding(target: StaticCallableBinding) -> Option<StaticCallableBinding> {
    if matches!(target, StaticCallableBinding::InstanceMethod { .. }) {
        None
    } else {
        Some(target)
    }
}

/// Resolves the concrete class for an object expression used in an instance FCC.
/// Returns the property type referenced by a `Closure::bind(fn () => $this->prop, $newThis, …)`
/// when the closure body is exactly `return $this->prop`: the bound object's property type.
/// The closure's own `$this` is Mixed (it is bound dynamically), so the type comes from the
/// bind's receiver argument.
pub(super) fn closure_bind_property_return_type(
    ctx: &LoweringContext<'_, '_>,
    callee: &Expr,
) -> Option<PhpType> {
    let ExprKind::StaticMethodCall { receiver, method, args } = &callee.kind else {
        return None;
    };
    if !method.eq_ignore_ascii_case("bind") {
        return None;
    }
    let crate::parser::ast::StaticReceiver::Named(name) = receiver else {
        return None;
    };
    if !name
        .as_str()
        .trim_start_matches('\\')
        .eq_ignore_ascii_case("Closure")
    {
        return None;
    }
    let ExprKind::Closure { body, .. } = &args.first()?.kind else {
        return None;
    };
    let new_this_class = instance_callable_object_class(ctx, args.get(1)?)?;
    let [stmt] = body.as_slice() else {
        return None;
    };
    let StmtKind::Return(Some(ret)) = &stmt.kind else {
        return None;
    };
    let ExprKind::PropertyAccess { object, property } = &ret.kind else {
        return None;
    };
    if !matches!(object.kind, ExprKind::This) {
        return None;
    }
    let info = ctx.classes.get(new_this_class.trim_start_matches('\\'))?;
    info.properties
        .iter()
        .find(|(name, _)| name == property)
        .map(|(_, ty)| ty.clone())
}

/// Lowers `Closure::bind(fn &() => $this->prop, $newThis, scope)()` as a direct call to the
/// closure with `$newThis` as its typed `$this` capture.
///
/// `Closure::bind` rebinds the closure's receiver; invoking the result through the generic
/// runtime descriptor invoker boxes the closure's return value as Mixed, which cannot carry a
/// by-reference property cell pointer. Calling the closure directly (as `$f()` does) passes the
/// cell pointer through. The call result is typed from the bound receiver's property so a
/// by-reference array return binds correctly. Only the auto-captured `$this` shape (the
/// `fn &() => $this->prop` form) is handled; other captures fall back to the generic path.
/// The bound descriptor the binding was derived from is not an operand of the direct call, but
/// it OWNS the boxed receiver that call passes as the closure's `$this`, so it is published in
/// the unwind chain before the arguments are lowered and retired once the call is complete.
/// Retiring it there is also what frees the receiver at the PHP-observable point: the bound
/// `Closure` of `Closure::bind(...)()` is a temporary, and its destruction is the last reference
/// an otherwise unreferenced receiver has. A refused direct lowering retires it too, leaving no
/// owner record and no leaked descriptor behind for the generic path the caller falls back to.
pub(super) fn lower_bound_closure_immediate_call(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &Expr,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !bound_closure_binding_shape_is_supported(ctx, callee) {
        return None;
    }
    let (bound, closure_value) = build_bound_closure_binding(ctx, callee, expr)?;
    if !static_callable_call_lowers_directly(ctx, &bound) {
        // The bound binding carries a boxed `$this` value, never a `LoadRefCell` capture, so
        // this is unreachable today. Retire the descriptor rather than leak it if it ever is.
        let (_, owner) = root_owned_call_operand(ctx, closure_value, expr.span);
        if let Some(slot) = owner {
            retire_owned_call_operand(ctx, slot, expr.span);
        }
        return None;
    }
    // The copied result of a by-value call is produced by the direct lowering, but the
    // descriptor's retirement below destroys the closure's captured environment and can throw.
    // Stage the result OUTSIDE the descriptor record so that throw cannot strand it.
    let result_staging = prepublish_static_callable_call_result(ctx, &bound, expr.span);
    let (_, descriptor_owner) = root_owned_call_operand(ctx, closure_value, expr.span);
    let result = lower_static_callable_call(ctx, bound, args, expr)
        .expect("a directly callable bound closure lowers its call");
    stage_call_result(ctx, result_staging.as_ref(), result, expr.span);
    if let Some(slot) = descriptor_owner {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    Some(take_prepublished_call_result(ctx, result_staging, result, expr.span))
}

/// Returns whether `build_bound_closure_binding` can complete without abandoning emitted IR.
///
/// Pure structural check. `closure_bind_property_return_type` already proves the callee is
/// `Closure::bind(<closure literal whose body is `return $this->prop`>, $newThis, …)`. What is
/// left is the capture count: a non-static closure whose body uses `$this` and declares no
/// `use` list captures exactly `$this`, which is the single shape the direct lowering supports.
/// Deciding it here keeps the closure literal from being lowered, abandoned and then lowered a
/// second time by the caller's generic fallback.
pub(super) fn bound_closure_binding_shape_is_supported(
    ctx: &LoweringContext<'_, '_>,
    callee: &Expr,
) -> bool {
    if closure_bind_property_return_type(ctx, callee).is_none() {
        return false;
    }
    let ExprKind::StaticMethodCall { args: bind_args, .. } = &callee.kind else {
        return false;
    };
    if bind_args.get(1).is_none() {
        return false;
    }
    matches!(
        bind_args.first().map(|arg| &arg.kind),
        Some(ExprKind::Closure { captures, is_static, .. }) if captures.is_empty() && !is_static
    )
}

/// Publishes result staging for a direct static-callable call whose result type is predictable.
///
/// Only the user-function and closure bindings are staged: their result type is read from the
/// signature alone, so the staged slot and the emitted call provably agree. A builtin binding's
/// result type depends on the lowered operands, and a static-method binding may be retyped by
/// late static binding, so neither can be declared before the arguments exist.
///
/// An enclosing reference assignment is excluded as well. Its own staging already owns the cell
/// the direct lowering hands back, and that raw cell is not the payload this slot would release.
pub(super) fn prepublish_static_callable_call_result(
    ctx: &mut LoweringContext<'_, '_>,
    target: &StaticCallableBinding,
    span: Span,
) -> Option<PrepublishedCallResult> {
    if ctx
        .reference_call_context
        .as_ref()
        .is_some_and(|context| context.depth == ctx.expression_depth)
    {
        return None;
    }
    let result_type = match target {
        StaticCallableBinding::UserFunction(name) => call_return_type(ctx, name, &[]),
        StaticCallableBinding::Closure { signature, .. } => {
            normalize_value_php_type(crate::types::eir_value_php_type(&signature.return_type))
        }
        _ => return None,
    };
    prepublish_call_result(ctx, &result_type, span)
}

/// Builds the static-callable binding for `Closure::bind(fn &() => $this->prop, $newThis, scope)`.
///
/// Lowers the closure literal ONCE, with the bound receiver's property type supplied as the
/// closure's contextual result type and its `$this` capture forced to the bind's `Mixed`
/// representation, then builds the BOUND descriptor from that same compiled closure. Returns the
/// bound descriptor together with the direct-call binding. `None` unless the call has the
/// auto-captured `$this` shape, optionally followed by the compiler's hidden called-class capture.
/// Shared by the immediate-invoke path (`Closure::bind(...)()`) and the variable-assignment path
/// (`$b = Closure::bind(...)`), which materialize identically.
///
/// ONE RECEIVER BOX, ONE OWNER. The bound descriptor is a second `closure_new` over the same
/// compiled function. Its first capture is the receiver boxed as `Mixed`, the identical value the
/// direct call passes as the closure's hidden `$this` argument, followed by any hidden called-class
/// capture. The descriptor owns the receiver box and the call borrows it, so there is no second
/// receiver reference. The box, and with it the receiver, is freed exactly when the descriptor
/// retires, which makes the bound receiver's destructor run at the PHP-observable point.
///
/// ORDER. The literal is lowered first, in source order, so the closure's object handle is drawn
/// before anything `$newThis` evaluates allocates. It is then rooted across that evaluation,
/// which can throw. The bound descriptor's own staging slot is published before either root, so
/// the owner chain still unwinds strictly last-in-first-out: result slot, original descriptor,
/// receiver, then back out again.
///
/// Both callers gate on `bound_closure_binding_shape_is_supported` first, so the `None` arms
/// after the closure literal is lowered are unreachable defence rather than a live fallback that
/// would abandon an emitted descriptor and re-evaluate the whole expression.
pub(super) fn build_bound_closure_binding(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &Expr,
    expr: &Expr,
) -> Option<(StaticCallableBinding, LoweredValue)> {
    let result_type = closure_bind_property_return_type(ctx, callee)?;
    let ExprKind::StaticMethodCall { args: bind_args, .. } = &callee.kind else {
        return None;
    };
    let bind_args = &*crate::types::call_args::closure_bind_args_with_object_scope(bind_args);
    let closure_lit = bind_args.first()?;
    let new_this = bind_args.get(1)?.clone();
    // Lower the closure literal to obtain its static binding (function name + captures). The
    // bound property's type reaches the body, so the closure's own `return $this->prop` is
    // lowered against that representation instead of the untyped `Mixed` its `Mixed` `$this`
    // would otherwise infer.
    // In the bind's scope, exactly as the generic `Closure::bind` lowering does: the body's
    // member accesses resolve their visibility against it. Lowered in the enclosing scope,
    // Symfony's `Kernel::registerContainerConfiguration()` binding
    // `fn &() => $this->instanceof` to its loader raised "Cannot access protected property".
    let saved_class = ctx.current_class.clone();
    if let Some(scope) = super::static_method_calls::closure_bind_scope_class(ctx, bind_args) {
        ctx.current_class = Some(scope);
    }
    let original = lower_bound_this_closure_literal(ctx, closure_lit, &result_type);
    ctx.current_class = saved_class;
    let original = original?;
    let Some(StaticCallableBinding::Closure {
        name,
        signature,
        captures,
        return_alias,
        ..
    }) = ctx.take_pending_static_callable_result()
    else {
        return None;
    };
    let forwards_called_class = ctx.current_class.is_some()
        && (ctx.local_slots.contains_key(crate::names::CALLED_CLASS_ID_LOCAL)
            || ctx.local_slots.contains_key("this"));
    let expected_capture_count = 1 + usize::from(forwards_called_class);
    // One more, always LAST: the hidden runtime-scope capture a classless closure that reaches
    // `$this->prop` carries (`closures::closure_needs_runtime_scope_capture`). Refusing it lowered
    // the literal here AND again on the generic path, and the generic copy's `Mixed` result
    // could not alias the typed property.
    let has_scope_capture = captures.len() == expected_capture_count + 1;
    if captures.len() != expected_capture_count && !has_scope_capture {
        return None;
    }
    // Published before the operand roots, so the descriptor this builds is reachable from the
    // unwind chain while those roots are retired and their destructors run.
    let result_staging = prepublish_call_result(ctx, &PhpType::Callable, expr.span);
    let (_, original_owner) = root_owned_call_operand(ctx, original, expr.span);
    let new_this_value = lower_expr(ctx, &new_this);
    let (new_this_value, receiver_owner) = root_owned_call_operand(ctx, new_this_value, expr.span);
    // The scope argument is still a PHP expression, even though this specialization already
    // knows the property layout. Evaluate it once in source order and keep its owner through
    // descriptor construction, just like the receiver argument.
    let mut scope_value = None;
    let scope_owner = bind_args.get(2).and_then(|scope| {
        let value = lower_expr(ctx, scope);
        let (value, owner) = root_owned_call_operand(ctx, value, scope.span);
        scope_value = Some((value, scope.span));
        owner
    });
    // Acquire before boxing so the box owns a reference of its own: the rooted receiver is still
    // owned by its operand-owner slot, which is retired separately below.
    let receiver_for_capture =
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, new_this_value, Some(expr.span));
    // Boxing a value that ALREADY represents as `Mixed` (a nullable `?C` receiver) emits nothing
    // and then releases its source, which would hand the descriptor a reference no box took.
    // Such a receiver is already in the capture's representation, so it is captured as it stands.
    let boxed_this =
        if ctx.builder.value_php_type(receiver_for_capture.value).codegen_repr() == PhpType::Mixed {
            receiver_for_capture
        } else {
            ctx.box_value_as_mixed(receiver_for_capture, PhpType::Mixed, Some(expr.span))
        };
    let mut bound_captures = vec![ClosureCapture {
        value: boxed_this.value,
        by_ref_local: None,
    }];
    bound_captures.extend(captures.into_iter().skip(1));
    // The descriptor is built here rather than by `closure_bind`, so the scope is stamped here:
    // the class id plus one, `0` (unchanged) when no compiled class has the name.
    if has_scope_capture {
        if let Some((scope, span)) = scope_value.filter(|(scope, _)| {
            matches!(
                ctx.builder.value_php_type(scope.value).codegen_repr(),
                PhpType::Str | PhpType::Mixed | PhpType::Union(_) | PhpType::Object(_)
            )
        }) {
            let class_id = ctx.emit_value(
                Op::ClassNameToId,
                vec![scope.value],
                None,
                PhpType::Int,
                Op::ClassNameToId.default_effects(),
                Some(span),
            );
            let one = super::indexed_array_literals::emit_i64_at_span(ctx, 1, span);
            let stamped = ctx.emit_value(
                Op::IAdd,
                vec![class_id.value, one.value],
                None,
                PhpType::Int,
                Op::IAdd.default_effects(),
                Some(span),
            );
            if let Some(last) = bound_captures.last_mut() {
                last.value = stamped.value;
            }
        }
    }
    let bound_operands = bound_captures
        .iter()
        .map(|capture| capture.value)
        .collect();
    let data = ctx.intern_string(&name);
    let bound_descriptor = ctx.emit_value(
        Op::ClosureNew,
        bound_operands,
        Some(Immediate::Data(data)),
        PhpType::Callable,
        Op::ClosureNew.default_effects(),
        Some(expr.span),
    );
    stage_call_result(ctx, result_staging.as_ref(), bound_descriptor, expr.span);
    if let Some(slot) = scope_owner {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    if let Some(slot) = receiver_owner {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    if let Some(slot) = original_owner {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    let bound_descriptor =
        take_prepublished_call_result(ctx, result_staging, bound_descriptor, expr.span);
    let bound = StaticCallableBinding::Closure {
        name,
        signature,
        captures: bound_captures,
        return_alias,
        loop_guarded: false,
        numeric_loop_guarded: false,
    };
    Some((bound, bound_descriptor))
}

/// Returns true when an assignment value is a by-reference `Closure::bind` of the auto-`$this`
/// shape, so the assignment should track the result as a static callable (routing a later
/// `$b()` through the direct-call path that carries the by-reference cell pointer).
///
/// Read-only structural check (no IR emitted) used to set `direct_closure` before lowering.
pub(crate) fn is_bound_closure_assignment_shape(ctx: &LoweringContext<'_, '_>, value: &Expr) -> bool {
    let ExprKind::StaticMethodCall { args, .. } = &value.kind else {
        return false;
    };
    let Some(ExprKind::Closure { by_ref_return, .. }) = args.first().map(|arg| &arg.kind) else {
        return false;
    };
    *by_ref_return && closure_bind_property_return_type(ctx, value).is_some()
}

/// Lowers `$b = Closure::bind(fn &() => $this->prop, $newThis, scope)` for assignment: builds
/// the bound-closure binding, publishes it as the pending static callable so the assignment
/// registers `$b` for later direct `$b()` calls, and returns the BOUND closure descriptor to
/// store in `$b`. Storing the bound descriptor is what keeps a use of `$b` that bypasses the
/// direct-call path (`call_user_func($b)`, a callable argument, a stored callback) running
/// against the same receiver the direct call uses; it also makes `unset($b)` release the
/// receiver, since the descriptor is the sole owner of the boxed `$this`. `None` for any
/// non-matching shape so normal assignment lowering applies.
pub(crate) fn lower_bound_closure_for_assignment(
    ctx: &mut LoweringContext<'_, '_>,
    value: &Expr,
) -> Option<LoweredValue> {
    if !bound_closure_binding_shape_is_supported(ctx, value) {
        return None;
    }
    let (bound, closure_value) = build_bound_closure_binding(ctx, value, value)?;
    ctx.set_pending_static_callable_result(bound);
    Some(closure_value)
}

/// Resolves the statically-known class name of an object expression used as an instance-call
/// receiver, including declared property and chained-call results.
pub(super) fn instance_callable_object_class(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
) -> Option<String> {
    instance_callable_object_class_and_nullability(ctx, object).map(|(class_name, _)| class_name)
}

/// Resolves one instance-call receiver class and whether its expression may produce `null`.
pub(crate) fn instance_callable_object_class_and_nullability(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
) -> Option<(String, bool)> {
    let object_type = match &object.kind {
        ExprKind::Variable(name) => ctx.local_types.get(name).cloned()?,
        ExprKind::This => PhpType::Object(ctx.current_class.clone()?),
        ExprKind::NewObject { class_name, .. } => PhpType::Object(class_name.to_string()),
        ExprKind::NewDynamicObject { fallback_class, .. } => {
            PhpType::Object(fallback_class.to_string())
        }
        ExprKind::FunctionCall { name, .. } => ctx
            .functions
            .get(name.as_str())
            .map(|sig| sig.return_type.clone())?,
        ExprKind::PropertyAccess { object, property } => {
            property_access_expr_type_for_ir(ctx, object, property)?
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            static_property_result_type(ctx, receiver, property, object)
        }
        ExprKind::ArrayAccess { array, .. } => array_access_expr_value_type_for_ir(ctx, array)?,
        ExprKind::NullsafePropertyAccess { object, property } => {
            nullsafe_property_access_expr_type_for_ir(ctx, object, property)?
        }
        ExprKind::MethodCall { object, method, .. } => {
            method_call_expr_type_for_ir(ctx, object, method)?
        }
        ExprKind::NullsafeMethodCall { object, method, .. } => {
            nullsafe_method_call_expr_type_for_ir(ctx, object, method)?
        }
        ExprKind::StaticMethodCall {
            receiver, method, ..
        } => static_method_call_expr_type_for_ir(ctx, receiver, method)?,
        ExprKind::ClosureCall { var, .. } => {
            if let Some(target) = ctx.static_callable_local(var) {
                static_callable_return_type(ctx, &target)
            } else {
                ctx.callable_param_signature(var)?.return_type.clone()
            }
        }
        ExprKind::ExprCall { callee, .. } => {
            if let ExprKind::Closure { return_type: Some(ty), .. } = &callee.kind {
                ctx.type_expr_to_php_type_for_value(ty)
            } else {
                let target = static_callable_binding_for_expr(ctx, callee)?;
                static_callable_return_type(ctx, &target)
            }
        }
        // `($t = $s)->buf` reads through the value the assignment evaluates to.
        ExprKind::Assignment {
            value,
            result_target,
            prelude,
            ..
        } => {
            let result = assignment_result_expr(value, result_target.as_deref(), prelude);
            return instance_callable_object_class_and_nullability(ctx, result);
        }
        // `Enum::Case` is the enum's singleton, exactly as `lower_scoped_constant` lowers it.
        // Without this arm the syntactic fallback guessed `int`, so `Kind::Int->value` in an
        // array literal typed a string-backed value as int and stored its string POINTER
        // (`['integer' => Kind::Int->value]` printed `4321534512`).
        ExprKind::ScopedConstantAccess { receiver, name } => {
            let class_name = super::scoped_values::scoped_constant_receiver_name(ctx, receiver);
            let class_name = class_name.trim_start_matches('\\');
            let is_case = ctx
                .enums
                .get(class_name)
                .is_some_and(|enum_info| enum_info.cases.iter().any(|case| &case.name == name));
            if !is_case {
                return None;
            }
            PhpType::Object(class_name.to_string())
        }
        // `(clone $block)->component()` has the same receiver class as `$block`.
        ExprKind::Clone(inner) => {
            return instance_callable_object_class_and_nullability(ctx, inner);
        }
        _ => infer_expr_type_syntactic(object),
    };
    let (class_name, nullable) = singular_object_class(&object_type)?;
    normalized_class_name(class_name).map(|class_name| (class_name, nullable))
}

/// Trims PHP's optional leading namespace separator from class metadata names.
pub(super) fn normalized_class_name(class_name: &str) -> Option<String> {
    let class_name = class_name.trim_start_matches('\\');
    if class_name.is_empty() {
        None
    } else {
        Some(class_name.to_string())
    }
}

/// Looks up a class name case-insensitively and returns the compiled class it names.
///
/// The written name of a PHPDoc template resolves to the instantiation that owns it
/// (`ClassInfo::owns_php_name`) when no class is compiled under that name.
pub(super) fn lookup_class_name(ctx: &LoweringContext<'_, '_>, requested: &str) -> Option<String> {
    lookup_folded_name(ctx.classes.keys(), requested).or_else(|| {
        let requested = php_symbol_key(requested);
        ctx.classes
            .iter()
            .find(|(_, info)| {
                info.owns_php_name
                    && info.php_name.as_deref().is_some_and(|name| php_symbol_key(name) == requested)
            })
            .map(|(name, _)| name.clone())
    })
}

/// Looks up a PHP function name case-insensitively and returns the canonical candidate.
pub(super) fn lookup_folded_name<'a, I>(names: I, requested: &str) -> Option<String>
where
    I: IntoIterator<Item = &'a String>,
{
    // Folding both sides through `php_symbol_key` allocated a lowercased `String` for EVERY
    // candidate in the table, on every lookup, and this runs against the whole class, function
    // and extern-function tables per string-callable site. The ASCII fold is byte-wise, so the
    // comparison below is the same predicate with nothing allocated.
    names
        .into_iter()
        .find(|candidate| candidate.eq_ignore_ascii_case(requested))
        .cloned()
}

/// Returns the caller-visible signature used to normalize direct call operands.
pub(in crate::ir_lower) fn call_signature(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    prefer_extension_builtin: bool,
) -> Option<FunctionSig> {
    if prefer_extension_builtin {
        return builtin_call_signature(name);
    }
    if let Some(sig) = ctx.functions.get(name) {
        return Some(sig.clone());
    }
    if let Some(sig) = ctx.extern_functions.get(name) {
        return Some(function_sig_from_extern_for_descriptor(sig));
    }
    builtin_call_signature(name)
}

/// Returns true when a call expression's selected callee returns by reference.
///
/// Mirrors the call kinds `lower_ref_assign` accepts (function, method, static method, closure and
/// expression call), so a by-reference `foreach` source can adopt the callee's cell for every one
/// of them instead of only a direct function call. The receiver type is resolved SYNTACTICALLY —
/// no expression is lowered — so this is safe to ask before the source itself is lowered.
pub(in crate::ir_lower) fn call_returns_by_reference(
    ctx: &LoweringContext<'_, '_>,
    source: &Expr,
) -> bool {
    match &source.kind {
        ExprKind::FunctionCall { name, .. } => ctx
            .functions
            .get(name.as_str())
            .is_some_and(|signature| signature.by_ref_return),
        ExprKind::MethodCall { object, method, .. } => {
            let receiver_ty = match &object.kind {
                ExprKind::Variable(name) => ctx.local_type(name),
                _ => infer_expr_type_syntactic(object),
            };
            // Only a concretely-typed receiver selects the direct method lowering that can hand
            // back the callee's reference cell; a dynamic receiver goes through the descriptor
            // invoker, which boxes its result.
            matches!(receiver_ty.codegen_repr(), PhpType::Object(_))
                && method_signature_for_receiver_type(ctx, &receiver_ty, method)
                    .is_some_and(|signature| signature.by_ref_return)
        }
        ExprKind::StaticMethodCall {
            receiver, method, ..
        } => static_method_implementation_signature(ctx, receiver, method)
            .or_else(|| lexical_instance_static_call_signature(ctx, receiver, method))
            .is_some_and(|signature| signature.by_ref_return),
        ExprKind::ClosureCall { var, .. } => ctx
            .static_callable_local(var)
            .is_some_and(|target| static_callable_binding_returns_by_reference(ctx, &target)),
        ExprKind::ExprCall { callee, .. } => match &callee.kind {
            // An immediately-invoked closure literal is directly callable only while it captures
            // nothing by reference; a by-reference capture routes through the descriptor invoker,
            // which boxes its result and cannot transfer a cell.
            ExprKind::Closure {
                by_ref_return,
                capture_refs,
                ..
            } => *by_ref_return && capture_refs.is_empty(),
            ExprKind::Variable(name) => ctx
                .static_callable_local(name)
                .is_some_and(|target| static_callable_binding_returns_by_reference(ctx, &target)),
            _ => false,
        },
        _ => false,
    }
}

/// Returns true when a directly-callable static callable binding transfers a reference cell.
///
/// A binding that lowers through the descriptor invoker (`static_callable_call_lowers_directly`
/// is false) boxes its result, so it cannot satisfy a reference assignment and must stay on the
/// ordinary by-value path rather than reach `lower_ref_assign_call`'s refusal.
fn static_callable_binding_returns_by_reference(
    ctx: &LoweringContext<'_, '_>,
    target: &StaticCallableBinding,
) -> bool {
    if !static_callable_call_lowers_directly(ctx, target) {
        return false;
    }
    match target {
        StaticCallableBinding::UserFunction(name) => ctx
            .functions
            .get(name)
            .is_some_and(|signature| signature.by_ref_return),
        StaticCallableBinding::Closure { signature, .. } => signature.by_ref_return,
        StaticCallableBinding::InstanceMethod { signature, .. } => signature.by_ref_return,
        StaticCallableBinding::StaticMethod { receiver, method } => {
            static_method_implementation_signature(ctx, receiver, method)
                .or_else(|| lexical_instance_static_call_signature(ctx, receiver, method))
                .is_some_and(|signature| signature.by_ref_return)
        }
        StaticCallableBinding::ExternFunction(_)
        | StaticCallableBinding::Builtin(_)
        | StaticCallableBinding::StaticMethodDescriptor { .. } => false,
    }
}

/// Returns whether the active source profile must prefer an elephc extension over a shadow.
pub(super) fn source_prefers_extension_builtin(name: &str) -> bool {
    !crate::strict_php::is_enabled()
        && crate::types::checker::builtins::catalog::strict_php_hidden_builtin_for_profile(
            &php_symbol_key(name.trim_start_matches('\\')),
            true,
        )
}

/// Looks up a PHP builtin call signature using the normalized global builtin name.
pub(super) fn builtin_call_signature(name: &str) -> Option<FunctionSig> {
    crate::types::builtin_call_sig(&php_symbol_key(name.trim_start_matches('\\')))
}

/// Looks up precise first-class builtin metadata using the normalized global builtin name.
pub(super) fn first_class_builtin_signature(name: &str) -> Option<FunctionSig> {
    crate::types::first_class_callable_builtin_sig(&php_symbol_key(name.trim_start_matches('\\')))
}

/// Lowers the arguments of a call through a statically resolved callable value: the checker
/// recorded no argument sites for it, so the scalar-parameter checks decide from the values.
fn lower_callable_value_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    ctx.scalar_guards_unrecorded = true;
    let operands = lower_args_with_signature(ctx, sig, args);
    ctx.scalar_guards_unrecorded = false;
    operands
}
