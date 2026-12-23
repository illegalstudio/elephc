//! Purpose:
//! Binds the values a run-time unpack hands to a declared variadic (`int ...$r`, `A ...$r`):
//! each one is checked against the declared type and converted as PHP binds a parameter.
//!
//! Called from:
//! - `dynamic_spreads`, once the regular parameters of the call were bound.
//!
//! Key details:
//! - The values arrive in one rooted boxed array, a list or a hash whose string keys are the
//!   extra named arguments. The bound copy keeps its keys and is rooted while it is built, so a
//!   refusal or a throwing `__toString()` releases both.
//! - A named value is reported under the next positional number and does not consume it.
//! - `callable` elements are checked by the callee on entry, not here.

use super::dynamic_spreads::{initialize_owned_slot, retire_slot, walk_boxed_array};
use super::enum_argument_guards::{accepts_type, bind_implicit_integer};
use super::nullable_spread_tail::throw_refused_element;
use super::scalar_param_guards::{method_guard_description, GuardDispatch};
use super::variadic_scalar_args::first_tail_argument;
use super::*;
use crate::types::signatures::variadic_source_element_type_expr;

/// One method the call can select: the classes that select it, its name as the guards describe
/// it, and the element type its variadic checks (`None` when it takes any value).
struct SelectedVariadic {
    classes: Vec<String>,
    callee: String,
    declared: Option<PhpType>,
}

/// Checks and converts the values collected in the rooted `tail`, in place.
///
/// PHP binds them to the method the receiver's run-time class selects, which may declare a wider
/// variadic than the one the call was checked against.
pub(super) fn bind_unpacked_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    tail: &str,
    span: Span,
) {
    let Some(callee) = ctx.call_description.clone() else { return };
    let declared = checked_element_type(ctx, sig);
    let overrides = selected_overrides(ctx, &callee);
    let differ = |other: &SelectedVariadic| other.callee != callee || other.declared != declared;
    if !overrides.iter().any(differ) {
        if let Some(declared) = declared {
            convert_tail(ctx, sig, &callee, &declared, tail, span);
        }
        return;
    }
    if overrides.iter().all(|other| other.declared.is_none()) {
        return;
    }
    // A class whose compiled name is not its PHP name cannot be told apart here: its values
    // stay as they are when its method may accept more than the declared one.
    let unnamed_accepts_more = overrides.iter()
        .any(|other| other.declared != declared && other.classes.iter().any(|class| !answers_to_name(ctx, class)));
    let class_name = selected_class_name(ctx, span);
    let merge = ctx.builder.create_named_block("variadic.unpack.selected", Vec::new());
    for selected in &overrides {
        let named = selected.classes.iter().filter(|class| answers_to_name(ctx, class));
        let Some(condition) = named
            .map(|class| super::dynamic_constructors::dynamic_new_class_name_match_expr(
                &Expr::var(&class_name), class, true, span,
            ))
            .reduce(|left, right| Expr::binop(left, BinOp::Or, right))
        else {
            continue;
        };
        let condition = lower_expr(ctx, &condition);
        let matched = ctx.builder.create_named_block("variadic.unpack.class", Vec::new());
        let next = ctx.builder.create_named_block("variadic.unpack.next_class", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: condition.value,
            then_target: matched,
            then_args: Vec::new(),
            else_target: next,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(matched);
        if let Some(declared) = &selected.declared {
            convert_tail(ctx, sig, &selected.callee, declared, tail, span);
        }
        ctx.builder.terminate(Terminator::Br { target: merge, args: Vec::new() });
        ctx.builder.position_at_end(next);
    }
    if let (Some(declared), false) = (&declared, unnamed_accepts_more) {
        convert_tail(ctx, sig, &callee, declared, tail, span);
    }
    ctx.builder.terminate(Terminator::Br { target: merge, args: Vec::new() });
    ctx.builder.position_at_end(merge);
    retire_slot(ctx, &class_name, span);
}

/// Replaces the values in `tail` by what a variadic of type `declared` receives.
fn convert_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    callee: &str,
    declared: &PhpType,
    tail: &str,
    span: Span,
) {
    let tested = resolve_self(declared, callee);
    let bound = initialize_owned_slot(ctx, PhpType::Mixed, &Expr::new(ExprKind::ArrayLiteral(Vec::new()), span));
    let position = ctx.declare_hidden_temp(PhpType::Int);
    let first = emit_i64_at_span(ctx, first_tail_argument(sig) as i64, span);
    ctx.store_local(&position, first, PhpType::Int, Some(span));
    walk_boxed_array(ctx, tail, span, |ctx, key, element| {
        bind_element(ctx, callee, declared, &tested, element, &position, span);
        store_element(ctx, &bound, key, element, &position, span);
    });
    // The bound copy replaces the collected values, whose owner is older: move it down so both
    // are retired in the order they were published.
    let value = ctx.load_local(&bound, Some(span));
    store_value_into_temp(ctx, tail, PhpType::Mixed, value, span);
    retire_slot(ctx, &bound, span);
}

/// Returns the element type the caller checks for the variadic of `sig`, or `None` when it
/// takes any value or the callee checks it.
fn checked_element_type(ctx: &LoweringContext<'_, '_>, sig: &FunctionSig) -> Option<PhpType> {
    let hint = variadic_source_element_type_expr(sig)?;
    if crate::types::checker::type_expr_declares_callable(hint) {
        return None;
    }
    let declared = ctx.type_expr_to_php_type_for_value(hint);
    let accepts_any = match &declared {
        PhpType::Union(members) => members.contains(&PhpType::Mixed),
        other => *other == PhpType::Mixed,
    };
    (!accepts_any).then_some(declared)
}

/// Lists the methods the call named `callee` can select at run time, one entry per method.
/// Empty when the call names the method PHP runs.
fn selected_overrides(ctx: &LoweringContext<'_, '_>, callee: &str) -> Vec<SelectedVariadic> {
    let (class, is_static) = match &ctx.call_guard_dispatch {
        Some(
            GuardDispatch::Receiver { class, is_static, .. }
            | GuardDispatch::LateStatic { class, is_static },
        ) => (class.trim_start_matches('\\'), *is_static),
        _ => return Vec::new(),
    };
    let Some((declaring, method)) = callee.rsplit_once("::") else { return Vec::new() };
    let method_key = crate::names::php_symbol_key(method);
    // A private instance method is never overridden.
    if ctx.classes.get(declaring).is_some_and(|info| {
        info.method_visibilities.get(&method_key) == Some(&crate::parser::ast::Visibility::Private)
    }) {
        return Vec::new();
    }
    let class_key = crate::names::php_symbol_key(class);
    let mut names = ctx.classes.keys().collect::<Vec<_>>();
    names.sort();
    let mut overrides: Vec<SelectedVariadic> = Vec::new();
    for name in names {
        let info = &ctx.classes[name];
        let related = super::property_access::class_extends_class(ctx, name, class)
            || info.interfaces.iter().any(|interface| crate::names::php_symbol_key(interface) == class_key);
        // An abstract class has no instance of its own, but `static::` can name it.
        if !related || (info.is_abstract && !is_static) {
            continue;
        }
        let Some(selected) = info.static_methods.get(&method_key).or_else(|| info.methods.get(&method_key)) else {
            continue;
        };
        let description = method_guard_description(ctx, name, method, is_static);
        match overrides.iter_mut().find(|other| other.callee == description) {
            Some(other) => other.classes.push(name.clone()),
            None => overrides.push(SelectedVariadic {
                classes: vec![name.clone()],
                declared: checked_element_type(ctx, selected),
                callee: description,
            }),
        }
    }
    overrides
}

/// Returns whether the run-time name of `class` is the name it was compiled under: not for an
/// anonymous class or an instantiation of a PHPDoc template.
fn answers_to_name(ctx: &LoweringContext<'_, '_>, class: &str) -> bool {
    !crate::parser::is_anonymous_class_name(class)
        && ctx.classes.get(class).is_none_or(|info| info.php_name.is_none())
}

/// Stores the name of the class that selects the called method in a rooted slot.
fn selected_class_name(ctx: &mut LoweringContext<'_, '_>, span: Span) -> String {
    let name = match ctx.call_guard_dispatch {
        Some(GuardDispatch::Receiver { receiver, .. }) => {
            // Emitted directly: the builtin call path would release the receiver the call uses.
            let get_class = crate::ir::RuntimeFnId::GetClass;
            ctx.emit_value(
                Op::RuntimeCall, vec![receiver],
                Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(get_class))),
                PhpType::Str, get_class.effects(), Some(span),
            )
        }
        _ => {
            let data = ctx.intern_class_name(crate::ir::LATE_STATIC_IDENTITY_CLASS);
            ctx.emit_value(
                Op::ConstClassName, Vec::new(), Some(Immediate::Data(data)), PhpType::Str,
                Op::ConstClassName.default_effects(), Some(span),
            )
        }
    };
    let slot = ctx.declare_hidden_temp(PhpType::Str);
    store_value_into_temp(ctx, &slot, PhpType::Str, name, span);
    register_owned_call_operand(ctx, ctx.local_slots[&slot], span);
    slot
}

/// Replaces `self` by the class that declares `callee`, for the `instanceof` test only: PHP's
/// message keeps the declared spelling.
fn resolve_self(declared: &PhpType, callee: &str) -> PhpType {
    match (declared, callee.rsplit_once("::")) {
        (PhpType::Object(class), Some((declaring, _))) if class.eq_ignore_ascii_case("self") => {
            PhpType::Object(declaring.to_string())
        }
        (PhpType::Union(members), _) => {
            PhpType::Union(members.iter().map(|member| resolve_self(member, callee)).collect())
        }
        _ => declared.clone(),
    }
}

/// Refuses the value in `element` unless `tested` accepts it under the calling file's
/// `strict_types` mode, then stores what PHP converts it to back into `element`.
fn bind_element(
    ctx: &mut LoweringContext<'_, '_>,
    callee: &str,
    declared: &PhpType,
    tested: &PhpType,
    element: &str,
    position: &str,
    span: Span,
) {
    let value = Expr::new(ExprKind::Variable(element.to_string()), span);
    let accepted = if crate::source::current_strict_types() {
        crate::types::param_binding::runtime_strict_param_acceptance(tested, &value)
    } else {
        accepts_type(tested, &value, span)
    };
    let Some(accepted) = accepted else { return };
    let accepted = lower_expr(ctx, &accepted);
    let ok = ctx.builder.create_named_block("variadic.unpack.accepted", Vec::new());
    let refused = ctx.builder.create_named_block("variadic.unpack.refused", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: accepted.value,
        then_target: ok,
        then_args: Vec::new(),
        else_target: refused,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(refused);
    throw_refused_element(ctx, callee, declared, element, position, span);
    ctx.builder.position_at_end(ok);
    bind_implicit_integer(ctx, tested, &value, span);
    if let Some(converted) = crate::types::param_binding::runtime_scalar_param_binding(tested, &value) {
        store_expr_into_temp(ctx, element, PhpType::Mixed, &converted, span);
    }
}

/// Appends the bound value to `bound`, or stores it under its name; only an appended value
/// advances `position`.
fn store_element(
    ctx: &mut LoweringContext<'_, '_>,
    bound: &str,
    key: &str,
    element: &str,
    position: &str,
    span: Span,
) {
    let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let named = lower_expr(ctx, &Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("is_string"),
        args: vec![variable(key)],
    }, span));
    let keyed = ctx.builder.create_named_block("variadic.unpack.named", Vec::new());
    let appended = ctx.builder.create_named_block("variadic.unpack.appended", Vec::new());
    let done = ctx.builder.create_named_block("variadic.unpack.stored", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: named.value,
        then_target: keyed,
        then_args: Vec::new(),
        else_target: appended,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(keyed);
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::ArrayAssign {
        array: bound.to_string(),
        index: variable(key),
        value: variable(element),
    }, span));
    ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
    ctx.builder.position_at_end(appended);
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::ArrayPush {
        array: bound.to_string(),
        value: variable(element),
    }, span));
    let advanced = Expr::binop(variable(position), BinOp::Add, Expr::new(ExprKind::IntLiteral(1), span));
    store_expr_into_temp(ctx, position, PhpType::Int, &advanced, span);
    ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
    ctx.builder.position_at_end(done);
}
