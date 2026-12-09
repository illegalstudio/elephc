//! Purpose:
//! First-class callable creation, buffers, and scoped constant lowering.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.
//! - A scoped read that resolves to a deprecated builtin constant raises `E_DEPRECATED`;
//!   `static::` decides it per called class.

use super::*;
use crate::ir_lower::ownership;

/// Lowers first-class callable creation.
pub(super) fn lower_first_class_callable(ctx: &mut LoweringContext<'_, '_>, target: &CallableTarget, expr: &Expr) -> LoweredValue {
    // A static method of a class a build without the interpreter can never have (the checker accepted it on the
    // same rule): php raises `Class "X" not found` when the callable is created. The callable
    // that follows is unreachable and only keeps the expression's `Closure` storage typed.
    if let CallableTarget::StaticMethod {
        receiver: crate::parser::ast::StaticReceiver::Named(class_name),
        ..
    } = target
    {
        if crate::no_interpreter::class_is_absent(class_name.as_str(), |name| {
            ctx.classes.contains_key(name)
                || ctx.interfaces.contains_key(name)
                || ctx.enums.contains_key(name)
        }) {
            let raised = super::late_bound_call::lower_no_interpreter_class_not_found(
                ctx,
                class_name.as_str(),
                expr,
            );
            crate::ir_lower::ownership::release_if_owned(ctx, raised, Some(expr.span));
            let placeholder = CallableTarget::Function(crate::names::Name::from_parts(
                crate::names::NameKind::FullyQualified,
                vec!["strlen".to_string()],
            ));
            return lower_first_class_callable(ctx, &placeholder, expr);
        }
    }
    if let CallableTarget::Function(name) = target {
        super::late_bound_call::guard_runtime_function_binding(ctx, name.as_str(), expr);
    }
    lower_callable_descriptor(ctx, target, expr, Op::FirstClassCallableNew)
}

/// Lowers an implicit string callable (`'strlen'`, `'Cls::m'`) without creating PHP Closure
/// identity.
pub(super) fn lower_callable_value(ctx: &mut LoweringContext<'_, '_>, target: &CallableTarget, expr: &Expr) -> LoweredValue {
    lower_callable_descriptor(ctx, target, expr, Op::CallableValueNew)
}

/// Lowers an implicit array callable (`[$obj, 'm']`, `['Cls', 'm']`) without creating PHP
/// Closure identity; the descriptor remembers that PHP sees an array.
pub(super) fn lower_callable_array_value(ctx: &mut LoweringContext<'_, '_>, target: &CallableTarget, expr: &Expr) -> LoweredValue {
    lower_callable_descriptor(ctx, target, expr, Op::CallableArrayNew)
}

/// Shares invocation metadata while preserving whether the source created a PHP object.
fn lower_callable_descriptor(ctx: &mut LoweringContext<'_, '_>, target: &CallableTarget, expr: &Expr, op: Op) -> LoweredValue {
    if let CallableTarget::Method { object, method } = target {
        let receiver = lower_expr(ctx, object);
        if op == Op::FirstClassCallableNew && method == "__invoke" {
            let receiver_type = ctx.builder.value_php_type(receiver.value).codegen_repr();
            if receiver_type == PhpType::Callable {
                return receiver;
            }
            if matches!(
                receiver_type,
                PhpType::Mixed
                    | PhpType::Union(_)
                    | PhpType::Str
                    | PhpType::Array(_)
                    | PhpType::Object(_)
            ) {
                // The descriptor is fresh and retains its receiver, so its consumer owns it:
                // left borrowed, `$o->__invoke(...)` leaked the 96-byte descriptor and one
                // receiver reference per evaluation.
                let normalized = ctx.emit_owned_value(
                    Op::NormalizeCallable,
                    vec![receiver.value],
                    None,
                    PhpType::Callable,
                    Op::NormalizeCallable.default_effects(),
                    Some(expr.span),
                );
                if ctx.value_is_owning_temporary(receiver) {
                    ownership::release_if_owned(ctx, receiver, Some(expr.span));
                }
                return normalized;
            }
        }
        return lower_instance_callable_descriptor(ctx, receiver, method, expr.span, op);
    }
    let data = ctx.intern_string(&callable_target_name(target));
    ctx.emit_value(
        op,
        Vec::new(),
        Some(Immediate::ProfiledData {
            data,
            strict_php: crate::strict_php::is_enabled(),
        }),
        PhpType::Callable,
        op.default_effects(),
        Some(expr.span),
    )
}

/// Captures an already evaluated method receiver without replaying its source expression.
pub(super) fn lower_instance_callable_from_receiver(
    ctx: &mut LoweringContext<'_, '_>, receiver: LoweredValue, method: &str, span: crate::span::Span,
) -> LoweredValue {
    lower_instance_callable_descriptor(ctx, receiver, method, span, Op::FirstClassCallableNew)
}

/// Captures the receiver once for either a PHP Closure or an internal callable value.
fn lower_instance_callable_descriptor(
    ctx: &mut LoweringContext<'_, '_>, receiver: LoweredValue, method: &str, span: crate::span::Span, op: Op,
) -> LoweredValue {
    let data = ctx.intern_string(&format!("object::{method}"));
    ctx.emit_value(
        op, vec![receiver.value],
        Some(Immediate::ProfiledData { data, strict_php: crate::strict_php::is_enabled() }),
        PhpType::Callable, op.default_effects(), Some(span),
    )
}

/// Returns the strict-PHP visibility profile attached to runtime callable selection.
pub(super) fn callable_profile_immediate() -> Option<Immediate> {
    Some(Immediate::Bool(crate::strict_php::is_enabled()))
}

/// Returns the descriptor-invoke profile: bit 0 is strict PHP, bit 1 requests the
/// `call_user_func*` by-reference temporary warning.
pub(super) fn callable_invoke_immediate(warn_by_ref: bool) -> Option<Immediate> {
    let profile = i64::from(crate::strict_php::is_enabled())
        | (i64::from(warn_by_ref) << 1);
    Some(Immediate::I64(profile))
}

/// Lowers a pointer cast.
pub(super) fn lower_ptr_cast(ctx: &mut LoweringContext<'_, '_>, target_type: &str, inner: &Expr, expr: &Expr) -> LoweredValue {
    let value = lower_expr(ctx, inner);
    // A packed record address reaches the cast as a raw pointer word.
    let value = ctx.retype_packed_address_for_pointer_sink(value, &PhpType::Pointer(None), Some(inner.span));
    let data = ctx.intern_string(target_type);
    ctx.emit_value(
        Op::PtrCast,
        vec![value.value],
        Some(Immediate::Data(data)),
        PhpType::Pointer(Some(target_type.to_string())),
        Op::PtrCast.default_effects(),
        Some(expr.span),
    )
}

/// Lowers buffer allocation, converting a non-`int` length to an element count first.
pub(super) fn lower_buffer_new(
    ctx: &mut LoweringContext<'_, '_>,
    element_type: &TypeExpr,
    len: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let len_value = lower_expr(ctx, len);
    let len_value = super::buffer_length::lower_buffer_length(ctx, len_value, len.span);
    // `buffer_new<u8>()`: a C width name is the element's storage format, not a class.
    let element_php_type = crate::types::width_type_from_type_expr(element_type)
        .unwrap_or_else(|| ctx.type_expr_to_php_type_for_value(element_type));
    let php_type = PhpType::Buffer(Box::new(element_php_type));
    ctx.emit_value(
        Op::BufferNew,
        vec![len_value.value],
        None,
        php_type,
        Op::BufferNew.default_effects(),
        Some(expr.span),
    )
}

/// Lowers `::class`.
pub(super) fn lower_class_constant(ctx: &mut LoweringContext<'_, '_>, receiver: &StaticReceiver, expr: &Expr) -> LoweredValue {
    // In a closure that may be rebound, `self::class` is the scope `bind()` gives it, which only
    // the run-time scope capture knows; the lexical class is its value until a rebind.
    if matches!(receiver, StaticReceiver::Self_)
        && ctx.local_slots.contains_key(crate::names::CLOSURE_SCOPE_LOCAL)
    {
        let lexical = ctx.current_class.clone().unwrap_or_default();
        let data = ctx.intern_class_name(&lexical);
        return ctx.emit_value(
            Op::ClosureScopeClassName,
            Vec::new(),
            Some(Immediate::Data(data)),
            PhpType::Str,
            Op::ClosureScopeClassName.default_effects(),
            Some(expr.span),
        );
    }
    let name = match receiver {
        StaticReceiver::Static => receiver_name(receiver),
        _ => static_receiver_class_name(ctx, receiver).unwrap_or_else(|| receiver_name(receiver)),
    };
    // An instantiation of a PHPDoc template is named as its template was written, and its
    // `self::class` is that plain string, exactly as the literal `'Box'` would be.
    if let Some(php_name) = ctx.classes.get(&name).and_then(|info| info.php_name.clone()) {
        return lower_string_literal(ctx, &php_name, expr);
    }
    let data = ctx.intern_class_name(&name);
    ctx.emit_value(
        Op::ConstClassName,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Str,
        Op::ConstClassName.default_effects(),
        Some(expr.span),
    )
}

/// Lowers an object-valued `::class` receiver through the runtime class-name lookup.
pub(super) fn lower_object_class_name(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    expr: &Expr,
) -> LoweredValue {
    let object = lower_expr(ctx, object);
    let ty = ctx.builder.value_php_type(object.value).codegen_repr();
    let mut operands = vec![object.value];
    // A callable may be an implicit string or array callable, which `::class` rejects with its
    // own message; a hidden literal `true` tells get_class() it lowers `::class`. A callable the
    // IR holds boxed (a `foreach` value, a ternary of callables) is a Mixed here.
    if matches!(ty, PhpType::Callable | PhpType::Mixed | PhpType::Union(_)) {
        operands.push(emit_bool_literal(ctx, true, Some(expr.span)).value);
    }
    // A nullable/mixed receiver can be null at run time. PHP raises its own TypeError
    // (`Cannot use "::class" on null`) instead of delegating to `get_class(null)`, whose
    // message names the builtin argument. A concrete object skips the branch entirely.
    if !matches!(ty, PhpType::Mixed | PhpType::Union(_) | PhpType::Void) {
        return emit_builtin_call_value(
            ctx,
            "get_class",
            operands,
            PhpType::Str,
            expr.span,
            None,
        );
    }
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![object.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    let null_block = ctx
        .builder
        .create_named_block("object_class_name.null", Vec::new());
    let present = ctx
        .builder
        .create_named_block("object_class_name.present", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("object_class_name.merge", vec![(IrType::Str, PhpType::Str)]);
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: null_block,
        then_args: Vec::new(),
        else_target: present,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(null_block);
    release_receiver_temporary(ctx, object, expr.span);
    crate::ir_lower::stmt::lower_throw_access_exception(
        ctx,
        "TypeError",
        "Cannot use \"::class\" on null",
        expr.span,
    );
    ctx.builder.position_at_end(present);
    let class = emit_builtin_call_value(
        ctx,
        "get_class",
        operands,
        PhpType::Str,
        expr.span,
        None,
    );
    ctx.builder.terminate(Terminator::Br {
        target: merge,
        args: vec![class.value],
    });
    ctx.builder.position_at_end(merge);
    LoweredValue {
        value: ctx.builder.block_param(merge, 0),
        ir_type: IrType::Str,
    }
}

/// Lowers a scoped constant read.
pub(super) fn lower_scoped_constant(ctx: &mut LoweringContext<'_, '_>, receiver: &StaticReceiver, name: &str, expr: &Expr) -> LoweredValue {
    let class_name = scoped_constant_receiver_name(ctx, receiver);
    let normalized_class_name = class_name.trim_start_matches('\\');
    // The first fetch of any constant or case of a backed enum initializes the enum.
    super::static_method_calls::emit_backed_enum_initialization(ctx, normalized_class_name, expr.span);
    let enum_case = ctx
        .enums
        .get(normalized_class_name)
        .and_then(|enum_info| enum_info.cases.iter().find(|case| case.name == name))
        .map(|case| (case.deprecated_mt_rand_php, case.span));
    if let Some((deprecated, declaration_span)) = enum_case {
        // php-src evaluates enum case values lazily: the deprecated backing-value read
        // deprecates once, when the case is first fetched, at the case declaration line.
        if deprecated {
            if let Some(span) = declaration_span {
                super::constants::emit_mt_rand_php_deprecation(ctx, span, span);
            }
        }
        let key = format!("{}::{}", normalized_class_name, name);
        let data = ctx.intern_string(&key);
        return ctx.emit_owned_value(
            Op::ScopedConstantGet,
            Vec::new(),
            Some(Immediate::Data(data)),
            PhpType::Object(normalized_class_name.to_string()),
            Op::ScopedConstantGet.default_effects(),
            Some(expr.span),
        );
    }
    if matches!(receiver, StaticReceiver::Static) {
        return lower_late_static_scoped_constant(ctx, name, expr);
    }
    emit_inherited_constant_deprecation(ctx, &class_name, name, expr);
    if let Some(value) = ctx.scoped_constant_value(&class_name, name) {
        return lower_class_constant_value(ctx, &class_name, name, &value, expr.span);
    }
    // A class the no-interpreter compilation never saw (a runtime-autoloaded one) has its
    // constants read through the eval bridge, which needs this function's eval context. Without
    // the local the read lowered to "Class not found" -- including the property default
    // `private int $jsonEncodeOptions = Utils::DEFAULT_JSON_FLAGS;` of a compiled Monolog
    // formatter, whose `Utils` is declared by the interpreter. Only a program that can load PHP
    // at run time can meet such a class; anywhere else the read keeps php's `Class not found`
    // without linking the interpreter.
    // A build without the interpreter that never declares the class: php's catchable `Class "X" not found`. It
    // used to reach the backend as a constant of no class, which refused the whole file.
    if matches!(receiver, StaticReceiver::Named(_))
        && crate::no_interpreter::class_is_absent(normalized_class_name, |name| {
            ctx.classes.contains_key(name) || ctx.interfaces.contains_key(name) || ctx.enums.contains_key(name)
        })
    {
        return super::late_bound_call::lower_no_interpreter_class_not_found(ctx, normalized_class_name, expr);
    }
    if matches!(receiver, StaticReceiver::Named(_))
        && (ctx.program_loads_code_at_run_time() || ctx.has_eval_barrier())
        && !ctx.classes.contains_key(normalized_class_name)
        && !ctx.interfaces.contains_key(normalized_class_name)
        && !ctx.enums.contains_key(normalized_class_name)
    {
        ctx.declare_eval_context_local();
    }
    // A class the program declares that holds no such constant: php raises `Undefined constant
    // C::NAME` only when this fetch executes, through the shared run-time lookup.
    if matches!(receiver, StaticReceiver::Named(_) | StaticReceiver::Self_ | StaticReceiver::Parent)
        && (ctx.classes.contains_key(normalized_class_name)
            || ctx.interfaces.contains_key(normalized_class_name)
            || ctx.enums.contains_key(normalized_class_name))
    {
        return super::constants::lower_unresolved_class_constant(ctx, normalized_class_name, name, expr);
    }
    let key = format!("{}::{}", class_name, name);
    let data = ctx.intern_string(&key);
    ctx.emit_value(
        Op::ScopedConstantGet,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Mixed,
        Op::ScopedConstantGet.default_effects(),
        Some(expr.span),
    )
}

/// Lowers a class constant read through a statically typed object expression.
pub(super) fn lower_dynamic_scoped_constant(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &Expr,
    name: &str,
    expr: &Expr,
) -> LoweredValue {
    let receiver_value = lower_expr(ctx, receiver);
    if ctx.builder.insertion_block_is_terminated() {
        return receiver_value;
    }
    let receiver_type = ctx.builder.value_php_type(receiver_value.value);
    if let Some(class_name) = singular_object_class(&receiver_type)
        .and_then(|(class_name, _)| normalized_class_name(class_name))
        .or_else(|| super::callable_resolution::instance_callable_object_class(ctx, receiver))
    {
        let runtime_class_id = ctx.emit_value(
            Op::ObjectClassId,
            vec![receiver_value.value],
            None,
            PhpType::Int,
            Op::ObjectClassId.default_effects(),
            Some(receiver.span),
        );
        release_receiver_temporary(ctx, receiver_value, receiver.span);
        return lower_runtime_class_scoped_constant(ctx, &class_name, runtime_class_id, name, expr);
    }
    if matches!(receiver_type.codegen_repr(), PhpType::Str | PhpType::Mixed | PhpType::Union(_)) {
        let runtime_class_id = ctx.emit_value(
            Op::ClassNameToId,
            vec![receiver_value.value],
            None,
            PhpType::Int,
            Op::ClassNameToId.default_effects(),
            Some(receiver.span),
        );
        release_receiver_temporary(ctx, receiver_value, receiver.span);
        return lower_runtime_named_class_scoped_constant(ctx, runtime_class_id, name, expr);
    }
    panic!(
        "dynamic class constant receiver lost its checked object or class-string type: {receiver_type:?} at {:?}",
        receiver.span
    )
}

/// Releases a `$value::CONST` receiver only when it is an owning temporary.
///
/// A plain local receiver is a borrowed load: releasing it dropped the local's own reference,
/// and a boxed object then died under the loop still iterating it.
fn release_receiver_temporary(ctx: &mut LoweringContext<'_, '_>, receiver: LoweredValue, span: crate::span::Span) {
    if ctx.value_is_owning_temporary(receiver) {
        crate::ir_lower::ownership::release_if_owned(ctx, receiver, Some(span));
    }
}

/// Raises PHP's `E_DEPRECATED` when a scoped constant read that reaches lowering resolves to a
/// deprecated builtin class constant: `DateTimeInterface::RFC7231` read as `self::RFC7231`,
/// `parent::RFC7231`, `static::RFC7231`, through a user subclass of `DateTime`, or through a
/// builtin receiver left in a constant expression. The message names the declaring class, as
/// php-src does. Ordinary reads that name a builtin receiver never get here: the name resolver
/// rewrote them into an inline deprecation.
fn emit_inherited_constant_deprecation(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    name: &str,
    expr: &Expr,
) {
    if !elephc_builtin_contract::is_deprecated_class_constant_name(name) {
        return;
    }
    let Some(message) = crate::ir_lower::initializer_reads::scoped_read_deprecation(ctx, class_name, name) else {
        return;
    };
    match crate::ir_lower::initializer_evaluation::current_frame() {
        Some(frame) => crate::ir_lower::initializer_evaluation::emit_node_read(ctx, &frame, message, expr.span),
        None => super::constants::emit_constant_read_deprecation(ctx, message, expr.span),
    }
}

/// Lowers the initializer of user class constant `class_name::name` read at `read`: the
/// first evaluation php-src makes of it, so its deprecated reads report once, at the lines
/// php-src reports them (see `crate::ir_lower::initializer_evaluation`).
fn lower_class_constant_value(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    name: &str,
    value: &Expr,
    read: crate::span::Span,
) -> LoweredValue {
    with_class_constant_frame(ctx, class_name, name, value, read, |ctx| lower_expr(ctx, value))
}

/// Runs `lower` while the first evaluation of class constant `class_name::name` (whose
/// initializer is `value`, read at `read`) is the innermost initializer frame.
fn with_class_constant_frame<T>(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    name: &str,
    value: &Expr,
    read: crate::span::Span,
    lower: impl FnOnce(&mut LoweringContext<'_, '_>) -> T,
) -> T {
    use crate::ir_lower::initializer_evaluation::{current_frame, with_frame, InitializerFrame};
    let owner = ctx.scoped_constant_owner(class_name, name).unwrap_or_else(|| class_name.to_string());
    let lone = crate::ir_lower::initializer_reads::lone_global_read(ctx, Some(&owner), value);
    let frame = InitializerFrame::class_constant(current_frame().as_ref(), read, &owner, name, lone);
    with_frame(frame, || lower(ctx))
}

/// Returns the class name to use for a scoped constant lookup.
pub(super) fn scoped_constant_receiver_name(ctx: &LoweringContext<'_, '_>, receiver: &StaticReceiver) -> String {
    match receiver {
        StaticReceiver::Static => receiver_name(receiver),
        _ => static_receiver_class_name(ctx, receiver).unwrap_or_else(|| receiver_name(receiver)),
    }
}

/// Lowers `static::CONST` using late static binding: emits a runtime dispatch over the
/// called-class id so that each descendant class that overrides the constant contributes
/// its own value. Falls back to the lexical (declaring-class) constant value.
pub(super) fn lower_late_static_scoped_constant(ctx: &mut LoweringContext<'_, '_>, name: &str, expr: &Expr) -> LoweredValue {
    let Some(base_class) = ctx.current_class.clone() else {
        return lower_scoped_constant_fallback(ctx, "static", name, expr);
    };
    let called_class_id = ctx.emit_value(
        Op::LoadCalledClassId,
        Vec::new(),
        None,
        PhpType::Int,
        Op::LoadCalledClassId.default_effects(),
        Some(expr.span),
    );
    lower_runtime_class_scoped_constant(ctx, &base_class, called_class_id, name, expr)
}

/// Dispatches a scoped constant by an already-materialized runtime class id.
fn lower_runtime_class_scoped_constant(
    ctx: &mut LoweringContext<'_, '_>,
    base_class: &str,
    runtime_class_id: LoweredValue,
    name: &str,
    expr: &Expr,
) -> LoweredValue {
    let fallback_value = ctx.scoped_constant_value(base_class, name);
    let candidates = late_static_deprecation_aware_candidates(ctx, base_class, name);
    if candidates.is_empty() {
        // Every called class reads the lexical declaration, so it decides the deprecation.
        emit_inherited_constant_deprecation(ctx, base_class, name, expr);
        if let Some(value) = fallback_value {
            return lower_class_constant_value(ctx, base_class, name, &value, expr.span);
        }
        return lower_scoped_constant_fallback(ctx, base_class, name, expr);
    }
    // Descendants can override a constant with a different PHP type.
    let result_type = PhpType::Mixed;
    let temp_name = ctx.declare_owned_hidden_temp(result_type.clone());
    let split_initialized = ctx.initialized_slots_snapshot();
    let merge = ctx.builder.create_named_block("static_const.merge", Vec::new());
    let mut branch_labels = Vec::new();
    for (class_name, class_id) in &candidates {
        let block = ctx.builder.create_named_block("static_const.branch", Vec::new());
        branch_labels.push((block, class_name.clone(), *class_id));
        let class_id_val = ctx.emit_value(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(*class_id as i64)),
            PhpType::Int,
            Op::ConstI64.default_effects(),
            Some(expr.span),
        );
        let eq_result = ctx.emit_value(
            Op::ICmp,
            vec![runtime_class_id.value, class_id_val.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
            PhpType::Bool,
            Op::ICmp.default_effects(),
            Some(expr.span),
        );
        let skip_block = ctx.builder.create_named_block("static_const.skip", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: eq_result.value,
            then_target: block,
            then_args: Vec::new(),
            else_target: skip_block,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(skip_block);
    }
    let fallback_expr = fallback_value
        .as_ref()
        .map(|v| v.clone())
        .unwrap_or_else(|| Expr::new(ExprKind::Null, expr.span));
    // Each arm reads one declaration, and that declaration decides the deprecation: the
    // fallback arm reads the lexical one, a candidate arm its own class's.
    emit_inherited_constant_deprecation(ctx, &base_class, name, expr);
    with_class_constant_frame(ctx, &base_class, name, &fallback_expr, expr.span, |ctx| {
        store_expr_into_temp(ctx, &temp_name, result_type.clone(), &fallback_expr, expr.span)
    });
    branch_to(ctx, merge);
    for (block, class_name, _class_id) in branch_labels {
        ctx.builder.position_at_end(block);
        ctx.restore_initialized_slots(split_initialized.clone());
        emit_inherited_constant_deprecation(ctx, &class_name, name, expr);
        let value = ctx.scoped_constant_value(&class_name, name)
            .unwrap_or_else(|| fallback_expr.clone());
        with_class_constant_frame(ctx, &class_name, name, &value, expr.span, |ctx| {
            store_expr_into_temp(ctx, &temp_name, result_type.clone(), &value, expr.span)
        });
        branch_to(ctx, merge);
    }
    ctx.builder.position_at_end(merge);
    let _ = split_initialized;
    take_owned_temp(ctx, &temp_name, expr.span)
}

/// Dispatches a class constant through a runtime class id resolved from a class-string.
fn lower_runtime_named_class_scoped_constant(
    ctx: &mut LoweringContext<'_, '_>,
    runtime_class_id: LoweredValue,
    name: &str,
    expr: &Expr,
) -> LoweredValue {
    let result_type = fallback_expr_type(expr);
    let candidates = ctx
        .classes
        .iter()
        .filter_map(|(class_name, class_info)| {
            ctx.scoped_constant_value(class_name, name)
                .map(|value| (class_name.clone(), class_info.class_id, value))
        })
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return lower_scoped_constant_fallback(ctx, "dynamic", name, expr);
    }

    let temp_name = ctx.declare_owned_hidden_temp(result_type.clone());
    let split_initialized = ctx.initialized_slots_snapshot();
    let merge = ctx.builder.create_named_block("dynamic_const.merge", Vec::new());
    let mut branch_labels = Vec::new();
    for (_class_name, class_id, value) in candidates {
        let block = ctx.builder.create_named_block("dynamic_const.branch", Vec::new());
        branch_labels.push((block, class_id, value));
        let class_id_value = ctx.emit_value(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(class_id as i64)),
            PhpType::Int,
            Op::ConstI64.default_effects(),
            Some(expr.span),
        );
        let matches_class = ctx.emit_value(
            Op::ICmp,
            vec![runtime_class_id.value, class_id_value.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
            PhpType::Bool,
            Op::ICmp.default_effects(),
            Some(expr.span),
        );
        let next = ctx.builder.create_named_block("dynamic_const.next", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: matches_class.value,
            then_target: block,
            then_args: Vec::new(),
            else_target: next,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(next);
    }
    let fallback = lower_scoped_constant_fallback(ctx, "dynamic", name, expr);
    store_value_into_temp(ctx, &temp_name, result_type.clone(), fallback, expr.span);
    branch_to(ctx, merge);
    for (block, _class_id, value) in branch_labels {
        ctx.builder.position_at_end(block);
        ctx.restore_initialized_slots(split_initialized.clone());
        store_expr_into_temp(ctx, &temp_name, result_type.clone(), &value, expr.span);
        branch_to(ctx, merge);
    }
    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp_name, expr.span)
}

/// Lowers `defined('static::CONST')` against the runtime called class.
///
/// The lexical class supplies PHP visibility scope. Descendants whose answer
/// differs from the lexical fallback receive called-class-id dispatch arms;
/// identical answers keep the compile-time fallback.
pub(super) fn lower_late_static_defined(
    ctx: &mut LoweringContext<'_, '_>,
    constant_name: &str,
    expr: &Expr,
) -> LoweredValue {
    let base_class = ctx
        .current_class
        .clone()
        .expect("invalid static:: scope is lowered before late-static defined()");
    let fallback = class_constant_defined_for_receiver(
        ctx,
        &base_class,
        constant_name,
        &base_class,
    );
    let candidates = late_static_defined_candidates(
        ctx,
        &base_class,
        constant_name,
        fallback,
    );
    if candidates.is_empty() {
        return lower_expr(
            ctx,
            &Expr::new(ExprKind::BoolLiteral(fallback), expr.span),
        );
    }

    let temp_name = ctx.declare_hidden_temp(PhpType::Bool);
    let split_initialized = ctx.initialized_slots_snapshot();
    let merge = ctx
        .builder
        .create_named_block("static_defined.merge", Vec::new());
    let called_class_id = ctx.emit_value(
        Op::LoadCalledClassId,
        Vec::new(),
        None,
        PhpType::Int,
        Op::LoadCalledClassId.default_effects(),
        Some(expr.span),
    );
    let mut branch_labels = Vec::new();
    for (class_name, class_id, answer) in &candidates {
        let block = ctx
            .builder
            .create_named_block("static_defined.branch", Vec::new());
        branch_labels.push((block, class_name.clone(), *answer));
        let class_id_value = ctx.emit_value(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(*class_id as i64)),
            PhpType::Int,
            Op::ConstI64.default_effects(),
            Some(expr.span),
        );
        let is_called_class = ctx.emit_value(
            Op::ICmp,
            vec![called_class_id.value, class_id_value.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
            PhpType::Bool,
            Op::ICmp.default_effects(),
            Some(expr.span),
        );
        let skip = ctx
            .builder
            .create_named_block("static_defined.skip", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_called_class.value,
            then_target: block,
            then_args: Vec::new(),
            else_target: skip,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(skip);
    }

    store_expr_into_temp(
        ctx,
        &temp_name,
        PhpType::Bool,
        &Expr::new(ExprKind::BoolLiteral(fallback), expr.span),
        expr.span,
    );
    branch_to(ctx, merge);
    for (block, _class_name, answer) in branch_labels {
        ctx.builder.position_at_end(block);
        ctx.restore_initialized_slots(split_initialized.clone());
        store_expr_into_temp(
            ctx,
            &temp_name,
            PhpType::Bool,
            &Expr::new(ExprKind::BoolLiteral(answer), expr.span),
            expr.span,
        );
        branch_to(ctx, merge);
    }
    ctx.builder.position_at_end(merge);
    ctx.load_local(&temp_name, Some(expr.span))
}

/// Returns descendants whose late-static `defined()` answer differs from the lexical class.
fn late_static_defined_candidates(
    ctx: &LoweringContext<'_, '_>,
    base_class: &str,
    constant_name: &str,
    fallback: bool,
) -> Vec<(String, u64, bool)> {
    let mut candidates = Vec::new();
    let family = ctx.return_alias_summaries.class_family(ctx.classes, base_class);
    // An interface has no `parent` links to descend: its family is the classes implementing it,
    // so `$x::FOO` through an interface-typed receiver reaches an implementer's own value.
    let implementers: Vec<&String> = if ctx.interfaces.contains_key(base_class.trim_start_matches('\\')) {
        ctx.classes
            .keys()
            .filter(|name| {
                crate::ir_lower::expr::array_access_types::class_implements_interface_for_ir(ctx, name, base_class)
            })
            .collect()
    } else {
        Vec::new()
    };
    for (class_name, class_info) in family
        .iter()
        .chain(implementers)
        .filter_map(|name| ctx.classes.get_key_value(name))
    {
        if class_name == base_class {
            continue;
        }
        let answer =
            class_constant_defined_for_receiver(ctx, class_name, constant_name, base_class);
        if answer != fallback {
            candidates.push((class_name.clone(), class_info.class_id, answer));
        }
    }
    candidates.sort_by_key(|(_, class_id, _)| *class_id);
    candidates
}

/// Evaluates one concrete called-class arm using the lexical class as visibility scope.
fn class_constant_defined_for_receiver(
    ctx: &LoweringContext<'_, '_>,
    receiver_class: &str,
    constant_name: &str,
    lexical_class: &str,
) -> bool {
    crate::types::class_like_constant_is_defined(
        ctx.classes,
        ctx.interfaces,
        ctx.enums,
        &format!("{}::{}", receiver_class, constant_name),
        Some(lexical_class),
    )
}

/// Collects descendant classes that redefine a class constant, returning (class_name, class_id)
/// pairs sorted by class_id for deterministic dispatch.
pub(super) fn late_static_constant_candidates(
    ctx: &LoweringContext<'_, '_>,
    base_class: &str,
    const_name: &str,
) -> Vec<(String, u64)> {
    let base_value = ctx.scoped_constant_value(base_class, const_name);
    let mut candidates = Vec::new();
    let family = ctx.return_alias_summaries.class_family(ctx.classes, base_class);
    // An interface has no `parent` links to descend: its family is the classes implementing it,
    // so `$x::FOO` through an interface-typed receiver reaches an implementer's own value.
    let implementers: Vec<&String> = if ctx.interfaces.contains_key(base_class.trim_start_matches('\\')) {
        ctx.classes
            .keys()
            .filter(|name| {
                crate::ir_lower::expr::array_access_types::class_implements_interface_for_ir(ctx, name, base_class)
            })
            .collect()
    } else {
        Vec::new()
    };
    for (class_name, class_info) in family
        .iter()
        .chain(implementers)
        .filter_map(|name| ctx.classes.get_key_value(name))
    {
        if class_name == base_class {
            continue;
        }
        let Some(value) = ctx.scoped_constant_value(class_name, const_name) else {
            continue;
        };
        if base_value.as_ref().is_some_and(|bv| expr_literals_equal(&value, bv)) {
            continue;
        }
        candidates.push((class_name.clone(), class_info.class_id));
    }
    candidates.sort_by_key(|(_, id)| *id);
    candidates
}

/// Returns the `static::CONST` dispatch candidates: the descendants whose value differs from
/// the lexical one ([`late_static_constant_candidates`]), plus those whose declaration differs
/// in deprecation from the lexical one even when the value is the same. A redeclared
/// `RFC7231` with the builtin's exact string is silent while the inherited one deprecates, so
/// the called class has to pick the arm.
fn late_static_deprecation_aware_candidates(
    ctx: &LoweringContext<'_, '_>,
    base_class: &str,
    const_name: &str,
) -> Vec<(String, u64)> {
    let mut candidates = late_static_constant_candidates(ctx, base_class, const_name);
    if !elephc_builtin_contract::is_deprecated_class_constant_name(const_name) {
        return candidates;
    }
    let base_deprecation = crate::ir_lower::initializer_reads::scoped_read_deprecation(ctx, base_class, const_name);
    for (class_name, class_info) in ctx.classes {
        if class_name == base_class
            || candidates.iter().any(|(candidate, _)| candidate == class_name)
            || !is_same_or_descendant_class(ctx, class_name, base_class)
        {
            continue;
        }
        if crate::ir_lower::initializer_reads::scoped_read_deprecation(ctx, class_name, const_name) != base_deprecation {
            candidates.push((class_name.clone(), class_info.class_id));
        }
    }
    candidates.sort_by_key(|(_, id)| *id);
    candidates
}

/// Returns true when `class_name` is `ancestor` or one of its descendants.
pub(super) fn is_same_or_descendant_class(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    ancestor: &str,
) -> bool {
    #[cfg(test)]
    DESCENDANT_QUERIES.with(|count| count.set(count.get() + 1));
    let mut cursor = Some(class_name);
    while let Some(name) = cursor {
        if name == ancestor {
            return true;
        }
        cursor = ctx
            .classes
            .get(name)
            .and_then(|info| info.parent.as_deref());
    }
    false
}

/// Compares two expressions for literal equality (used to skip redundant dispatch branches).
pub(super) fn expr_literals_equal(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::IntLiteral(a), ExprKind::IntLiteral(b)) => a == b,
        (ExprKind::FloatLiteral(a), ExprKind::FloatLiteral(b)) => a == b,
        (ExprKind::StringLiteral(a), ExprKind::StringLiteral(b)) => a == b,
        (ExprKind::BoolLiteral(a), ExprKind::BoolLiteral(b)) => a == b,
        (ExprKind::Null, ExprKind::Null) => true,
        _ => false,
    }
}

/// Emits the fallback `Op::ScopedConstantGet` for unresolved scoped constants.
pub(super) fn lower_scoped_constant_fallback(ctx: &mut LoweringContext<'_, '_>, class_name: &str, name: &str, expr: &Expr) -> LoweredValue {
    let key = format!("{}::{}", class_name, name);
    let data = ctx.intern_string(&key);
    ctx.emit_value(
        Op::ScopedConstantGet,
        Vec::new(),
        Some(Immediate::Data(data)),
        fallback_expr_type(expr),
        Op::ScopedConstantGet.default_effects(),
        Some(expr.span),
    )
}

/// Lowers `new self`, `new static`, or `new parent`.
pub(super) fn lower_new_scoped_object(ctx: &mut LoweringContext<'_, '_>, receiver: &StaticReceiver, args: &[Expr], expr: &Expr) -> LoweredValue {
    if matches!(receiver, StaticReceiver::Static) {
        let fallback_class = ctx.current_class.clone().unwrap_or_else(|| receiver_name(receiver));
        let class_expr = Expr::new(
            ExprKind::ClassConstant {
                receiver: receiver.clone(),
            },
            expr.span,
        );
        if let Some(planned) = lower_new_late_static_planned_dispatch(
            ctx,
            &class_expr,
            args,
            expr,
            Some(&fallback_class),
        ) {
            return planned;
        }
        // The called class's compiled name, not the `static::class` PHP name: an instantiation
        // of a PHPDoc template shares that name with every other instantiation.
        let data = ctx.intern_class_name(crate::ir::LATE_STATIC_IDENTITY_CLASS);
        let class_name = ctx.emit_value(
            Op::ConstClassName,
            Vec::new(),
            Some(Immediate::Data(data)),
            PhpType::Str,
            Op::ConstClassName.default_effects(),
            Some(expr.span),
        );
        crate::ir_lower::property_default_errors::for_dynamic_class(ctx, class_name, expr.span);
        if let Some(value) = super::object_construction::lower_planned_collector_new(
            ctx, class_name, &fallback_class, Some(&fallback_class), args, expr,
        ) {
            return value;
        }
        for (arg_index, arg) in args.iter().enumerate() {
            let place = match &arg.kind {
                ExprKind::NamedArg { value, .. } => value.as_ref(),
                _ => arg,
            };
            let ExprKind::Variable(local_name) = &place.kind else {
                continue;
            };
            if !matches!(ctx.local_type(local_name).codegen_repr(), PhpType::Object(_)) {
                continue;
            }
            let needs_boxed_reference = ctx.classes.keys().any(|candidate| {
                if !class_extends_class(ctx, candidate, &fallback_class) {
                    return false;
                }
                let name = Name::from(candidate.clone());
                let Some(signature) = constructor_signature(ctx, &name) else {
                    return false;
                };
                let param_index = match &arg.kind {
                    ExprKind::NamedArg { name, .. } =>
                        signature.params.iter().position(|(param, _)| param == name),
                    _ => Some(arg_index),
                };
                param_index.is_some_and(|index| {
                    signature.ref_params.get(index).copied().unwrap_or(false)
                        && signature.params.get(index)
                            .is_some_and(|(_, ty)| ty.codegen_repr() == PhpType::Mixed)
                })
            });
            if needs_boxed_reference {
                ctx.promote_local_mixed_ref_cell(local_name, Some(place.span));
            }
        }
        let mut operands = vec![class_name.value];
        operands.extend(lower_args(ctx, args));
        let metadata = format!("{}|{}", fallback_class, fallback_class);
        let data = ctx.intern_class_name(&metadata);
        return ctx.emit_value(
            Op::DynamicObjectNew,
            operands,
            Some(Immediate::Data(data)),
            PhpType::Object(fallback_class),
            Op::DynamicObjectNew.default_effects(),
            Some(expr.span),
        );
    }
    let name = static_receiver_class_name(ctx, receiver).unwrap_or_else(|| receiver_name(receiver));
    lower_new_object(ctx, &Name::from(name), args, expr)
}

/// Lowers a residual magic constant.
pub(super) fn lower_magic_constant(ctx: &mut LoweringContext<'_, '_>, kind: &MagicConstant, expr: &Expr) -> LoweredValue {
    let value = format!("__{:?}__", kind);
    lower_string_literal(ctx, &value, expr)
}

#[cfg(test)]
std::thread_local! {
    /// `is_same_or_descendant_class` questions asked on this test thread.
    pub(crate) static DESCENDANT_QUERIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
