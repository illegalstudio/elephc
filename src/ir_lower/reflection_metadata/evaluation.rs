//! Purpose:
//! Prepares constant expressions for the evaluators reflection calls: exact integer division
//! and power, `self` and `parent` without a meaning, and where deprecated reads report.
//!
//! Called from:
//! - `super::Builder::evaluated()`, before an expression becomes a run-time evaluator.
//!
//! Key details:
//! - Compiled `/` and `**` always yield a float, while PHP keeps an exact integer result
//!   (`6 / 2` is `int(3)`). Both operands of a constant expression are usually known, so such
//!   an operation is folded here with PHP's rules.
//! - Anything whose operands are not known numbers keeps its written form.
//! - An element that can only throw becomes a `throw`, so that lowering releases the elements
//!   built before it.

use crate::ir::Module;
use crate::parser::ast::{BinOp, Expr, ExprKind, StaticReceiver};
use crate::span::Span;

/// How many constants may name one another before folding gives up.
pub(super) const MAX_DEPTH: usize = 32;

/// Returns `expr` with every division and power of known numbers folded, and every `self` or
/// `parent` that no class gives a meaning replaced by the error PHP throws.
pub(super) fn exact(expr: &Expr, scope: Option<&str>, module: &Module) -> Expr {
    let again = |inner: &Expr| Box::new(exact(inner, scope, module));
    if let Some(message) = relative_error(expr, scope, module) {
        return crate::types::checker::deferred_default_error(message, expr.span);
    }
    let kind = match &expr.kind {
        ExprKind::BinaryOp { op: BinOp::Div | BinOp::Pow, .. } => {
            return number(expr, scope, module, 0).unwrap_or_else(|| expr.clone());
        }
        ExprKind::ScopedConstantAccess { .. } if divides(expr, scope, module, 0) => {
            return number(expr, scope, module, 0).unwrap_or_else(|| expr.clone());
        }
        ExprKind::BinaryOp { op, left, right } => {
            if divides(expr, scope, module, 0) {
                if let Some(folded) = number(expr, scope, module, 0) {
                    return folded;
                }
            }
            ExprKind::BinaryOp { op: op.clone(), left: again(left), right: again(right) }
        }
        ExprKind::Negate(inner) => ExprKind::Negate(again(inner)),
        ExprKind::ArrayLiteral(items) => {
            ExprKind::ArrayLiteral(items.iter().map(|item| exact(item, scope, module)).collect())
        }
        ExprKind::ArrayLiteralAssoc(pairs) => ExprKind::ArrayLiteralAssoc(
            pairs.iter().map(|(key, value)| (exact(key, scope, module), exact(value, scope, module))).collect(),
        ),
        _ => return expr.clone(),
    };
    Expr::new(kind, expr.span)
}

/// Returns the error of a class constant or name read through a meaningless `self` or `parent`.
fn relative_error(expr: &Expr, scope: Option<&str>, module: &Module) -> Option<String> {
    let (receiver, verb) = match &expr.kind {
        ExprKind::ScopedConstantAccess { receiver, .. } => (receiver, "access"),
        ExprKind::ClassConstant { receiver } => (receiver, "use"),
        _ => return None,
    };
    let word = match receiver {
        StaticReceiver::Self_ => "self",
        StaticReceiver::Parent => "parent",
        _ => return None,
    };
    let message = crate::types::class_like_constant_scope_error(&module.class_infos, &format!("{word}::X"), scope)?;
    Some(message.replacen("access", verb, 1))
}

/// Returns attribute arguments whose own reads of deprecated global constants report where the
/// evaluation runs instead of where they are written, or `None` when there is no such read.
pub(super) fn reporting_at_caller(args: &[Expr]) -> Option<Vec<Expr>> {
    let mut found = false;
    let moved = args
        .iter()
        .map(|arg| match &arg.kind {
            ExprKind::NamedArg { name, value } => {
                let value = Box::new(global_read(value, &mut found));
                Expr::new(ExprKind::NamedArg { name: name.clone(), value }, arg.span)
            }
            _ => global_read(arg, &mut found),
        })
        .collect();
    found.then_some(moved)
}

/// Takes the position away from a deprecated global constant that is the whole of `expr`.
fn global_read(expr: &Expr, found: &mut bool) -> Expr {
    match &expr.kind {
        ExprKind::ConstRef(name) if elephc_builtin_contract::global_constant_deprecation(name.as_str()).is_some() => {
            *found = true;
            Expr::new(expr.kind.clone(), Span::dummy())
        }
        _ => expr.clone(),
    }
}

/// Returns whether evaluating `expr` divides or raises to a power, through constants included.
fn divides(expr: &Expr, scope: Option<&str>, module: &Module, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match &expr.kind {
        ExprKind::BinaryOp { op: BinOp::Div | BinOp::Pow, .. } => true,
        ExprKind::BinaryOp { left, right, .. } => {
            divides(left, scope, module, depth) || divides(right, scope, module, depth)
        }
        ExprKind::Negate(inner) => divides(inner, scope, module, depth),
        ExprKind::ScopedConstantAccess { receiver, name } => constant(receiver, name, scope, module)
            .is_some_and(|(owner, value)| divides(&value, Some(&owner), module, depth + 1)),
        _ => false,
    }
}

/// Evaluates an expression made of known numbers to a literal.
fn number(expr: &Expr, scope: Option<&str>, module: &Module, depth: usize) -> Option<Expr> {
    if depth > MAX_DEPTH {
        return None;
    }
    let folded = match &expr.kind {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) => return Some(expr.clone()),
        ExprKind::Negate(inner) => ExprKind::Negate(Box::new(number(inner, scope, module, depth)?)),
        ExprKind::BinaryOp { op, left, right } => ExprKind::BinaryOp {
            op: op.clone(),
            left: Box::new(number(left, scope, module, depth)?),
            right: Box::new(number(right, scope, module, depth)?),
        },
        ExprKind::ScopedConstantAccess { receiver, name } => {
            let (owner, value) = constant(receiver, name, scope, module)?;
            return number(&value, Some(&owner), module, depth + 1);
        }
        _ => return None,
    };
    let folded = crate::optimize::fold_constant_expression(Expr::new(folded, expr.span));
    matches!(folded.kind, ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)).then_some(folded)
}

/// Finds the class that declares `receiver::name` and the written value of the constant.
pub(super) fn constant(receiver: &StaticReceiver, name: &str, scope: Option<&str>, module: &Module) -> Option<(String, Expr)> {
    let mut class = match receiver {
        StaticReceiver::Named(class) => class.as_str().trim_start_matches('\\').to_string(),
        StaticReceiver::Self_ => scope?.to_string(),
        StaticReceiver::Parent => module.class_infos.get(scope?)?.parent.clone()?,
        _ => return None,
    };
    for _ in 0..MAX_DEPTH {
        if let Some(info) = module.interface_infos.get(&class) {
            return Some((class.clone(), info.constants.get(name)?.clone()));
        }
        let info = module.class_infos.get(&class)?;
        if let Some(value) = info.constants.get(name) {
            return Some((class, value.clone()));
        }
        class = info.parent.clone()?;
    }
    None
}
