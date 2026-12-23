//! Purpose:
//! Types the expressions a closure returns directly when neither a call, a literal, nor a plain
//! variable decides the result: element and property reads, constants, updates and operators.
//!
//! Called from:
//! - `super::direct_closure_return_expr_type()` after its own arms have declined.
//!
//! Key details:
//! - Names resolve against the closure's captures and parameters, never against the locals of
//!   the enclosing `LoweringContext`, which may hold a different variable of the same name.
//! - `lower_return_expr` coerces the returned value into this type, so a guess that is too narrow
//!   silently changes the value. Anything this module cannot name is boxed `mixed`.

use super::*;
use crate::parser::ast::StaticReceiver;

/// Returns the type a directly returned expression hands back, or boxed `mixed` when unknown.
pub(super) fn residual_expr_type(
    expr: &Expr,
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
    ctx: &LoweringContext<'_, '_>,
) -> PhpType {
    let resolve = |inner: &Expr| direct_closure_return_expr_type(inner, captures, params, ctx);
    let syntactic = || crate::types::checker::infer_expr_type_syntactic(expr);
    match &expr.kind {
        ExprKind::ArrayAccess { array, .. } => element_read_type(&resolve(array)),
        ExprKind::PropertyAccess { object, property } => {
            let receiver = match &object.kind {
                ExprKind::This => named_type("this", captures, params).unwrap_or(PhpType::Mixed),
                _ => resolve(object),
            };
            property_read_type(&receiver, property, ctx)
        }
        ExprKind::StaticPropertyAccess { receiver: StaticReceiver::Static, .. } => PhpType::Mixed,
        ExprKind::StaticPropertyAccess { receiver, property } => null_as_mixed(
            crate::ir_lower::expr::static_property_result_type(ctx, receiver, property, expr),
        ),
        ExprKind::ConstRef(name) => {
            crate::ir_lower::expr::global_constant_value_type_for_ir(ctx, name.as_str(), expr.span)
                .or_else(|| {
                    crate::types::checker::predefined_scalar_constant_type(name.as_str())
                })
                .unwrap_or(PhpType::Mixed)
        }
        ExprKind::BufferNew { element_type, .. } => {
            PhpType::Buffer(Box::new(ctx.type_expr_to_php_type_for_value(element_type)))
        }
        // `$i++` hands back the old value; `++$i` can leave the integer range, so only a float
        // keeps its type there.
        ExprKind::PostIncrement(name) | ExprKind::PostDecrement(name) => {
            scalar_number(named_type(name, captures, params))
        }
        ExprKind::PreIncrement(name) | ExprKind::PreDecrement(name) => {
            float_or_mixed(named_type(name, captures, params))
        }
        ExprKind::Negate(inner) => match &inner.kind {
            ExprKind::IntLiteral(value) if value.checked_neg().is_some() => PhpType::Int,
            _ => float_or_mixed(Some(resolve(inner))),
        },
        ExprKind::BitNot(inner) => match resolve(inner) {
            PhpType::Int => PhpType::Int,
            _ => PhpType::Mixed,
        },
        ExprKind::BinaryOp { left, op, right } => {
            binary_result_type(op, &resolve(left), &resolve(right), syntactic())
        }
        // The syntactic answer types the source without its operands, so `(array) $r["k"]`
        // would claim integer elements.
        ExprKind::Cast { target: CastType::Array, expr: source } => match resolve(source) {
            array @ (PhpType::Array(_) | PhpType::AssocArray { .. }) => array,
            _ => PhpType::Mixed,
        },
        ExprKind::Cast { target: CastType::Object, .. } => PhpType::Mixed,
        ExprKind::FunctionCall { name, .. } => {
            let canonical = name.as_str().trim_start_matches('\\');
            if let Some(signature) = ctx.extern_functions.get(canonical) {
                return signature.return_type.clone();
            }
            // Only a catalogued builtin has a syntactic answer worth keeping: for any other
            // name it is the `int` default.
            if crate::builtins::registry::lookup(canonical).is_some() {
                syntactic()
            } else {
                construct_result_type(canonical).unwrap_or(PhpType::Mixed)
            }
        }
        // These kinds decide their type by themselves.
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Cast { .. }
        | ExprKind::Not(_)
        | ExprKind::InstanceOf { .. }
        | ExprKind::Print(_)
        | ExprKind::Throw(_)
        | ExprKind::ArrayLiteral(_)
        | ExprKind::ArrayLiteralAssoc(_)
        | ExprKind::NewObject { .. }
        | ExprKind::NewDynamicObject { .. }
        | ExprKind::NewScopedObject { .. }
        | ExprKind::This
        | ExprKind::Closure { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::PtrCast { .. }
        | ExprKind::ClassConstant { .. }
        | ExprKind::ObjectClassName { .. } => syntactic(),
        _ => PhpType::Mixed,
    }
}

/// Returns the type of a captured variable or parameter, captures first.
fn named_type(
    name: &str,
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
) -> Option<PhpType> {
    captures
        .iter()
        .find(|(captured, _, _)| captured == name)
        .map(|(_, ty, _)| ty.clone())
        .or_else(|| params.iter().find(|(param, _)| param == name).map(|(_, ty)| ty.clone()))
}

/// Returns the type of reading one element of a receiver.
///
/// An array read can miss, and only a boxed result can carry that `null` whatever the element
/// type is. Buffer handles and pointers stay raw words, where a miss is the word 0.
fn element_read_type(receiver: &PhpType) -> PhpType {
    match receiver.codegen_repr() {
        PhpType::Str => PhpType::Str,
        PhpType::Array(element) | PhpType::AssocArray { value: element, .. } => {
            match element.codegen_repr() {
                word @ (PhpType::Buffer(_) | PhpType::Pointer(_)) => word,
                _ => PhpType::Mixed,
            }
        }
        PhpType::Buffer(element) => match element.codegen_repr() {
            PhpType::Packed(class_name) => PhpType::Pointer(Some(class_name)),
            scalar => scalar,
        },
        _ => PhpType::Mixed,
    }
}

/// Returns the type of reading a property of a receiver.
///
/// Packed and extern record fields read as their own value type, and a declared property as its
/// declared type. A dynamic or magic property depends on the runtime object, and so does one the
/// enclosing class does not declare: `Closure::bind` can attach the closure to an unrelated class.
fn property_read_type(
    receiver: &PhpType,
    property: &str,
    ctx: &LoweringContext<'_, '_>,
) -> PhpType {
    match receiver {
        PhpType::Pointer(Some(record)) | PhpType::Packed(record) => {
            let packed = ctx.packed_classes.get(record).and_then(|info| {
                info.fields.iter().find(|field| field.name == property).map(|field| &field.php_type)
            });
            let field = packed.or_else(|| {
                let info = ctx.extern_classes.get(record)?;
                info.fields.iter().find(|field| field.name == property).map(|field| &field.php_type)
            });
            match field.map(PhpType::codegen_repr) {
                Some(PhpType::Packed(inner)) => PhpType::Pointer(Some(inner)),
                Some(value) => value,
                None => PhpType::Mixed,
            }
        }
        PhpType::Object(class) => ctx
            .classes
            .get(class.trim_start_matches('\\'))
            .and_then(|info| info.properties.iter().find(|(name, _)| name == property))
            .map(|(_, ty)| null_as_mixed(ty.clone()))
            .unwrap_or(PhpType::Mixed),
        _ => PhpType::Mixed,
    }
}

/// Returns the result type of a binary operator, given its resolved operands and the syntactic
/// answer, which reads every variable, element and property as `int`.
fn binary_result_type(
    op: &BinOp,
    left: &PhpType,
    right: &PhpType,
    syntactic: PhpType,
) -> PhpType {
    let both_int = *left == PhpType::Int && *right == PhpType::Int;
    match op {
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Pow => match syntactic {
            PhpType::Float => PhpType::Float,
            PhpType::Int if both_int => PhpType::Int,
            _ => PhpType::Mixed,
        },
        // Two strings combine bytewise into a string.
        BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor if !both_int => PhpType::Mixed,
        BinOp::NullCoalesce => PhpType::Mixed,
        _ => syntactic,
    }
}

/// Returns the result of a language construct that is parsed as a call but is not a builtin.
fn construct_result_type(name: &str) -> Option<PhpType> {
    let is_probe = name.eq_ignore_ascii_case("isset") || name.eq_ignore_ascii_case("empty");
    is_probe.then_some(PhpType::Bool)
}

/// Keeps `float` and boxes every other operand type, including `int`, which can overflow.
fn float_or_mixed(ty: Option<PhpType>) -> PhpType {
    match ty {
        Some(PhpType::Float) => PhpType::Float,
        _ => PhpType::Mixed,
    }
}

/// Keeps a concrete number type and boxes everything else.
fn scalar_number(ty: Option<PhpType>) -> PhpType {
    match ty {
        Some(number @ (PhpType::Int | PhpType::Float)) => number,
        _ => PhpType::Mixed,
    }
}

/// Boxes a slot that is only known to hold `null`: a return slot of type `void` has no value.
fn null_as_mixed(ty: PhpType) -> PhpType {
    if matches!(ty, PhpType::Void | PhpType::Never) { PhpType::Mixed } else { ty }
}
