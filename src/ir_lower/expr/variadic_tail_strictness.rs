//! Purpose:
//! Checks the values a `strict_types` caller passes to a typed variadic whose types are only
//! known at run time.
//!
//! Called from:
//! - `crate::ir_lower::expr::dynamic_spreads::lower_user_call_args()`.
//!
//! Key details:
//! - The callee's entry check (`bind_declared_variadic_entry`) converts as a coercive call does,
//!   and one compiled body serves callers in both modes, so the strict caller refuses first.
//! - A method call checks the implementation the receiver selects: an override may accept more.
//! - The refusal releases the call's owned operands, which no cleanup root covers yet.

use super::enum_argument_guards::concat;
use super::*;

/// One declaration a call can run: the element type it refuses other values for, if any, and the
/// name PHP's `TypeError` gives it.
#[derive(Clone, PartialEq)]
struct VariadicCallee {
    label: String,
    element: Option<PhpType>,
}

/// Throws PHP's `TypeError` for the first collected value a strict call may not pass.
///
/// `operands` are the call's lowered arguments, the collector last. Nothing is emitted for a
/// coercive file or when every collected value has a type the checker already verified.
pub(super) fn check_strict_variadic_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    operands: &[ValueId],
) {
    let Some(description) = ctx.call_description.clone() else { return };
    if !crate::source::current_strict_types()
        || operands.len() != sig.params.len()
        || !args.iter().any(|arg| may_need_run_time_check(ctx, arg))
    {
        return;
    }
    let declared = VariadicCallee {
        label: super::scalar_param_guards::guard_callee_label(ctx, &description),
        element: strict_element_type(sig),
    };
    let Some(implementations) =
        super::scalar_param_guards::dispatched_implementations(ctx, &description)
    else {
        return;
    };
    // The callees that differ from the declared one, each with the classes that select it.
    let mut selected: Vec<(VariadicCallee, Vec<String>)> = Vec::new();
    for (class, name, signature) in implementations {
        let callee = VariadicCallee {
            label: super::scalar_param_guards::guard_callee_label(ctx, &name),
            element: strict_element_type(signature),
        };
        if callee == declared {
            continue;
        }
        match selected.iter_mut().find(|(known, _)| *known == callee) {
            Some((_, classes)) => classes.push(class),
            None => selected.push((callee, vec![class])),
        }
    }
    let mut elements: Vec<PhpType> = Vec::new();
    for callee in std::iter::once(&declared).chain(selected.iter().map(|(callee, _)| callee)) {
        if let Some(element) = callee.element.as_ref().filter(|element| !elements.contains(element)) {
            elements.push(element.clone());
        }
    }
    if elements.is_empty() {
        return;
    }
    let span = ctx.call_site_span.unwrap_or(args[0].span);
    let class = if selected.is_empty() {
        None
    } else {
        match selected_class_local(ctx, span) {
            Some(class) => Some(class),
            None => return,
        }
    };
    let first = crate::types::call_args::regular_param_count(sig) + 1;
    let tail = exact_tail_view(ctx, *operands.last().expect("a variadic call has a collector"), span);
    let refusal = ctx.declare_hidden_temp(PhpType::Str);
    let text = |text: &str| Expr::new(ExprKind::StringLiteral(text.to_string()), span);
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::assign(&refusal, text("")));
    for element in &elements {
        // The callee's name, or an empty string when the selected one does not declare `element`.
        let name_for = |callee: &VariadicCallee| {
            text(if callee.element.as_ref() == Some(element) { &callee.label } else { "" })
        };
        let mut label = name_for(&declared);
        for (callee, classes) in &selected {
            let class = class.as_ref().expect("a selected callee has a class to compare");
            for name in classes {
                label = Expr::new(ExprKind::Ternary {
                    condition: Box::new(Expr::new(ExprKind::BinaryOp {
                        left: Box::new(Expr::new(ExprKind::Variable(class.clone()), span)),
                        op: BinOp::StrictEq,
                        right: Box::new(text(name)),
                    }, span)),
                    then_expr: Box::new(name_for(callee)),
                    else_expr: Box::new(label),
                }, span);
            }
        }
        let callee = ctx.declare_hidden_temp(PhpType::Str);
        crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::assign(&callee, label));
        find_refused_element(ctx, &callee, &tail, element, first, &refusal, span);
        release_slot(ctx, &callee, span);
    }
    release_slot(ctx, &tail, span);
    if let Some(class) = &class {
        release_slot(ctx, class, span);
    }
    throw_refusal(ctx, &refusal, operands, span);
}

/// Returns whether an argument can deliver a value of a type unknown before the call runs.
fn may_need_run_time_check(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::Spread(_) => true,
        ExprKind::NamedArg { value, .. } => may_need_run_time_check(ctx, value),
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null => false,
        ExprKind::Variable(name) => {
            matches!(ctx.local_type(name), PhpType::Mixed | PhpType::Union(_))
        }
        _ => true,
    }
}

/// The element type a strict call checks: a declared scalar, or a union with one. The callee's
/// own check covers every other type, which both modes treat alike.
fn strict_element_type(sig: &FunctionSig) -> Option<PhpType> {
    let is_scalar = |ty: &PhpType| {
        matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False)
    };
    crate::types::signatures::variadic_source_element_type_expr(sig)
        .map(crate::ir_lower::context::type_expr_to_php_type)
        .filter(|element| match element {
            PhpType::Union(members) => members.iter().any(is_scalar),
            element => is_scalar(element),
        })
}

/// Stores the name of the class that selects the called method at run time.
fn selected_class_local(ctx: &mut LoweringContext<'_, '_>, span: Span) -> Option<String> {
    let class = match ctx.call_guard_dispatch.clone()? {
        super::GuardDispatch::Receiver { receiver, .. } => {
            let ty = ctx.builder.value_php_type(receiver);
            let object = ctx.declare_hidden_temp(ty.clone());
            let receiver = lowered_value_from_id(ctx, receiver);
            let held = crate::ir_lower::ownership::acquire_if_refcounted(ctx, receiver, Some(span));
            store_value_into_temp(ctx, &object, ty, held, span);
            let name = ctx.declare_hidden_temp(PhpType::Str);
            store_expr_into_temp(ctx, &name, PhpType::Str, &Expr::new(ExprKind::FunctionCall {
                name: Name::unqualified("get_class"),
                args: vec![Expr::new(ExprKind::Variable(object.clone()), span)],
            }, span), span);
            release_slot(ctx, &object, span);
            name
        }
        super::GuardDispatch::LateStatic { .. } => {
            let name = ctx.declare_hidden_temp(PhpType::Str);
            store_expr_into_temp(ctx, &name, PhpType::Str, &Expr::new(ExprKind::ClassConstant {
                receiver: StaticReceiver::Static,
            }, span), span);
            name
        }
        super::GuardDispatch::Exact => return None,
    };
    Some(class)
}

/// Holds the collector as an exact `array`, whose reads accept a list and a hash alike.
fn exact_tail_view(ctx: &mut LoweringContext<'_, '_>, tail: ValueId, span: Span) -> String {
    let storage = ctx.builder.value_php_type(tail);
    let raw = ctx.declare_hidden_temp(storage.clone());
    let tail = lowered_value_from_id(ctx, tail);
    let held = crate::ir_lower::ownership::acquire_if_refcounted(ctx, tail, Some(span));
    store_value_into_temp(ctx, &raw, storage, held, span);
    let exact = ctx.declare_synthetic_php_local(PhpType::php_array());
    let loaded = ctx.load_local(&raw, Some(span));
    let boxed = ctx.box_value_as_mixed(loaded, PhpType::Mixed, Some(span));
    ctx.store_local(&exact, boxed, PhpType::php_array(), Some(span));
    release_slot(ctx, &raw, span);
    exact
}

/// Writes PHP's message for the first element of `tail` that is not an `element` to `refusal`.
///
/// `callee` names the function; an empty name means another type is checked. Positional entries
/// are numbered from `first`; a named one reports the next number and does not consume it.
fn find_refused_element(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &str,
    tail: &str,
    element: &PhpType,
    first: usize,
    refusal: &str,
    span: Span,
) {
    let key = ctx.declare_hidden_temp(PhpType::Mixed);
    let value = ctx.declare_hidden_temp(PhpType::Mixed);
    let number = ctx.declare_hidden_temp(PhpType::Int);
    let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let text = |text: String| Expr::new(ExprKind::StringLiteral(text), span);
    let Some(accepted) =
        crate::types::param_binding::runtime_strict_param_acceptance(element, &variable(&value))
    else {
        return;
    };
    let source = ctx.source_path().unwrap_or("unknown").to_string();
    let message = concat(
        concat(variable(callee), concat(text("(): Argument #".into()), variable(&number), span), span),
        concat(
            text(format!(
                " must be of type {}, ", crate::types::diagnostic_names::php_type_name(element),
            )),
            concat(
                super::enum_argument_guards::runtime_debug_type(&variable(&value), span),
                text(format!(" given, called in {source} on line {}", span.line)),
                span,
            ),
            span,
        ),
        span,
    );
    let statement = |kind| Stmt::new(kind, span);
    let refuse = statement(StmtKind::If {
        condition: Expr::new(ExprKind::Not(Box::new(accepted)), span),
        then_body: vec![Stmt::assign(refusal, message), statement(StmtKind::Break(1))],
        elseif_clauses: Vec::new(),
        else_body: None,
    });
    let advance = statement(StmtKind::If {
        condition: Expr::new(ExprKind::FunctionCall {
            name: Name::unqualified("is_int"), args: vec![variable(&key)],
        }, span),
        then_body: vec![Stmt::assign(&number, Expr::new(ExprKind::BinaryOp {
            left: Box::new(variable(&number)),
            op: BinOp::Add,
            right: Box::new(Expr::new(ExprKind::IntLiteral(1), span)),
        }, span))],
        elseif_clauses: Vec::new(),
        else_body: None,
    });
    let walk = statement(StmtKind::If {
        condition: Expr::new(ExprKind::BinaryOp {
            left: Box::new(variable(callee)), op: BinOp::StrictNotEq, right: Box::new(text(String::new())),
        }, span),
        then_body: vec![
            Stmt::assign(&number, Expr::new(ExprKind::IntLiteral(first as i64), span)),
            statement(StmtKind::Foreach {
                array: variable(tail),
                key_var: Some(key.clone()),
                value_var: value.clone(),
                value_by_ref: false,
                body: vec![refuse, advance],
            }),
        ],
        elseif_clauses: Vec::new(),
        else_body: None,
    });
    crate::ir_lower::stmt::lower_stmt(ctx, &walk);
    release_slot(ctx, &key, span);
    release_slot(ctx, &value, span);
}

/// Throws the `TypeError` recorded in `refusal`, if any, after releasing the owned operands.
fn throw_refusal(ctx: &mut LoweringContext<'_, '_>, refusal: &str, operands: &[ValueId], span: Span) {
    let accepted = lower_expr(ctx, &Expr::new(ExprKind::BinaryOp {
        left: Box::new(Expr::new(ExprKind::Variable(refusal.to_string()), span)),
        op: BinOp::StrictEq,
        right: Box::new(Expr::new(ExprKind::StringLiteral(String::new()), span)),
    }, span));
    let ok = ctx.builder.create_named_block("variadic.strict.ok", Vec::new());
    let refused = ctx.builder.create_named_block("variadic.strict.refused", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: accepted.value, then_target: ok, then_args: Vec::new(),
        else_target: refused, else_args: Vec::new(),
    });
    ctx.builder.position_at_end(refused);
    for operand in operands {
        let operand = lowered_value_from_id(ctx, *operand);
        if ctx.value_is_owning_temporary(operand) {
            crate::ir_lower::ownership::release_if_owned(ctx, operand, Some(span));
        }
    }
    let exception = lower_expr(ctx, &Expr::new(ExprKind::NewObject {
        class_name: Name::unqualified("TypeError"),
        args: vec![Expr::new(ExprKind::Variable(refusal.to_string()), span)],
    }, span));
    ctx.builder.terminate(Terminator::Throw { value: exception.value });
    ctx.builder.position_at_end(ok);
    release_slot(ctx, refusal, span);
}

/// Releases and clears a temporary this check created.
fn release_slot(ctx: &mut LoweringContext<'_, '_>, name: &str, span: Span) {
    let slot = ctx.local_slots[name];
    ctx.emit_void(
        Op::ReleaseLocalSlot, Vec::new(), Some(Immediate::LocalSlot(slot)),
        Op::ReleaseLocalSlot.default_effects(), Some(span),
    );
}
