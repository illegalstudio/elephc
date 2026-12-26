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

/// Lowers first-class callable creation.
pub(super) fn lower_first_class_callable(ctx: &mut LoweringContext<'_, '_>, target: &CallableTarget, expr: &Expr) -> LoweredValue {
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
        let object = lower_expr(ctx, object);
        return lower_instance_callable_descriptor(ctx, object, method, expr.span, op);
    }
    if let (CallableTarget::StaticMethod { receiver, method }, Op::FirstClassCallableNew) = (target, op) {
        if let Some(callable) = super::bodyless_callables::lower_enum_method_callable(ctx, receiver, method, expr.span) {
            return callable;
        }
        if let Some(callable) = super::bodyless_callables::lower_magic_static_callable(ctx, receiver, method, expr.span) {
            return callable;
        }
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
    if op == Op::FirstClassCallableNew {
        if let Some(callable) = super::bodyless_callables::lower_inline_method_callable(ctx, receiver, method, span) {
            return callable;
        }
        if let Some(callable) = super::bodyless_callables::lower_selected_method_callable(ctx, receiver, method, span) {
            return callable;
        }
    }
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
    let name = match receiver {
        StaticReceiver::Static => receiver_name(receiver),
        _ => match static_receiver_class_name(ctx, receiver) {
            Some(name) => name,
            None => {
                let name = receiver_name(receiver);
                if crate::reflection_prelude::active() {
                    if let Some(message) = relative_scope_error(ctx, &name) {
                        let message = message.replacen("access", "use", 1);
                        return crate::ir_lower::stmt::lower_throw_access_error_expr_as(ctx, &message, expr.span, PhpType::Str);
                    }
                }
                name
            }
        },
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
    crate::ir_lower::ownership::release_if_owned(ctx, object, Some(expr.span));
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
    crate::ir_lower::ownership::release_if_owned(ctx, object, Some(expr.span));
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
        return ctx.emit_value(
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
    if crate::reflection_prelude::active() {
        return lower_missing_class_constant(ctx, normalized_class_name, name, expr);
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
    let fallback_value = ctx.scoped_constant_value(&base_class, name);
    let candidates = late_static_deprecation_aware_candidates(ctx, &base_class, name);
    if candidates.is_empty() {
        // Every called class reads the lexical declaration, so it decides the deprecation.
        emit_inherited_constant_deprecation(ctx, &base_class, name, expr);
        if let Some(value) = fallback_value {
            return lower_class_constant_value(ctx, &base_class, name, &value, expr.span);
        }
        return lower_scoped_constant_fallback(ctx, "static", name, expr);
    }
    // Descendants can override a constant with a different PHP type.
    let result_type = PhpType::Mixed;
    let temp_name = ctx.declare_owned_hidden_temp(result_type.clone());
    let split_initialized = ctx.initialized_slots_snapshot();
    let merge = ctx.builder.create_named_block("static_const.merge", Vec::new());
    let called_class_id = ctx.emit_value(
        Op::LoadCalledClassId,
        Vec::new(),
        None,
        PhpType::Int,
        Op::LoadCalledClassId.default_effects(),
        Some(expr.span),
    );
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
            vec![called_class_id.value, class_id_val.value],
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
    for (class_name, class_info) in ctx.classes {
        if class_name == base_class
            || !is_same_or_descendant_class(ctx, class_name, base_class)
        {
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
    for (class_name, class_info) in ctx.classes {
        if class_name == base_class {
            continue;
        }
        if !is_same_or_descendant_class(ctx, class_name, base_class) {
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

/// Returns the error PHP raises for `self` or `parent` where no class gives it a meaning.
fn relative_scope_error(ctx: &LoweringContext<'_, '_>, receiver: &str) -> Option<String> {
    crate::types::class_like_constant_scope_error(
        ctx.classes, &format!("{receiver}::X"), ctx.current_class.as_deref(),
    )
}

/// Lowers the read of a class constant nothing declares: PHP throws when it is evaluated.
///
/// Only reflection evaluates a constant inside the trait that declares it, so a trait's own
/// constants are found here.
///
/// Constant expressions had `self` replaced by the class name, so that spelling is restored.
fn lower_missing_class_constant(ctx: &mut LoweringContext<'_, '_>, class_name: &str, name: &str, expr: &Expr) -> LoweredValue {
    let own = crate::ir_lower::initializer_reads::trait_constants(class_name);
    if let Some((_, value)) = own.iter().find(|(own, _)| own == name) {
        return lower_class_constant_value(ctx, class_name, name, value, expr.span);
    }
    let known = ctx.classes.contains_key(class_name) || ctx.interfaces.contains_key(class_name);
    let message = if let Some(message) = relative_scope_error(ctx, class_name) {
        message
    } else if !known {
        format!("Class \"{class_name}\" not found")
    } else if ctx.current_class.as_deref() == Some(class_name) {
        format!("Undefined constant self::{name}")
    } else {
        format!("Undefined constant {class_name}::{name}")
    };
    crate::ir_lower::stmt::lower_throw_access_error_expr_as(ctx, &message, expr.span, PhpType::Mixed)
}

/// Lowers `new self`, `new static`, or `new parent`.
pub(super) fn lower_new_scoped_object(ctx: &mut LoweringContext<'_, '_>, receiver: &StaticReceiver, args: &[Expr], expr: &Expr) -> LoweredValue {
    if matches!(receiver, StaticReceiver::Static) {
        let fallback_class = ctx.current_class.clone().unwrap_or_else(|| receiver_name(receiver));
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
            ctx, class_name, &fallback_class, args, expr,
        ) {
            return value;
        }
        if let Some(value) = super::object_construction::lower_planned_guarded_static_new(
            ctx, class_name, &fallback_class, args, expr,
        ) {
            return value;
        }
        return lower_late_static_new(ctx, class_name, &fallback_class, args, expr);
    }
    let name = static_receiver_class_name(ctx, receiver).unwrap_or_else(|| receiver_name(receiver));
    if crate::reflection_prelude::active() {
        if let Some(message) = relative_scope_error(ctx, &name) {
            return crate::ir_lower::stmt::lower_throw_access_error_expr_as(ctx, &message, expr.span, PhpType::Mixed);
        }
    }
    lower_new_object(ctx, &Name::from(name), args, expr)
}

/// Emits the late-bound `new static(...)`, which selects only `fallback_class` and its
/// descendants at run time.
pub(super) fn lower_late_static_new(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: LoweredValue,
    fallback_class: &str,
    args: &[Expr],
    expr: &Expr,
) -> LoweredValue {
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
            if !class_extends_class(ctx, candidate, fallback_class) {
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
    let object_type = PhpType::Object(fallback_class.to_string());
    let result_staging = super::call_operand_owners::prepublish_constructed_object(ctx, &object_type, expr.span);
    let handle = super::object_construction::reserve_object_handle(ctx, args, expr.span);
    let arguments = super::object_construction::lower_late_bound_arguments(ctx, args, expr.span);
    let mut operands = vec![class_name.value];
    operands.extend(arguments.values.iter().copied());
    ctx.record_late_bound_constructor_bindings(Some(fallback_class), args, &operands[1..]);
    let metadata = format!("{fallback_class}|{fallback_class}");
    let data = ctx.intern_class_name(&metadata);
    super::object_construction::return_object_handle(ctx, handle, expr.span);
    let object = ctx.emit_value(
        Op::DynamicObjectNew,
        operands,
        Some(Immediate::Data(data)),
        object_type,
        Op::DynamicObjectNew.default_effects(),
        Some(expr.span),
    );
    super::call_operand_owners::stage_call_result(ctx, result_staging.as_ref(), object, expr.span);
    arguments.retire(ctx, expr.span);
    let object = super::call_operand_owners::take_prepublished_call_result(ctx, result_staging, object, expr.span);
    super::object_construction::finish_object_handle(ctx, handle, expr.span);
    object
}

/// Lowers a residual magic constant.
pub(super) fn lower_magic_constant(ctx: &mut LoweringContext<'_, '_>, kind: &MagicConstant, expr: &Expr) -> LoweredValue {
    let value = format!("__{:?}__", kind);
    lower_string_literal(ctx, &value, expr)
}
