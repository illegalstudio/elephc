//! Purpose:
//! Lowers Chopper expressions to Magician's evaluation forms.
//!
//! Called from:
//! - Shared statement, declaration and member lowering.
//!
//! Key details:
//! - Runtime operands, names and call argument order are retained.

use elephc_chopper::syntax::{
    names::NameKind,
    parser::ast::{
        ArrayEntry, BinOp, CallableTarget, CastType, Expr, ExprKind, InstanceOfTarget,
        MagicConstant, DYNAMIC_CALLABLE_FACTORY,
    },
};

use crate::eval_ir::{
    EvalArrayElement, EvalBinOp, EvalCallArg, EvalCastType, EvalConst, EvalExpr,
    EvalInstanceOfTarget, EvalMagicConst, EvalMatchArm, EvalUnaryOp,
};

use super::{Scope, classes, closures, is_unset_construct, local_name, members, ordinary_class_name, updates};

/// Lowers scalar expressions while leaving their values and arithmetic to the interpreter.
pub(super) fn lower_expression(scope: &Scope<'_>, expr: Expr) -> Option<EvalExpr> {
    Some(match expr.kind {
        ExprKind::Runtime(expression) => members::lower_runtime_expression(scope, *expression)?,
        ExprKind::Closure { .. } => closures::lower_closure(scope, expr)?,
        ExprKind::Yield { key, value } => {
            scope.note_yield();
            let part = |part: Option<Box<Expr>>| match part {
                Some(part) => lower_expression(scope, *part).map(|part| Some(Box::new(part))),
                None => Some(None),
            };
            EvalExpr::Yield { key: part(key)?, value: part(value)? }
        }
        ExprKind::YieldFrom(source) => {
            scope.note_yield();
            EvalExpr::YieldFrom(Box::new(lower_expression(scope, *source)?))
        }
        ExprKind::IntLiteral(value) => EvalExpr::Const(EvalConst::Int(value)),
        ExprKind::FloatLiteral(value) => EvalExpr::Const(EvalConst::Float(value)),
        ExprKind::StringLiteral(value) => EvalExpr::Const(
            match String::from_utf8(elephc_builtin_contract::string_literal::literal_bytes(&value)) {
                Ok(value) => EvalConst::String(value),
                Err(error) => EvalConst::Bytes(error.into_bytes()),
            }
        ),
        ExprKind::BoolLiteral(value) => EvalExpr::Const(EvalConst::Bool(value)),
        ExprKind::Null => EvalExpr::Const(EvalConst::Null),
        ExprKind::MagicConstant(magic) => EvalExpr::Magic(match magic {
            MagicConstant::Line => EvalMagicConst::Line(i64::from(expr.span.line)),
            MagicConstant::File => EvalMagicConst::File,
            MagicConstant::Dir => EvalMagicConst::Dir,
            MagicConstant::Function => EvalMagicConst::Function,
            MagicConstant::Class => EvalMagicConst::Class,
            MagicConstant::Method => EvalMagicConst::Method,
            MagicConstant::Trait => EvalMagicConst::Trait,
            MagicConstant::Namespace => return Some(EvalExpr::Const(EvalConst::String(scope.namespace.clone()))),
        }),
        ExprKind::Variable(name) if name == "GLOBALS" => EvalExpr::GlobalsArray,
        ExprKind::Variable(name) => EvalExpr::LoadVar(local_name(name)?),
        ExprKind::This => EvalExpr::LoadVar("this".to_owned()),
        ExprKind::PreIncrement(name) => updates::increment(EvalExpr::LoadVar(local_name(name)?), true, true)?,
        ExprKind::PostIncrement(name) => updates::increment(EvalExpr::LoadVar(local_name(name)?), true, false)?,
        ExprKind::PreDecrement(name) => updates::increment(EvalExpr::LoadVar(local_name(name)?), false, true)?,
        ExprKind::PostDecrement(name) => updates::increment(EvalExpr::LoadVar(local_name(name)?), false, false)?,
        ExprKind::Print(value) => EvalExpr::Print(Box::new(lower_value(scope, *value)?)),
        ExprKind::Clone(value) => EvalExpr::Clone(Box::new(lower_expression(scope, *value)?)),
        ExprKind::InstanceOf { value, target } => {
            let target = match target {
                InstanceOfTarget::Name(name) if name.kind == NameKind::Unqualified
                    && ["self", "parent", "static"].iter().any(|word| name.as_str().eq_ignore_ascii_case(word)) => {
                    EvalInstanceOfTarget::ClassName(name.as_str().to_ascii_lowercase())
                }
                InstanceOfTarget::Name(name) => EvalInstanceOfTarget::ClassName(ordinary_class_name(scope, name)?),
                InstanceOfTarget::Expr(value) => EvalInstanceOfTarget::Expr(Box::new(lower_expression(scope, *value)?)),
                InstanceOfTarget::Generic(ty) => EvalInstanceOfTarget::ClassName(
                    super::templates::lower_structural_type(scope, ty)?.to_string(),
                ),
            };
            EvalExpr::InstanceOf { value: Box::new(lower_expression(scope, *value)?), target }
        }
        ExprKind::Cast { target, expr } => EvalExpr::Cast {
            target: match target {
                CastType::Array => EvalCastType::Array,
                CastType::Int => EvalCastType::Int,
                CastType::Float => EvalCastType::Float,
                CastType::String => EvalCastType::String,
                CastType::Bool => EvalCastType::Bool,
                CastType::Object => EvalCastType::Object,
            },
            expr: Box::new(lower_value(scope, *expr)?),
        },
        ExprKind::IncludeValue { path, once, required } => EvalExpr::Include {
            path: Box::new(lower_value(scope, *path)?), once, required,
        },
        ExprKind::ConstRef(name) => match scope.constant_name(&name) {
            (name, Some(fallback_name)) => EvalExpr::NamespacedConstFetch { name, fallback_name },
            (name, None) => EvalExpr::ConstFetch(name),
        },
        ExprKind::FunctionCall { name, args } if !is_unset_construct(&name) => {
            let args = lower_args(scope, args)?;
            match scope.function_name(&name) {
                (name, Some(fallback_name)) => EvalExpr::NamespacedCall { name, fallback_name, args },
                (name, None) => EvalExpr::Call { name, args },
            }
        }
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) if !is_unset_construct(&name) => {
            let (name, fallback_name) = scope.function_name(&name);
            EvalExpr::FunctionCallable { name, fallback_name }
        }
        ExprKind::FirstClassCallable(CallableTarget::StaticMethod { receiver, method }) => EvalExpr::StaticMethodCallable {
            class_name: classes::lower_receiver(scope, receiver)?,
            method: Box::new(EvalExpr::Const(EvalConst::String(method))),
        },
        ExprKind::FirstClassCallable(CallableTarget::Method { object, method }) => EvalExpr::MethodCallable {
            object: Box::new(lower_shape(scope, *object)?),
            method: Box::new(EvalExpr::Const(EvalConst::String(method))),
        },
        ExprKind::ClassConstant { receiver } => EvalExpr::ClassNameFetch {
            class_name: classes::lower_receiver(scope, receiver)?,
        },
        ExprKind::ScopedConstantAccess { receiver, name } => EvalExpr::ClassConstantFetch {
            class_name: classes::lower_receiver(scope, receiver)?,
            constant: name,
        },
        ExprKind::StaticPropertyAccess { receiver, property } => EvalExpr::StaticPropertyGet {
            class_name: classes::lower_receiver(scope, receiver)?,
            property,
        },
        ExprKind::StaticMethodCall { method, args, .. } if method == DYNAMIC_CALLABLE_FACTORY => {
            let callee = lower_expression(scope, args.into_iter().next()?)?;
            EvalExpr::InvokableCallable { object: Box::new(callee) }
        }
        ExprKind::StaticMethodCall { receiver, method, args } => EvalExpr::StaticMethodCall {
            class_name: classes::lower_receiver(scope, receiver)?,
            method,
            args: lower_args(scope, args)?,
        },
        ExprKind::NewObject { class_name, args }
            if elephc_chopper::syntax::parser::is_anonymous_class_name(class_name.as_str()) =>
        {
            let args = lower_args(scope, args)?;
            let declaration = scope.anonymous_classes.get(class_name.as_str())?.clone();
            EvalExpr::NewAnonymousClass { class: classes::lower_class(scope, declaration)?, args }
        }
        ExprKind::NewObject { class_name, args } => EvalExpr::NewObject {
            class_name: ordinary_class_name(scope, class_name)?,
            args: lower_args(scope, args)?,
        },
        ExprKind::NewScopedObject { receiver, args } => EvalExpr::NewObject {
            class_name: classes::lower_receiver(scope, receiver)?,
            args: lower_args(scope, args)?,
        },
        ExprKind::NewGeneric { class_type, args } => EvalExpr::NewObject {
            class_name: super::templates::lower_structural_type(scope, class_type)?.to_string(),
            args: lower_args(scope, args)?,
        },
        ExprKind::NewDynamic { name_expr, args } => EvalExpr::DynamicNewObject {
            class_name: Box::new(lower_expression(scope, *name_expr)?),
            args: lower_args(scope, args)?,
        },
        ExprKind::PropertyAccess { object, property } => EvalExpr::PropertyGet {
            object: Box::new(lower_shape(scope, *object)?),
            property,
        },
        ExprKind::NullsafePropertyAccess { object, property } => EvalExpr::NullsafePropertyGet {
            object: Box::new(lower_shape(scope, *object)?),
            property,
        },
        ExprKind::DynamicPropertyAccess { object, property } => EvalExpr::DynamicPropertyGet {
            object: Box::new(lower_shape(scope, *object)?),
            property: Box::new(lower_expression(scope, *property)?),
        },
        ExprKind::NullsafeDynamicPropertyAccess { object, property } => EvalExpr::NullsafeDynamicPropertyGet {
            object: Box::new(lower_shape(scope, *object)?),
            property: Box::new(lower_expression(scope, *property)?),
        },
        ExprKind::MethodCall { object, method, args } => EvalExpr::MethodCall {
            object: Box::new(lower_shape(scope, *object)?),
            method,
            args: lower_args(scope, args)?,
        },
        ExprKind::NullsafeMethodCall { object, method, args } => EvalExpr::NullsafeMethodCall {
            object: Box::new(lower_shape(scope, *object)?),
            method,
            args: lower_args(scope, args)?,
        },
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => EvalExpr::NullsafeDynamicMethodCall {
            object: Box::new(lower_shape(scope, *object)?),
            method: Box::new(lower_expression(scope, *method)?),
            args: lower_args(scope, args)?,
        },
        ExprKind::ClosureCall { var, args } => EvalExpr::DynamicCall {
            callee: Box::new(EvalExpr::LoadVar(local_name(var)?)),
            args: lower_args(scope, args)?,
        },
        ExprKind::ExprCall { callee, args } => EvalExpr::DynamicCall {
            callee: Box::new(lower_shape(scope, *callee)?),
            args: lower_args(scope, args)?,
        },
        ExprKind::ArrayLiteral(elements) => EvalExpr::Array(
            elements
                .into_iter()
                .map(|value| match value.kind {
                    ExprKind::Spread(inner) => lower_spread(scope, *inner),
                    _ => lower_element(scope, value).map(EvalArrayElement::Value),
                })
                .collect::<Option<_>>()?,
        ),
        ExprKind::ArrayLiteralMixed(elements) => EvalExpr::Array(
            elements
                .into_iter()
                .map(|entry| match entry {
                    ArrayEntry::Value(value) => lower_element(scope, value).map(EvalArrayElement::Value),
                    ArrayEntry::Keyed(key, value) => Some(EvalArrayElement::KeyValue {
                        key: lower_element(scope, key)?,
                        value: lower_element(scope, value)?,
                    }),
                    ArrayEntry::Reference(value) => lower_expression(scope, value).map(EvalArrayElement::Reference),
                    ArrayEntry::KeyReference(key, value) => Some(EvalArrayElement::KeyReference {
                        key: lower_expression(scope, key)?,
                        value: lower_expression(scope, value)?,
                    }),
                    ArrayEntry::Spread(value) => lower_spread(scope, value),
                })
                .collect::<Option<_>>()?,
        ),
        ExprKind::ArrayAccess { array, index }
            if matches!(&array.kind, ExprKind::Variable(name) if name == "GLOBALS") =>
        {
            EvalExpr::Global(Box::new(lower_shape(scope, *index)?))
        }
        ExprKind::ArrayAccess { array, index } => EvalExpr::ArrayGet {
            array: Box::new(lower_shape(scope, *array)?),
            index: Box::new(lower_shape(scope, *index)?),
        },
        ExprKind::Assignment { target, value, result_target: None, prelude, conditional_value_temp: None }
            if prelude.is_empty() => {
                let ExprKind::Variable(name) = target.kind else { return None };
                EvalExpr::Assign { name: local_name(name)?, value: Box::new(lower_value(scope, *value)?) }
            }
        ExprKind::NullCoalesce { value, default } => EvalExpr::NullCoalesce {
            value: Box::new(lower_expression(scope, *value)?),
            default: Box::new(lower_value(scope, *default)?),
        },
        ExprKind::Match { subject, arms, default } => EvalExpr::Match {
            subject: Box::new(lower_value(scope, *subject)?),
            arms: arms.into_iter().map(|(patterns, value)| {
                Some(EvalMatchArm {
                    patterns: patterns.into_iter().map(|value| lower_value(scope, value)).collect::<Option<_>>()?,
                    value: lower_value(scope, value)?,
                })
            }).collect::<Option<_>>()?,
            default: match default {
                Some(value) => Some(Box::new(lower_value(scope, *value)?)),
                None => None,
            },
        },
        ExprKind::Ternary { condition, then_expr, else_expr } => EvalExpr::Ternary {
            condition: Box::new(lower_value(scope, *condition)?),
            then_branch: Some(Box::new(lower_value(scope, *then_expr)?)),
            else_branch: Box::new(lower_value(scope, *else_expr)?),
        },
        ExprKind::ShortTernary { value, default } => EvalExpr::Ternary {
            condition: Box::new(lower_value(scope, *value)?),
            then_branch: None,
            else_branch: Box::new(lower_value(scope, *default)?),
        },
        ExprKind::ErrorSuppress(inner) => EvalExpr::ErrorSuppress(Box::new(lower_value(scope, *inner)?)),
        ExprKind::Throw(inner) => EvalExpr::Throw(Box::new(lower_value(scope, *inner)?)),
        ExprKind::Negate(inner) => lower_unary(scope, *inner, EvalUnaryOp::Negate)?,
        ExprKind::Not(inner) => lower_unary(scope, *inner, EvalUnaryOp::LogicalNot)?,
        ExprKind::BitNot(inner) => lower_unary(scope, *inner, EvalUnaryOp::BitNot)?,
        ExprKind::BinaryOp { left, op, right } => {
            let op = lower_bin_op(op)?;
            let (left, right) = lower_operands(scope, op, *left, *right)?;
            EvalExpr::Binary { op, left: Box::new(left), right: Box::new(right) }
        }
        _ => return None,
    })
}

/// Maps shared arithmetic and comparison operators to the interpreter.
pub(super) fn lower_bin_op(op: BinOp) -> Option<EvalBinOp> {
    Some(match op {
        BinOp::Add => EvalBinOp::Add,
        BinOp::Sub => EvalBinOp::Sub,
        BinOp::Mul => EvalBinOp::Mul,
        BinOp::Div => EvalBinOp::Div,
        BinOp::Mod => EvalBinOp::Mod,
        BinOp::Concat => EvalBinOp::Concat,
        BinOp::Pow => EvalBinOp::Pow,
        BinOp::And => EvalBinOp::LogicalAnd,
        BinOp::Or => EvalBinOp::LogicalOr,
        BinOp::Xor => EvalBinOp::LogicalXor,
        BinOp::BitAnd => EvalBinOp::BitAnd,
        BinOp::BitOr => EvalBinOp::BitOr,
        BinOp::BitXor => EvalBinOp::BitXor,
        BinOp::ShiftLeft => EvalBinOp::ShiftLeft,
        BinOp::ShiftRight => EvalBinOp::ShiftRight,
        BinOp::Eq => EvalBinOp::LooseEq,
        BinOp::NotEq => EvalBinOp::LooseNotEq,
        BinOp::StrictEq => EvalBinOp::StrictEq,
        BinOp::StrictNotEq => EvalBinOp::StrictNotEq,
        BinOp::Lt => EvalBinOp::Lt,
        BinOp::LtEq => EvalBinOp::LtEq,
        BinOp::Gt => EvalBinOp::Gt,
        BinOp::GtEq => EvalBinOp::GtEq,
        BinOp::Spaceship => EvalBinOp::Spaceship,
        _ => return None,
    })
}

/// Lowers call arguments in written order, preserving names, unpacking and their own lines.
///
/// The line stays beside the argument instead of wrapping it: a by-reference parameter
/// recognizes the variable or element it binds by the shape of the expression.
pub(super) fn lower_args(scope: &Scope<'_>, args: Vec<Expr>) -> Option<Vec<EvalCallArg>> {
    args.into_iter().map(|arg| {
        let call = scope.line();
        let line = i64::from(arg.span.line);
        scope.set_line(line);
        let lowered = match arg.kind {
            ExprKind::Spread(value) => lower_expression(scope, *value).map(EvalCallArg::spread),
            ExprKind::NamedArg { name, value } => Some(EvalCallArg::named(name, lower_expression(scope, *value)?)),
            _ => lower_expression(scope, arg).map(EvalCallArg::positional),
        }?;
        let Some(call) = call else { return Some(lowered) };
        let moved = scope.line() != Some(call);
        scope.set_line(call);
        // An argument starting on the call's line can still end on another one.
        Some(if moved || line != call { lowered.at_line(line) } else { lowered })
    }).collect()
}

/// Lowers an operand and leaves its line current, as PHP does when it compiles one.
pub(super) fn lower_value(scope: &Scope<'_>, value: Expr) -> Option<EvalExpr> {
    let line = i64::from(value.span.line);
    let previous = scope.line();
    scope.set_line(line);
    let lowered = lower_expression(scope, value)?;
    let Some(previous) = previous else { return Some(lowered) };
    if line <= 0 || line == previous { return Some(lowered); }
    // A literal counts too: `$undefined .\n"x"` reports the line of the literal.
    Some(EvalExpr::AtLine { line, keep: true, value: Box::new(lowered) })
}

/// Lowers both operands of a binary operator.
///
/// PHP reads a variable on the left when the operator runs, so an undefined one is reported at
/// the line the right operand ends on. `&&` and `||` test their left operand first.
fn lower_operands(scope: &Scope<'_>, op: EvalBinOp, left: Expr, right: Expr) -> Option<(EvalExpr, EvalExpr)> {
    let before = scope.line();
    if !matches!(left.kind, ExprKind::Variable(_)) || matches!(op, EvalBinOp::LogicalAnd | EvalBinOp::LogicalOr) {
        return Some((lower_value(scope, left)?, lower_value(scope, right)?));
    }
    let left = lower_expression(scope, left)?;
    let right = lower_value(scope, right)?;
    Some(match scope.line() {
        Some(line) if Some(line) != before => {
            (EvalExpr::AtLine { line, keep: false, value: Box::new(left) }, right)
        }
        _ => (left, right),
    })
}

/// Lowers a loop condition, which always names its line: it runs again after the loop body.
pub(super) fn lower_loop_condition(scope: &Scope<'_>, value: Expr) -> Option<EvalExpr> {
    let line = i64::from(value.span.line);
    let marked = scope.line().is_some();
    scope.set_line(line);
    let lowered = lower_expression(scope, value)?;
    Some(if marked && line > 0 && reports_a_line(&lowered) {
        EvalExpr::AtLine { line, keep: true, value: Box::new(lowered) }
    } else {
        lowered
    })
}

/// Lowers one array element, after which the line of the literal is current again.
fn lower_element(scope: &Scope<'_>, value: Expr) -> Option<EvalExpr> {
    let line = i64::from(value.span.line);
    let previous = scope.line();
    scope.set_line(line);
    let lowered = lower_expression(scope, value)?;
    let Some(previous) = previous else { return Some(lowered) };
    let moved = scope.line() != Some(previous);
    scope.set_line(previous);
    Some(if moved && reports_a_line(&lowered) {
        EvalExpr::AtLine { line, keep: false, value: Box::new(lowered) }
    } else {
        lowered
    })
}

/// Lowers the receiver of a member access or an array key. Only a call names its own line
/// there: a variable or a property stays bare, because writes and by-reference arguments match
/// on its shape.
pub(super) fn lower_shape(scope: &Scope<'_>, value: Expr) -> Option<EvalExpr> {
    match value.kind {
        ExprKind::FunctionCall { .. } | ExprKind::ClosureCall { .. } | ExprKind::ExprCall { .. }
        | ExprKind::MethodCall { .. } | ExprKind::NullsafeMethodCall { .. }
        | ExprKind::NullsafeDynamicMethodCall { .. } | ExprKind::StaticMethodCall { .. }
        | ExprKind::NewObject { .. } | ExprKind::NewDynamic { .. } | ExprKind::NewScopedObject { .. } =>
            lower_element(scope, value),
        _ => lower_expression(scope, value),
    }
}

/// Reports whether evaluating the expression can raise a diagnostic or run PHP code.
fn reports_a_line(value: &EvalExpr) -> bool {
    !matches!(value, EvalExpr::Const(_) | EvalExpr::Magic(_) | EvalExpr::Closure { .. })
}

/// Preserves the interpreter's own coercion rules for a unary operation.
pub(super) fn lower_unary(scope: &Scope<'_>, expr: Expr, op: EvalUnaryOp) -> Option<EvalExpr> {
    Some(EvalExpr::Unary { op, expr: Box::new(lower_value(scope, expr)?) })
}

/// Lowers `...$value` inside an array literal to the interpreter's unpacking element.
fn lower_spread(scope: &Scope<'_>, value: Expr) -> Option<EvalArrayElement> {
    let value = match value.kind {
        ExprKind::Spread(inner) => *inner,
        _ => value,
    };
    let source = lower_expression(scope, value)?;
    Some(EvalArrayElement::Value(EvalExpr::Call {
        name: "\0elephc_array_spread".into(),
        args: vec![EvalCallArg::positional(source)],
    }))
}
