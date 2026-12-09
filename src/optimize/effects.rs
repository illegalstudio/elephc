//! Purpose:
//! Models expression and statement side effects for optimizer safety decisions.
//! Classifies reads, writes, calls, throws, output, and runtime-state interactions used by DCE and pruning.
//!
//! Called from:
//! - `crate::optimize::prune_constant_control_flow()`
//! - `crate::optimize::eliminate_dead_code()`
//!
//! Key details:
//! - Effects are deliberately conservative; purity must not be claimed for code that can observe or mutate PHP/runtime state.

use super::*;
use super::exception_flow::{active_expr_thrown_types, active_stmt_thrown_types};

mod aliases;
mod calls;

use aliases::apply_stmt_callable_aliases;
pub(super) use calls::{
    builtin_string_param_may_reject,
    callable_alias_effect,
    expr_call_effect,
    function_call_effect,
    instance_property_read_effect,
    instance_method_call_effect,
    instance_method_result_type,
    static_method_result_type,
    static_method_call_effect,
};

/// Returns true when a binary operator can raise a catchable PHP error at runtime.
///
/// PHP 8 arithmetic is not exception-free: `/` and `%` raise `DivisionByZeroError` for a zero
/// divisor, and `<<` / `>>` raise `ArithmeticError` for a negative shift count. Reporting these
/// as pure would let the try/catch DCE pass (`optimize::control::dce::tries`) drop the very
/// `catch` clause that is supposed to observe them. A literal right operand that is provably
/// safe keeps the expression pure so ordinary arithmetic is not pessimized.
fn binary_op_may_throw(op: &BinOp, right: &Expr) -> bool {
    match op {
        BinOp::Div | BinOp::Mod => !matches!(
            &right.kind,
            ExprKind::IntLiteral(value) if *value != 0
        ) && !matches!(
            &right.kind,
            ExprKind::FloatLiteral(value) if *value != 0.0
        ),
        BinOp::ShiftLeft | BinOp::ShiftRight => !matches!(
            &right.kind,
            ExprKind::IntLiteral(value) if *value >= 0
        ),
        _ => false,
    }
}

/// Excludes literal scalar operands while retaining operations that can dispatch object handlers.
pub(super) fn internal_arithmetic_candidate(left: &Expr, op: &BinOp, right: &Expr) -> bool {
    matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow)
        && (!literal_scalar_operand(left) || !literal_scalar_operand(right))
}

/// Literal scalars cannot contain an internal object value hidden behind a variable or call.
pub(super) fn literal_scalar_operand(expr: &Expr) -> bool {
    matches!(expr.kind, ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
        | ExprKind::StringLiteral(_) | ExprKind::BoolLiteral(_) | ExprKind::Null)
}

/// Reads the no-interpreter capability flag installed for callable summaries and DCE.
fn internal_object_operators_available() -> bool {
    with_active_instance_dispatch_metadata(|metadata| metadata.is_some_and(|metadata| metadata.has_internal_object_operators))
}

/// Native boolean and array conversions can reject a SimpleXML object without a node.
pub(super) fn internal_conversion_may_throw(expr: &Expr) -> bool {
    internal_object_operators_available() && !literal_scalar_operand(expr)
}

/// Includes the implicit native conversion performed when evaluating a condition.
fn condition_effect(expr: &Expr) -> Effect {
    let effect = expr_effect(expr);
    if internal_conversion_may_throw(expr) { effect.with_may_throw() } else { effect }
}

/// Unknown string-cast operands may be NaN or dispatch a PHP conversion callback.
fn string_cast_effect(expr: &Expr) -> Effect {
    let effect = expr_effect(expr);
    let can_warn = match &expr.kind {
        ExprKind::FloatLiteral(value) => value.is_nan(),
        ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null => false,
        _ => true,
    };
    if can_warn {
        effect.with_side_effects().with_may_throw().with_writes_globals()
    } else { effect }
}

/// Returns true if any statement in `stmts` may throw, including implicit destruction.
pub(super) fn block_may_throw(stmts: &[Stmt]) -> bool {
    block_effect(stmts).may_throw
        || stmts
            .iter()
            .any(|stmt| !active_stmt_thrown_types(stmt).is_empty())
}

/// Adds the `TypeError` a declared scalar local raises when a stored value fails its binding.
///
/// The checker records such a stored value's span (or an `int` local's `++`/`--`) among the
/// runtime-checked sites (`Checker::bind_declared_scalar_local`); EIR lowering checks it with
/// the scalar parameter rule. Without this, a `try` around the store looked unable to throw.
pub(super) fn typed_local_store_effect(value: &Expr, effect: Effect) -> Effect {
    if super::binding_decisions::is_scalar_guard_site(value.span) {
        effect.with_may_throw()
    } else { effect }
}

/// Returns true if `stmt` may throw, including a destructor run by implicit retirement.
pub(super) fn stmt_may_throw(stmt: &Stmt) -> bool {
    stmt_effect(stmt).may_throw || !active_stmt_thrown_types(stmt).is_empty()
}

/// Computes the combined `Effect` for a single statement, including all nested expressions.
/// Covers all `StmtKind` variants, classifying reads, writes, calls, throws, output, and runtime-state interactions.
pub(super) fn stmt_effect(stmt: &Stmt) -> Effect {
    match &stmt.kind {
        StmtKind::Synthetic(stmts) => block_effect(stmts),
        StmtKind::IncludeOnceMark { .. } => Effect::PURE.with_side_effects(),
        StmtKind::IncludeOnceGuard { body, .. } => block_effect(body).with_side_effects(),
        StmtKind::Echo(expr) => output_effect(expr_effect(expr)),
        StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
            => expr_effect(expr),
        StmtKind::Return(Some(expr)) => {
            let effect = expr_effect(expr);
            if super::return_boundaries::active_return_boundary_may_throw(expr) {
                effect.with_may_throw()
            } else { effect }
        }
        StmtKind::Throw(expr) => expr_effect(expr).with_side_effects().with_may_throw(),
        StmtKind::Assign { name, value }
        | StmtKind::TypedAssign { name, value, .. } => {
            let effect = typed_local_store_effect(value, expr_effect(value).with_side_effects());
            if is_reference_volatile(name) {
                // A property-backed alias can validate or invoke Stringable callbacks.
                effect.with_may_throw().with_writes_globals()
            } else { effect }
        }
        StmtKind::StaticPropertyAssign { value, .. } => expr_effect(value)
            .with_side_effects().with_may_throw().with_writes_globals(),
        // The source can call PHP or resolve a property, and rebinding can retire a target
        // whose destructor throws or changes globals. Keep the enclosing exception boundary.
        StmtKind::RefAssign { source, .. } => expr_effect(source)
            .with_side_effects()
            .with_may_throw()
            .with_writes_globals(),
        StmtKind::ArrayPush { value, .. } | StmtKind::StaticPropertyArrayPush { value, .. } => {
            expr_effect(value).with_side_effects().with_may_throw()
        }
        // `$GLOBALS['name'] = …` writes the program-global `name` (the lowering routes it to
        // `StoreGlobal`), so a function containing it must be flagged as a global writer —
        // that is what lets the top-level `writes_globals` guard invalidate every local.
        StmtKind::ArrayAssign { array, index, value } if array == "GLOBALS" => {
            expr_effect(index)
                .combine(expr_effect(value))
                .with_side_effects()
                .with_may_throw()
                .with_writes_globals()
        }
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::PropertyArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            expr_effect(index)
                .combine(expr_effect(value))
                .with_side_effects()
                .with_may_throw()
        }
        StmtKind::StaticPropertyElementRefAssign { index, source, .. } => {
            expr_effect(index)
                .combine(expr_effect(source))
                .with_side_effects()
                .with_may_throw()
        }
        StmtKind::DynamicStaticPropertyWrite {
            property,
            index,
            value,
            ..
        } => {
            let mut effect = expr_effect(property).combine(expr_effect(value));
            if let Some(index) = index {
                effect = effect.combine(expr_effect(index));
            }
            effect.with_side_effects().with_may_throw()
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_effect(target)
                .combine(expr_effect(value))
                .with_side_effects()
                .with_may_throw()
        }
        StmtKind::PropertyAssign { object, value, .. } => {
            expr_effect(object)
                .combine(expr_effect(value))
                .with_side_effects()
                .with_may_throw()
        }
        StmtKind::PropertyRefAssign { object, source, .. } => {
            expr_effect(object)
                .combine(expr_effect(source))
                .with_side_effects()
                .with_may_throw()
        }
        StmtKind::PropertyArrayPush { object, value, .. } => {
            expr_effect(object)
                .combine(expr_effect(value))
                .with_side_effects()
                .with_may_throw()
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => condition_effect(condition)
            .combine(block_effect(then_body))
            .combine(combine_effects(
                elseif_clauses.iter().map(|(condition, body)| {
                    condition_effect(condition).combine(block_effect(body))
                }),
            ))
            .combine(
                else_body
                    .as_ref()
                    .map(|body| block_effect(body))
                    .unwrap_or(Effect::PURE),
            ),
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => block_effect(then_body).combine(
            else_body
                .as_ref()
                .map(|body| block_effect(body))
                .unwrap_or(Effect::PURE),
        ),
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            condition_effect(condition).combine(block_effect(body))
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => init
            .as_ref()
            .map(|stmt| stmt_effect(stmt))
            .unwrap_or(Effect::PURE)
            .combine(
                condition
                    .as_ref()
                    .map(condition_effect)
                    .unwrap_or(Effect::PURE),
            )
            .combine(
                update
                    .as_ref()
                    .map(|stmt| stmt_effect(stmt))
                    .unwrap_or(Effect::PURE),
            )
            .combine(block_effect(body)),
        StmtKind::Foreach { array, body, .. } => expr_effect(array)
            .combine(block_effect(body))
            .with_side_effects(),
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => expr_effect(subject).combine(combine_effects(cases.iter().map(|(patterns, body)| {
            combine_effects(patterns.iter().map(expr_effect)).combine(block_effect(body))
        })))
        // Case comparison can convert an object and run a PHP warning handler.
        .with_side_effects().with_may_throw().with_writes_globals()
        .combine(
            default
                .as_ref()
                .map(|body| block_effect(body))
                .unwrap_or(Effect::PURE),
        ),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => block_effect(try_body)
            .combine(combine_effects(
                catches.iter().map(|catch| block_effect(&catch.body)),
            ))
            .combine(
                finally_body
                    .as_ref()
                    .map(|body| block_effect(body))
                    .unwrap_or(Effect::PURE),
            ),
        StmtKind::NamespaceBlock { body, .. } => block_effect(body),
        // Declaring `global` conservatively counts as writing global storage
        // (a declaration almost always precedes a write). The bit stays out of
        // `is_observable`, so the declaration itself remains removable.
        StmtKind::Global { .. } => Effect::PURE.with_writes_globals(),
        StmtKind::FunctionDecl { .. }
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::ClassDecl { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::TraitDecl { .. }
        | StmtKind::Return(None)
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => Effect::PURE,
        StmtKind::ClassLikeActivate { .. } => Effect::PURE.with_side_effects().with_may_throw().with_writes_globals(),
        StmtKind::FunctionVariantGroup { .. } => Effect::PURE,
        StmtKind::FunctionVariantMark { .. } => Effect::PURE.with_side_effects(),
        StmtKind::Include { .. } => Effect::PURE.with_side_effects().with_may_throw(),
    }
}

/// Returns true if `expr` may produce observable side effects, including a throw raised while
/// retiring the value it materializes.
///
/// The coarse effect model describes evaluation itself. During DCE, the active exception-flow
/// analysis additionally describes implicit destructor execution at the discard site. Keeping
/// both terms here prevents a pure closure invocation from disappearing before catch routing can
/// observe that retiring its captures or bound receiver may throw.
pub(super) fn expr_is_observable(expr: &Expr) -> bool {
    expr_effect(expr).is_observable() || !active_expr_thrown_types(expr).is_empty()
}

/// The effect of the runtime scalar-parameter checks the checker recorded for a call's
/// arguments: besides throwing `TypeError`, an `int` binding can raise the precision
/// deprecation, which runs the user error handler, and a `string` binding converts a
/// `Stringable` through `__toString()`, so the binding itself can write globals before the
/// callee runs, even when the callee is pure.
pub(super) fn scalar_guard_effect(args: &[Expr]) -> Effect {
    if super::binding_decisions::call_has_scalar_guard_arg(args) {
        scalar_binding_guard_effect()
    } else {
        Effect::PURE
    }
}

/// What a runtime scalar-parameter check can do while it binds one value: throw `TypeError`,
/// run the user error handler (the `int` precision deprecation) or a `Stringable`'s
/// `__toString()`, either of which can write globals. Shared by direct calls, calls through
/// a callable value and the callbacks a builtin invokes.
pub(super) fn scalar_binding_guard_effect() -> Effect {
    Effect::PURE.with_side_effects().with_may_throw().with_writes_globals()
}

/// The binding effect of calling `callable` with arguments: the runtime callable invoker
/// checks a value bound to a declared scalar parameter (see [`scalar_binding_guard_effect`]).
/// A scalar literal is no exception: a callable selected at run time receives it boxed, so
/// `$f(1.5)` for `fn(int $n)` raises the precision deprecation (whose handler can write
/// globals or throw), and under `strict_types=1` `$f(1)` for `fn(string $s)` throws.
///
/// A variable that holds a tracked callable alias already carries its targets' binding effect
/// (`aliases::callable_alias_from_expr`); an untracked one binds conservatively.
pub(super) fn callable_value_binding_effect(callable: &Expr, args: &[Expr]) -> Effect {
    let tracked_alias = matches!(callable.kind, ExprKind::Variable(_))
        && aliases::callable_alias_from_expr(callable).is_some();
    if !args.is_empty() && !tracked_alias && calls::callback_binding_may_throw(callable) {
        scalar_binding_guard_effect()
    } else {
        Effect::PURE
    }
}

/// Computes the combined `Effect` for an expression, including all sub-expressions and call effects.
/// Covers all `ExprKind` variants, classifying reads, writes, calls, throws, output, and runtime-state interactions.
/// For `MagicConstant`, returns `unreachable!` because they must be lowered before optimizer passes.
pub(super) fn expr_effect(expr: &Expr) -> Effect {
    match &expr.kind {
        ExprKind::Runtime(_) => Effect::PURE.with_side_effects().with_may_throw().with_writes_globals(),
        ExprKind::Reference(inner) => expr_effect(inner),
        // `IncludeValue` is a transient parser node fully expanded by the resolver;
        // it can never reach this pass.
        ExprKind::IncludeValue { .. } => unreachable!(
            "ExprKind::IncludeValue must be expanded by the resolver"
        ),
        // A read may throw `Undefined constant` unless the catalog defines the name here: a name
        // restricted to other platforms (`PHP_WINDOWS_VERSION_*`) or one nothing defines throws,
        // so a `try` around it keeps its catch and a bare `FOO;` statement stays. A user constant
        // with a literal value was folded away before this pass, so little else is left here.
        ExprKind::ConstRef(name)
            if crate::types::predefined_constants::target_restricted_type(name.as_str())
                .is_some()
                || !crate::types::predefined_constants::is_registered_constant(name.as_str()) =>
        {
            Effect::PURE.with_may_throw()
        }
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::This => Effect::PURE,
        // A deprecated constant read raises E_DEPRECATED, which reaches the user error handler
        // (output, globals, a throw), so it must survive like a call. Profiles that do not
        // deprecate it only lose a dead-read elimination.
        ExprKind::ConstRef(name) => {
            if elephc_builtin_contract::global_constant_deprecation(name.as_str()).is_some() {
                Effect::PURE.with_side_effects().with_may_throw().with_writes_globals()
            } else {
                Effect::PURE
            }
        }
        ExprKind::Negate(inner) | ExprKind::BitNot(inner) => {
            let effect = expr_effect(inner);
            if internal_object_operators_available() && !literal_scalar_operand(inner) {
                effect.with_may_throw()
            } else { effect }
        }
        ExprKind::Not(inner)
        | ExprKind::Cast { target: CastType::Bool | CastType::Array, expr: inner } => condition_effect(inner),
        ExprKind::Cast { target: CastType::String, expr: inner } => string_cast_effect(inner),
        ExprKind::ErrorSuppress(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. } => expr_effect(inner),
        ExprKind::Spread(inner) => {
            let evaluated = expr_effect(inner);
            if matches!(inner.kind, ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_)) {
                evaluated
            } else {
                // Dynamic unpacking validates the source and may enter iterator code.
                evaluated.with_side_effects().with_may_throw().with_writes_globals()
            }
        }
        ExprKind::Print(inner) => output_effect(expr_effect(inner)),
        ExprKind::Clone(inner) => expr_effect(inner)
            .with_side_effects()
            .with_may_throw(),
        ExprKind::BinaryOp { left, op, right } => {
            let operands = expr_effect(left).combine(expr_effect(right));
            if matches!(op, BinOp::Eq | BinOp::NotEq)
                && (!literal_scalar_operand(left) || !literal_scalar_operand(right))
            {
                // Object-to-number warnings can call a handler that mutates globals or throws.
                operands.with_side_effects().with_may_throw().with_writes_globals()
            } else if binary_op_may_throw(op, right)
                || (internal_object_operators_available() && internal_arithmetic_candidate(left, op, right))
                || (matches!(op, BinOp::And | BinOp::Or | BinOp::Xor)
                    && (internal_conversion_may_throw(left) || internal_conversion_may_throw(right))) {
                operands.with_may_throw()
            } else {
                operands
            }
        }
        ExprKind::InstanceOf { value, target } => {
            expr_effect(value).combine(instanceof_target_effect(target))
        }
        ExprKind::Throw(inner) => expr_effect(inner).with_side_effects().with_may_throw(),
        ExprKind::NullCoalesce { value, default } => expr_effect(value).combine(expr_effect(default)),
        ExprKind::Pipe { value, callable } => expr_effect(value)
            .combine(expr_effect(callable))
            .combine(expr_call_effect(callable))
            .combine(callable_value_binding_effect(callable, std::slice::from_ref(value.as_ref()))),
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => block_effect(prelude)
            .combine(expr_effect(target))
            .combine(typed_local_store_effect(value, expr_effect(value)))
            .combine(
                result_target
                    .as_deref()
                    .map(expr_effect)
                    .unwrap_or(Effect::PURE),
            )
            .combine(if matches!(&target.kind, ExprKind::Variable(name) if is_reference_volatile(name)) {
                Effect::PURE.with_may_throw().with_writes_globals()
            } else { Effect::PURE })
            .with_side_effects(),
        ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => {
            // A declared `int` local refuses an overflowed step (the checker records it).
            let effect = typed_local_store_effect(expr, Effect::PURE.with_side_effects());
            if is_reference_volatile(name) {
                effect.with_may_throw().with_writes_globals()
            } else { effect }
        }
        ExprKind::FunctionCall { name, args } => combine_effects(args.iter().map(expr_effect))
            .combine(function_call_effect(name.as_str(), args))
            .combine(scalar_guard_effect(args)),
        ExprKind::ClosureCall { var, args } => combine_effects(args.iter().map(expr_effect))
            .combine(callable_alias_effect(var))
            .combine(scalar_guard_effect(args))
            .combine(callable_value_binding_effect(&Expr::var(var), args)),
        ExprKind::ExprCall { callee, args } => expr_effect(callee)
            .combine(combine_effects(args.iter().map(expr_effect)))
            .combine(match &callee.kind {
                // `(strlen(...))("abc")`: the call's own arguments are known, and a builtin's
                // effects depend on them (`strlen` of a string is pure, of an unknown type can
                // coerce and throw), so resolve it like a direct call instead of with no arguments.
                ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
                    function_call_effect(name.as_str(), args)
                }
                _ => expr_call_effect(callee),
            })
            .combine(scalar_guard_effect(args))
            .combine(callable_value_binding_effect(callee, args)),
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => expr_effect(object)
            .combine(expr_effect(method))
            .combine(combine_effects(args.iter().map(expr_effect)))
            .combine(match &method.kind {
                ExprKind::StringLiteral(method) => {
                    instance_method_call_effect(object, method)
                }
                _ => Effect::PURE
                    .with_side_effects()
                    .with_may_throw()
                    .with_writes_globals(),
            }),
        ExprKind::NewObject { args, .. } | ExprKind::NewGeneric { args, .. } => {
            combine_effects(args.iter().map(expr_effect))
                .with_side_effects()
                .with_may_throw()
        }
        ExprKind::NewDynamic { name_expr, args } => expr_effect(name_expr)
            .combine(combine_effects(args.iter().map(expr_effect)))
            .with_side_effects()
            .with_may_throw(),
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => expr_effect(class_name)
            .combine(combine_effects(args.iter().map(expr_effect)))
            .with_side_effects()
            .with_may_throw(),
        ExprKind::MethodCall { object, method, args } => expr_effect(object)
            .combine(combine_effects(args.iter().map(expr_effect)))
            .combine(instance_method_call_effect(object, method))
            .combine(scalar_guard_effect(args)),
        ExprKind::NullsafeMethodCall {
            object,
            method,
            args,
        } => expr_effect(object)
            .combine(combine_effects(args.iter().map(expr_effect)))
            .combine(instance_method_call_effect(object, method))
            .combine(scalar_guard_effect(args)),
        ExprKind::StaticMethodCall {
            receiver,
            method,
            args,
        } => combine_effects(args.iter().map(expr_effect))
            .combine(static_method_call_effect(receiver, method))
            .combine(scalar_guard_effect(args)),
        ExprKind::ArrayLiteral(items) => combine_effects(items.iter().map(expr_effect)),
        ExprKind::ArrayLiteralAssoc(items) => combine_effects(
            items
                .iter()
                .map(|(key, value)| expr_effect(key).combine(expr_effect(value))),
        ),
        ExprKind::ArrayReference(value) => expr_effect(value).with_side_effects(),
        ExprKind::ArrayLiteralMixed(entries) => {
            let effect = combine_effects(
                entries
                    .iter()
                    .flat_map(|entry| entry.exprs())
                    .map(expr_effect),
            )
            .with_may_throw();
            // Exposing a variable as a reference makes later writes observable through the
            // array, so the literal must never be treated as removable.
            if entries.iter().any(|entry| entry.is_reference()) {
                effect.with_side_effects()
            } else {
                effect
            }
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => expr_effect(subject)
            .combine(combine_effects(arms.iter().map(|(patterns, value)| {
                combine_effects(patterns.iter().map(expr_effect)).combine(expr_effect(value))
            })))
            .combine(
                default
                    .as_ref()
                    .map(|expr| expr_effect(expr))
                    .unwrap_or(Effect::PURE),
            ),
        ExprKind::ArrayAccess { array, index } => {
            let evaluated = expr_effect(array).combine(expr_effect(index));
            if super::binding_decisions::is_buffer_read_site(expr.span) {
                // Keep bounds failures observable, but only operand evaluation can
                // invoke user code. Native buffer reads do not emit PHP warnings.
                return evaluated.with_side_effects().with_may_throw();
            }
            match statically_known_array_read(array, index) {
                Some(true) => evaluated,
                Some(false) | None => evaluated.with_side_effects().with_may_throw().with_writes_globals(),
            }
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => condition_effect(condition)
            .combine(expr_effect(then_expr))
            .combine(expr_effect(else_expr)),
        ExprKind::ShortTernary { value, default } => {
            condition_effect(value).combine(expr_effect(default))
        }
        ExprKind::Closure { .. } => Effect::PURE,
        ExprKind::NamedArg { value, .. } => expr_effect(value),
        ExprKind::PropertyAccess { object, property }
        | ExprKind::NullsafePropertyAccess { object, property } => expr_effect(object)
            .combine(instance_property_read_effect(object, property)),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => expr_effect(object)
            .combine(expr_effect(property))
            .combine(match &property.kind {
                ExprKind::StringLiteral(property) => {
                    instance_property_read_effect(object, property)
                }
                _ => Effect::PURE
                    .with_side_effects()
                    .with_may_throw()
                    .with_writes_globals(),
            }),
        ExprKind::StaticPropertyAccess { .. } => Effect::PURE.with_may_throw(),
        ExprKind::DynamicStaticPropertyAccess { property, .. } => {
            expr_effect(property).with_may_throw()
        }
        ExprKind::FirstClassCallable(target) => callable_target_effect(target),
        ExprKind::BufferNew { len, .. } => expr_effect(len).with_side_effects(),
        ExprKind::ScopedConstantAccess { name, .. }
            if elephc_builtin_contract::is_deprecated_class_constant_name(name)
                || super::class_constant_may_deprecate(name) =>
        {
            Effect::PURE.with_side_effects().with_may_throw().with_writes_globals()
        }
        ExprKind::ScopedConstantAccess { receiver, name } if match receiver {
            crate::parser::ast::StaticReceiver::Named(class) => super::class_constant_is_undeclared(Some(class.as_str()), name),
            crate::parser::ast::StaticReceiver::Self_ | crate::parser::ast::StaticReceiver::Static | crate::parser::ast::StaticReceiver::Parent => {
                super::class_constant_is_undeclared(None, name)
            }
            _ => false,
        } =>
        {
            Effect::PURE.with_may_throw()
        }
        ExprKind::ClassConstant { .. } | ExprKind::ScopedConstantAccess { .. } => Effect::PURE,
        ExprKind::DynamicScopedConstantAccess { receiver, .. } => {
            expr_effect(receiver).with_may_throw()
        }
        // `$value::class` throws a TypeError for a non-object: `Cannot use "::class" on null`
        // for a nullable or `mixed` receiver, and an implicit string or array callable held in
        // a `callable` slot.
        ExprKind::ObjectClassName { object } => expr_effect(object).with_may_throw(),
        ExprKind::NewScopedObject { args, .. } => combine_effects(args.iter().map(expr_effect))
            .with_side_effects()
            .with_may_throw(),
        ExprKind::Yield { key, value } => {
            let mut e = Effect::PURE.with_side_effects().with_may_throw();
            if let Some(k) = key {
                e = e.combine(expr_effect(k));
            }
            if let Some(v) = value {
                e = e.combine(expr_effect(v));
            }
            e
        }
        ExprKind::YieldFrom(inner) => expr_effect(inner)
            .with_side_effects()
            .with_may_throw(),
        ExprKind::MagicConstant(_) => {
            unreachable!("MagicConstant must be lowered before optimizer passes")
        }
    }
}

/// Returns whether a literal container read is statically in bounds/present.
///
/// `Some(true)` is a warning-free read, `Some(false)` is a known missing offset that can warn
/// but cannot throw, and `None` means runtime type/key behavior remains dynamic.
pub(super) fn statically_known_array_read(array: &Expr, index: &Expr) -> Option<bool> {
    match (&array.kind, &index.kind) {
        (ExprKind::ArrayLiteral(items), ExprKind::IntLiteral(index))
            if items
                .iter()
                .all(|item| !matches!(item.kind, ExprKind::Spread(_))) =>
        {
            let len = i64::try_from(items.len()).ok()?;
            Some(*index >= 0 && *index < len)
        }
        (ExprKind::ArrayLiteralAssoc(items), ExprKind::IntLiteral(index)) => {
            Some(
                items
                    .iter()
                    .any(|(key, _)| matches!(key.kind, ExprKind::IntLiteral(key) if key == *index)),
            )
        }
        (ExprKind::ArrayLiteralAssoc(items), ExprKind::StringLiteral(index)) => {
            Some(
                items.iter().any(
                    |(key, _)| matches!(&key.kind, ExprKind::StringLiteral(key) if key == index),
                ),
            )
        }
        (ExprKind::StringLiteral(value), ExprKind::IntLiteral(index)) => {
            let len = i64::try_from(value.len()).ok()?;
            Some((*index >= 0 && *index < len) || (*index < 0 && -*index <= len))
        }
        _ => None,
    }
}

/// Returns the effect for the target of an `InstanceOf` expression.
/// Name targets are pure; expression targets require recursive `expr_effect` analysis.
fn instanceof_target_effect(target: &InstanceOfTarget) -> Effect {
    match target {
        InstanceOfTarget::Name(_) => Effect::PURE,
        InstanceOfTarget::Generic(_) => Effect::PURE,
        InstanceOfTarget::Expr(expr) => expr_effect(expr).with_may_throw(),
    }
}

/// Computes the combined `Effect` for a block of statements, short-circuiting on non-falling terminators.
/// Tracks callable aliases across statements to correctly model closure captures and callable aliases.
/// Stops accumulating effects when a `return`/`break`/`continue`/`throw` is encountered.
pub(super) fn block_effect(stmts: &[Stmt]) -> Effect {
    let mut aliases = current_callable_alias_effects();
    let mut effect = Effect::PURE;
    for stmt in stmts {
        let stmt_effect = with_callable_alias_effects(aliases.clone(), || stmt_effect(stmt));
        effect = effect.combine(stmt_effect);
        apply_stmt_callable_aliases(stmt, &mut aliases);
        if !matches!(stmt_terminal_effect(stmt), TerminalEffect::FallsThrough) {
            break;
        }
    }
    effect
}

/// Combines an arbitrary iterator of `Effect` values into a single `Effect` by folding with `combine`.
/// Returns `Effect::PURE` when the iterator is empty.
pub(super) fn combine_effects(effects: impl IntoIterator<Item = Effect>) -> Effect {
    effects
        .into_iter()
        .fold(Effect::PURE, |acc, effect| acc.combine(effect))
}

/// Adds output side effects and only the callbacks available in the current host profile.
fn output_effect(effect: Effect) -> Effect {
    let effect = effect.with_side_effects();
    if output::output_may_throw() { effect.with_may_throw() } else { effect }
}

/// Returns the user class-constant names whose initializer may read a deprecated constant when
/// php-src first evaluates it: directly, or through another such constant. Names are compared
/// without their class, which only costs dead-read eliminations of unrelated same-named
/// constants.
pub(super) fn deprecation_reading_class_constants(program: &[Stmt]) -> HashSet<String> {
    let mut constants: Vec<(String, Expr)> = Vec::new();
    collect_class_constants(program, &mut constants);
    let mut reading: HashSet<String> = HashSet::default();
    loop {
        let before = reading.len();
        for (name, value) in &constants {
            if !reading.contains(name) && initializer_may_deprecate(value, &reading) {
                reading.insert(name.clone());
            }
        }
        if reading.len() == before {
            return reading;
        }
    }
}

/// Collects every user class constant and enum case name, plus a `\0class:<lowercase name>`
/// marker for each declared class-like, so the effect model can tell a read of a constant
/// nothing declares (an `Error` at run time) from an ordinary pure read.
pub(super) fn declared_class_constant_names(program: &[Stmt]) -> HashSet<String> {
    let mut names: HashSet<String> = HashSet::default();
    collect_declared_names(program, &mut names);
    names
}

/// Walks the declarations of `program`, recording constant, case and class names.
fn collect_declared_names(program: &[Stmt], out: &mut HashSet<String>) {
    for statement in program {
        match &statement.kind {
            StmtKind::ClassDecl { name, constants, .. }
            | StmtKind::InterfaceDecl { name, constants, .. }
            | StmtKind::TraitDecl { name, constants, .. } => {
                out.insert(format!("\0class:{}", name.to_ascii_lowercase()));
                out.extend(constants.iter().map(|constant| constant.name.clone()));
            }
            StmtKind::EnumDecl { name, constants, cases, .. } => {
                out.insert(format!("\0class:{}", name.to_ascii_lowercase()));
                out.extend(constants.iter().map(|constant| constant.name.clone()));
                out.extend(cases.iter().map(|case| case.name.clone()));
            }
            StmtKind::NamespaceBlock { body, .. } => collect_declared_names(body, out),
            _ => {}
        }
    }
}

/// Collects every class, interface, trait, and enum constant declared in `program`.
fn collect_class_constants(program: &[Stmt], out: &mut Vec<(String, Expr)>) {
    for statement in program {
        match &statement.kind {
            StmtKind::ClassDecl { constants, .. }
            | StmtKind::InterfaceDecl { constants, .. }
            | StmtKind::TraitDecl { constants, .. }
            | StmtKind::EnumDecl { constants, .. } => {
                out.extend(constants.iter().map(|constant| (constant.name.clone(), constant.value.clone())));
            }
            StmtKind::NamespaceBlock { body, .. } => collect_class_constants(body, out),
            _ => {}
        }
    }
}

/// Reports whether a constant initializer reads a deprecated global or builtin class constant,
/// or a user class constant already known to.
fn initializer_may_deprecate(expr: &Expr, reading: &HashSet<String>) -> bool {
    let mut found = false;
    crate::ir_lower::visit_constant_reads(expr, &mut |read| match &read.kind {
        ExprKind::ConstRef(name) => {
            found |= elephc_builtin_contract::global_constant_deprecation(name.as_str()).is_some();
        }
        ExprKind::ScopedConstantAccess { name, .. } => {
            found |= elephc_builtin_contract::is_deprecated_class_constant_name(name) || reading.contains(name);
        }
        _ => {}
    });
    found
}
