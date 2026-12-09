//! Purpose:
//! Infers the implicit by-value captures of an arrow function from its lowered body.
//!
//! Called from:
//! - `crate::lower::closures` when it lowers an arrow function.
//!
//! Key details:
//! - A variable the body reads and the parameters do not name is captured by value, but only
//!   when the defining scope has it at creation time (the `implicit` flag).
//! - `$this` and the superglobals are never captured lexically.

use std::collections::HashSet;

use crate::eval_ir::{
    EvalArrayElement, EvalCallArg, EvalClosureCapture, EvalExpr, EvalInstanceOfTarget,
};


/// Collects variables read by an arrow body, excluding parameters and PHP superglobals.
pub(super) fn infer_arrow_closure_captures(
    body: &EvalExpr,
    params: &[String],
) -> Vec<EvalClosureCapture> {
    let mut names = Vec::new();
    collect_arrow_expr_variables(body, &mut names);
    let params = params.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    names
        .into_iter()
        .filter(|name| {
            !params.contains(name.as_str())
                && name != "this"
                && !is_arrow_superglobal(name)
                && seen.insert(name.clone())
        })
        .map(|name| EvalClosureCapture::new(name, false).into_implicit())
        .collect()
}

/// Recursively records variable reads that occur while evaluating one arrow expression.
fn collect_arrow_expr_variables(expr: &EvalExpr, names: &mut Vec<String>) {
    match expr {
        EvalExpr::LoadVar(name) => names.push(name.clone()),
        EvalExpr::Array(elements) => {
            for element in elements {
                match element {
                    EvalArrayElement::Value(value)
                    | EvalArrayElement::Reference(value)
                    | EvalArrayElement::Spread(value) => {
                        collect_arrow_expr_variables(value, names);
                    }
                    EvalArrayElement::KeyValue { key, value }
                    | EvalArrayElement::KeyReference { key, value } => {
                        collect_arrow_expr_variables(key, names);
                        collect_arrow_expr_variables(value, names);
                    }
                }
            }
        }
        EvalExpr::ArrayDestructureAssign { value, .. }
        | EvalExpr::ArrayAppendSlot { target: value } => {
            collect_arrow_expr_variables(value, names);
        }
        // The bound name is written, not read, so only the source is a capture.
        EvalExpr::ReferenceBindAssign { source, .. } => {
            collect_arrow_expr_variables(source, names);
        }
        EvalExpr::ArrayGet { array, index } => {
            collect_arrow_expr_variables(array, names);
            collect_arrow_expr_variables(index, names);
        }
        EvalExpr::Call { args, .. }
        | EvalExpr::NamespacedCall { args, .. }
        | EvalExpr::NewObject { args, .. }
        | EvalExpr::StaticMethodCall { args, .. } => {
            collect_arrow_call_args(args, names);
        }
        EvalExpr::Closure { captures, .. } => {
            names.extend(captures.iter().map(|capture| capture.name().to_string()));
        }
        EvalExpr::Cast { expr, .. }
        | EvalExpr::InvokableCallable { object: expr }
        | EvalExpr::DynamicClassNameFetch { class_name: expr }
        | EvalExpr::Include { path: expr, .. }
        | EvalExpr::Clone(expr)
        | EvalExpr::DynamicVar(expr)
        | EvalExpr::Print(expr)
        | EvalExpr::Throw(expr)
        | EvalExpr::ErrorSuppress(expr)
        | EvalExpr::ConstantPropertyReceiver { object: expr, .. }
        | EvalExpr::Unary { expr, .. } => collect_arrow_expr_variables(expr, names),
        EvalExpr::MethodCallable { object, method }
        | EvalExpr::DynamicPropertyGet { object, property: method }
        | EvalExpr::DynamicClassConstantNameFetch {
            class_name: object,
            constant: method,
        }
        | EvalExpr::DynamicStaticPropertyNameGet {
            class_name: object,
            property: method,
        }
        | EvalExpr::NullsafeDynamicPropertyGet {
            object,
            property: method,
        }
        | EvalExpr::Binary {
            left: object,
            right: method,
            ..
        }
        | EvalExpr::NullCoalesce {
            value: object,
            default: method,
        }
        | EvalExpr::NullCoalesceAssign {
            target: object,
            default: method,
        }
        | EvalExpr::CompoundAssign {
            target: object,
            value: method,
            ..
        }
        | EvalExpr::ArrayAppendAssign {
            target: object,
            value: method,
        }
        | EvalExpr::ReferenceBind {
            target: object,
            source: method,
        }
        | EvalExpr::Assign {
            target: object,
            value: method,
        } => {
            collect_arrow_expr_variables(object, names);
            collect_arrow_expr_variables(method, names);
        }
        EvalExpr::PostfixIncDec { target, .. } => {
            collect_arrow_expr_variables(target, names);
        }
        EvalExpr::StaticMethodCallable { method, .. }
        | EvalExpr::DynamicStaticPropertyGet {
            class_name: method, ..
        }
        | EvalExpr::DynamicClassConstantFetch {
            class_name: method, ..
        }
        | EvalExpr::NullsafePropertyGet { object: method, .. }
        | EvalExpr::PropertyGet { object: method, .. } => {
            collect_arrow_expr_variables(method, names);
        }
        // A property read-modify-write reads its receiver, a dynamic property name and the operand.
        EvalExpr::PropertyCompoundAssign { object, property, value, .. } => {
            collect_arrow_expr_variables(object, names);
            collect_arrow_expr_variables(property, names);
            collect_arrow_expr_variables(value, names);
        }
        EvalExpr::PropertyIncDec { object, property, .. } => {
            collect_arrow_expr_variables(object, names);
            collect_arrow_expr_variables(property, names);
        }
        EvalExpr::DynamicStaticMethodCallable { class_name, method } => {
            collect_arrow_expr_variables(class_name, names);
            collect_arrow_expr_variables(method, names);
        }
        EvalExpr::DynamicCall { callee, args }
        | EvalExpr::DynamicNewObject {
            class_name: callee,
            args,
        } => {
            collect_arrow_expr_variables(callee, names);
            collect_arrow_call_args(args, names);
        }
        EvalExpr::DynamicMethodCall {
            object,
            method,
            args,
        }
        | EvalExpr::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        }
        | EvalExpr::DynamicStaticMethodCall {
            class_name: object,
            method,
            args,
        } => {
            collect_arrow_expr_variables(object, names);
            collect_arrow_expr_variables(method, names);
            collect_arrow_call_args(args, names);
        }
        EvalExpr::InstanceOf { value, target } => {
            collect_arrow_expr_variables(value, names);
            if let EvalInstanceOfTarget::Expr(target) = target {
                collect_arrow_expr_variables(target, names);
            }
        }
        EvalExpr::Match {
            subject,
            arms,
            default,
        } => {
            collect_arrow_expr_variables(subject, names);
            for arm in arms {
                for pattern in &arm.patterns {
                    collect_arrow_expr_variables(pattern, names);
                }
                collect_arrow_expr_variables(&arm.value, names);
            }
            if let Some(default) = default {
                collect_arrow_expr_variables(default, names);
            }
        }
        EvalExpr::MethodCall { object, args, .. }
        | EvalExpr::NullsafeMethodCall { object, args, .. } => {
            collect_arrow_expr_variables(object, names);
            collect_arrow_call_args(args, names);
        }
        EvalExpr::NewAnonymousClass { args, .. } => collect_arrow_call_args(args, names),
        EvalExpr::Ternary {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_arrow_expr_variables(condition, names);
            if let Some(then_branch) = then_branch {
                collect_arrow_expr_variables(then_branch, names);
            }
            collect_arrow_expr_variables(else_branch, names);
        }
        EvalExpr::Const(_)
        | EvalExpr::ConstFetch(_)
        | EvalExpr::FunctionCallable { .. }
        | EvalExpr::NamespacedConstFetch { .. }
        | EvalExpr::Magic(_)
        | EvalExpr::StaticPropertyGet { .. }
        | EvalExpr::ClassConstantFetch { .. }
        | EvalExpr::ClassNameFetch { .. }
        | EvalExpr::DeferredDefaultError(_) => {}
    }
}

/// Records every expression evaluated by source-order call arguments.
fn collect_arrow_call_args(args: &[EvalCallArg], names: &mut Vec<String>) {
    for arg in args {
        collect_arrow_expr_variables(arg.value(), names);
    }
}

/// Returns whether a variable is globally available without lexical capture.
fn is_arrow_superglobal(name: &str) -> bool {
    matches!(
        name,
        "GLOBALS"
            | "_SERVER"
            | "_GET"
            | "_POST"
            | "_FILES"
            | "_COOKIE"
            | "_SESSION"
            | "_REQUEST"
            | "_ENV"
    )
}

