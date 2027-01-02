//! Purpose:
//! Builds the first-class callables of methods with no symbol a callable descriptor could point
//! at: those the backend implements inline, and those `__call()` or `__callStatic()` answers.
//!
//! Called from:
//! - `super::scoped_values` for `Enum::cases(...)`, `$exception->getMessage(...)`,
//!   `$generator->current(...)` and the like.
//!
//! Key details:
//! - The callable is a closure over an ordinary call, so the call keeps its usual lowering.
//! - Every throwable accessor but `__toString` is final in PHP, so binding by name reaches the
//!   right method; `__toString` is wrapped only where no class overrides it.
//! - The receiver is evaluated once, when the callable is created.

use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, StaticReceiver, Stmt, StmtKind, TypeExpr, Visibility};
use crate::span::Span;
use crate::types::PhpType;

/// The final accessors of `Exception` and `Error`.
const THROWABLE_ACCESSORS: [&str; 7] =
    ["getmessage", "getcode", "getprevious", "getfile", "getline", "gettrace", "gettraceasstring"];

/// Lowers `Enum::cases(...)`, `Enum::from(...)` or `Enum::tryFrom(...)`, or returns `None`.
pub(super) fn lower_enum_method_callable(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    span: Span,
) -> Option<LoweredValue> {
    let key = php_symbol_key(method);
    if !matches!(key.as_str(), "cases" | "from" | "tryfrom") {
        return None;
    }
    let class = match receiver {
        StaticReceiver::Named(name) => name.as_canonical().trim_start_matches('\\').to_string(),
        StaticReceiver::Self_ | StaticReceiver::Static => ctx.current_class.clone()?,
        _ => return None,
    };
    // The backing type is what the call converts its argument to anyway.
    let backing = match &ctx.enums.get(&class)?.backing_type {
        Some(PhpType::Int) => TypeExpr::Int,
        _ => TypeExpr::Str,
    };
    let params = if key == "cases" {
        Vec::new()
    } else {
        vec![("value".to_string(), Some(backing), None, false)]
    };
    let args = params.iter().map(|_| variable("value", span)).collect();
    let call = Expr::new(
        ExprKind::StaticMethodCall { receiver: receiver.clone(), method: method.to_string(), args },
        span,
    );
    let callable = lower_wrapper(ctx, params, Vec::new(), call, span);
    crate::ir_lower::reflection_metadata::record_method_wrapper(span, &class, method);
    Some(callable)
}

/// Returns the parameters of a coroutine method that needs a wrapper, or `None` for any other.
///
/// `Fiber::resume` has a descriptor entry of its own; `Fiber::start` takes any number of
/// arguments, which only a direct call can stage.
fn coroutine_method_params(class: &str, method: &str) -> Option<Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>> {
    let param = |name: &str, ty: TypeExpr| Some(vec![(name.to_string(), Some(ty), None, false)]);
    match (php_symbol_key(class).as_str(), php_symbol_key(method).as_str()) {
        ("fiber" | "generator", "throw") => {
            param("exception", TypeExpr::Named(crate::names::Name::unqualified("Throwable")))
        }
        ("generator", "send") => param("value", TypeExpr::Named(crate::names::Name::unqualified("mixed"))),
        ("fiber", "getreturn" | "isstarted" | "isrunning" | "issuspended" | "isterminated")
        | ("generator", "current" | "key" | "next" | "valid" | "rewind" | "getreturn") => Some(Vec::new()),
        _ => None,
    }
}

/// Returns whether `name` is `Throwable` or an interface extending it.
fn is_throwable_interface(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    php_symbol_key(name) == "throwable"
        || ctx.interfaces.get(name)
            .is_some_and(|info| info.parents.iter().any(|parent| is_throwable_interface(ctx, parent)))
}

/// Returns the wrapper parameters of an instance method without a callable symbol.
pub(super) fn wrapped_method_params(
    ctx: &LoweringContext<'_, '_>,
    class: &str,
    method: &str,
) -> Option<Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>> {
    let key = php_symbol_key(method);
    let inherited = || {
        let implementation = ctx.classes.get(class).and_then(|info| info.method_impl_classes.get(&key));
        implementation.is_none_or(|owner| matches!(owner.as_str(), "Exception" | "Error"))
    };
    let throwable = (THROWABLE_ACCESSORS.contains(&key.as_str()) || key == "__tostring" && inherited())
        && (["Exception", "Error"].iter().any(|base| super::property_access::class_extends_class(ctx, class, base))
            || is_throwable_interface(ctx, class));
    if throwable { Some(Vec::new()) } else { coroutine_method_params(class, method) }
}

/// Lowers the callable of a method implemented inline over an evaluated receiver, or returns `None`.
pub(super) fn lower_inline_method_callable(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: LoweredValue,
    method: &str,
    span: Span,
) -> Option<LoweredValue> {
    let PhpType::Object(class) = ctx.builder.value_php_type(receiver.value).codegen_repr() else {
        return None;
    };
    let params = wrapped_method_params(ctx, &class, method)?;
    let args = params.iter().map(|(name, ..)| variable(name, span)).collect();
    let ty = PhpType::Object(class.clone());
    let name = ctx.declare_owned_hidden_temp(ty.clone());
    super::merge_temps::store_value_into_temp(ctx, &name, ty, receiver, span);
    let call = Expr::new(
        ExprKind::MethodCall { object: Box::new(variable(&name, span)), method: method.to_string(), args },
        span,
    );
    let callable = lower_wrapper(ctx, params, vec![name.clone()], call, span);
    // Capturing the temporary spent its reference: the closure holds one of its own, so the slot
    // must not release the receiver again when the function returns.
    ctx.clear_owned_hidden_temp(&name, Some(span));
    crate::ir_lower::reflection_metadata::record_method_wrapper(span, &class, method);
    Some(callable)
}

/// Returns whether `__callStatic()` (or `__call()`) answers for a method the current scope cannot
/// call: one the class does not declare, or one it hides.
pub(super) fn magic_call_answers(ctx: &LoweringContext<'_, '_>, class: &str, method: &str, is_static: bool) -> bool {
    let Some(info) = ctx.classes.get(class.trim_start_matches('\\')) else { return false };
    let key = php_symbol_key(method);
    let (methods, others, magic, visibilities, owners) = if is_static {
        (&info.static_methods, &info.methods, "__callstatic", &info.static_method_visibilities, &info.static_method_declaring_classes)
    } else {
        (&info.methods, &info.static_methods, "__call", &info.method_visibilities, &info.method_declaring_classes)
    };
    if !methods.contains_key(magic) || others.contains_key(&key) {
        return false;
    }
    if !methods.contains_key(&key) {
        return true;
    }
    let owner = owners.get(&key).map_or(class, String::as_str);
    let scope = ctx.current_class.as_deref();
    let related = |scope: &str| {
        super::property_access::class_extends_class(ctx, scope, owner)
            || super::property_access::class_extends_class(ctx, owner, scope)
    };
    match visibilities.get(&key) {
        Some(Visibility::Private) => scope != Some(owner),
        Some(Visibility::Protected) => !scope.is_some_and(|scope| scope == owner || related(scope)),
        _ => false,
    }
}

/// Lowers `Class::method(...)` where `__callStatic()` answers, or returns `None`.
pub(super) fn lower_magic_static_callable(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    span: Span,
) -> Option<LoweredValue> {
    let class = super::static_receiver_class_name(ctx, receiver)?;
    if !magic_call_answers(ctx, &class, method, true) {
        return None;
    }
    let class = Expr::new(ExprKind::ClassConstant { receiver: receiver.clone() }, span);
    Some(lower_selected_callable(ctx, class, method, span))
}

/// Lowers the callable of a method only the object can select: one named through an interface, or
/// one `__call()` answers. Returns `None` for a method the object's class declares.
pub(super) fn lower_selected_method_callable(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: LoweredValue,
    method: &str,
    span: Span,
) -> Option<LoweredValue> {
    let PhpType::Object(name) = ctx.builder.value_php_type(receiver.value).codegen_repr() else {
        return None;
    };
    let through_interface = !ctx.classes.contains_key(&name) && ctx.interfaces.contains_key(&name);
    if !through_interface && !magic_call_answers(ctx, &name, method, false) {
        return None;
    }
    let ty = PhpType::Object(name);
    // Reading an owned temporary into the pair would move its reference there; this slot keeps
    // one of its own, released once the callable holds the object.
    let temp = ctx.declare_hidden_temp(ty.clone());
    super::merge_temps::store_value_into_temp(ctx, &temp, ty, receiver, span);
    let owner = ctx.local_slots[&temp];
    super::register_owned_call_operand(ctx, owner, span);
    let callable = lower_selected_callable(ctx, variable(&temp, span), method, span);
    super::retire_owned_call_operand(ctx, owner, span);
    Some(callable)
}

/// Lowers `[$target, 'method'](...)`, which selects the method when the callable is created.
fn lower_selected_callable(ctx: &mut LoweringContext<'_, '_>, target: Expr, method: &str, span: Span) -> LoweredValue {
    let pair = vec![target, Expr::new(ExprKind::StringLiteral(method.to_string()), span)];
    let call = Expr::new(
        ExprKind::StaticMethodCall {
            receiver: StaticReceiver::Named(crate::names::Name::unqualified("Closure")),
            method: crate::parser::ast::DYNAMIC_CALLABLE_FACTORY.to_string(),
            args: vec![Expr::new(ExprKind::ArrayLiteral(pair), span)],
        },
        span,
    );
    super::lower_expr(ctx, &call)
}

/// Builds a variable read.
fn variable(name: &str, span: Span) -> Expr {
    Expr::new(ExprKind::Variable(name.to_string()), span)
}

/// Lowers `static function (params) use (captures) { return call; }`.
fn lower_wrapper(
    ctx: &mut LoweringContext<'_, '_>,
    params: Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>,
    captures: Vec<String>,
    call: Expr,
    span: Span,
) -> LoweredValue {
    let closure = Expr::new(
        ExprKind::Closure {
            param_attributes: params.iter().map(|_| Vec::new()).collect(),
            params,
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            body: vec![Stmt::new(StmtKind::Return(Some(call)), span)],
            is_arrow: false,
            is_static: true,
            by_ref_return: false,
            captures,
            capture_refs: Vec::new(),
        },
        span,
    );
    super::lower_expr(ctx, &closure)
}
