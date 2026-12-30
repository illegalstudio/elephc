//! Pure AST/type probes shared by the checker, optimizer, and lowering (moved from the root crate in split step 70).

use elephc_chopper::syntax::names::{php_symbol_key, Name};
use elephc_chopper::syntax::parser::ast::{ArrayEntry, CallableTarget, Expr, ExprKind, InstanceOfTarget, Stmt, StmtKind, TypeExpr};

/// Calls `visit` for every `ConstRef` and `ScopedConstantAccess` inside a constant expression.
/// The shapes walked are the ones PHP accepts in a constant expression.
pub fn visit_constant_reads(expr: &Expr, visit: &mut dyn FnMut(&Expr)) {
    match &expr.kind {
        ExprKind::ConstRef(_) | ExprKind::ScopedConstantAccess { .. } => visit(expr),
        _ => visit_direct_children(expr, &mut |inner| visit_constant_reads(inner, &mut *visit)),
    }
}


/// Calls `visit` for the direct children of `expr` in evaluation order.
pub fn visit_direct_children(expr: &Expr, visit: &mut dyn FnMut(&Expr)) {
    match &expr.kind {
        ExprKind::BinaryOp { left, right, .. } => {
            visit(left);
            visit(right);
        }
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            visit(value);
            visit(default);
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            visit(condition);
            visit(then_expr);
            visit(else_expr);
        }
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::NamedArg { value: inner, .. } => visit(inner),
        ExprKind::ArrayAccess { array, index } => {
            visit(array);
            visit(index);
        }
        ExprKind::ArrayLiteral(elements) | ExprKind::NewObject { args: elements, .. } => {
            elements.iter().for_each(|element| visit(element));
        }
        ExprKind::ArrayLiteralAssoc(pairs) => {
            for (key, value) in pairs {
                visit(key);
                visit(value);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                match entry {
                    ArrayEntry::Spread(value) | ArrayEntry::Value(value) | ArrayEntry::Reference(value) => visit(value),
                    ArrayEntry::Keyed(key, value) | ArrayEntry::KeyReference(key, value) => {
                        visit(key);
                        visit(value);
                    }
                }
            }
        }
        ExprKind::Match { subject, arms, default } => {
            visit(subject);
            for (conditions, value) in arms {
                conditions.iter().for_each(|condition| visit(condition));
                visit(value);
            }
            if let Some(default) = default {
                visit(default);
            }
        }
        _ => {}
    }
}


/// Flattens every statically-known call spread before EIR operand materialization.
pub fn expand_static_call_spread_args(args: &[Expr]) -> Vec<Expr> {
    let assoc_expanded = elephc_core::call_args::expand_static_assoc_spread_args(args);
    expand_static_indexed_spread_args(&assoc_expanded)
}


/// Flattens static indexed array spreads into positional call arguments.
pub fn expand_static_indexed_spread_args(args: &[Expr]) -> Vec<Expr> {
    let mut expanded = Vec::new();
    for arg in args {
        match &arg.kind {
            ExprKind::Spread(inner) => {
                if let ExprKind::ArrayLiteral(items) = &inner.kind {
                    expanded.extend(items.iter().map(|value| {
                        Expr::new(value.kind.clone(), arg.span)
                    }));
                } else {
                    expanded.push(arg.clone());
                }
            }
            _ => expanded.push(arg.clone()),
        }
    }
    expanded
}


/// Returns true when a statement body contains an `eval(...)` call.
pub fn body_contains_eval_call(body: &[Stmt]) -> bool {
    body.iter().any(stmt_contains_eval_call)
}


/// Returns true when a statement or nested statement body contains an `eval(...)` call.
pub fn stmt_contains_eval_call(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. }
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. } => expr_contains_eval_call(expr),
        StmtKind::Return(expr) => expr.as_ref().is_some_and(expr_contains_eval_call),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. }
        | StmtKind::PropertyArrayAssign { index, value, .. } => {
            expr_contains_eval_call(index) || expr_contains_eval_call(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_contains_eval_call(target) || expr_contains_eval_call(value)
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            expr_contains_eval_call(object) || expr_contains_eval_call(value)
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_contains_eval_call(condition)
                || body_contains_eval_call(then_body)
                || elseif_clauses.iter().any(|(condition, body)| {
                    expr_contains_eval_call(condition) || body_contains_eval_call(body)
                })
                || else_body.as_ref().is_some_and(|body| body_contains_eval_call(body))
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            body_contains_eval_call(then_body)
                || else_body.as_ref().is_some_and(|body| body_contains_eval_call(body))
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            expr_contains_eval_call(condition) || body_contains_eval_call(body)
        }
        StmtKind::For { init, condition, update, body } => {
            init.as_deref().is_some_and(stmt_contains_eval_call)
                || condition.as_ref().is_some_and(expr_contains_eval_call)
                || update.as_deref().is_some_and(stmt_contains_eval_call)
                || body_contains_eval_call(body)
        }
        StmtKind::Foreach { array, body, .. } => {
            expr_contains_eval_call(array) || body_contains_eval_call(body)
        }
        StmtKind::Switch { subject, cases, default } => {
            expr_contains_eval_call(subject)
                || cases.iter().any(|(patterns, body)| {
                    patterns.iter().any(expr_contains_eval_call) || body_contains_eval_call(body)
                })
                || default.as_ref().is_some_and(|body| body_contains_eval_call(body))
        }
        StmtKind::Include { path, .. } => expr_contains_eval_call(path),
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => body_contains_eval_call(body),
        StmtKind::FunctionDecl { params, body, .. } => {
            params
                .iter()
                .any(|(_, _, default, _)| default.as_ref().is_some_and(expr_contains_eval_call))
                || body_contains_eval_call(body)
        }
        StmtKind::ClassDecl { properties, methods, constants, .. }
        | StmtKind::TraitDecl { properties, methods, constants, .. }
        | StmtKind::InterfaceDecl { properties, methods, constants, .. } => {
            properties.iter().any(|property| {
                property.default.as_ref().is_some_and(expr_contains_eval_call)
            }) || constants
                .iter()
                .any(|constant| expr_contains_eval_call(&constant.value))
                || methods.iter().any(|method| {
                    method.params.iter().any(|(_, _, default, _)| {
                        default.as_ref().is_some_and(expr_contains_eval_call)
                    }) || body_contains_eval_call(&method.body)
                })
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            body_contains_eval_call(try_body)
                || catches.iter().any(|catch_clause| body_contains_eval_call(&catch_clause.body))
                || finally_body.as_ref().is_some_and(|body| body_contains_eval_call(body))
        }
        StmtKind::EnumDecl { cases, .. } => cases
            .iter()
            .any(|case| case.value.as_ref().is_some_and(expr_contains_eval_call)),
        StmtKind::RefAssign { .. }
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::Global { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => false,
    }
}


/// Scans the top-level statements of a function body for `yield` or `yield from`.
/// Returns `true` on the first yield found at the generator's own scope.
/// Closures are skipped entirely — their yields belong to a different generator
/// and are not propagated to the enclosing function's return type.
///
/// Used by the type checker to coerce a generator function's return type to
/// `Object("Generator")` and by codegen to route the function through the
/// generator pipeline.
pub fn body_contains_yield(body: &[Stmt]) -> bool {
    body.iter().any(stmt_contains_yield)
}


/// Recursively checks each statement variant for `yield` or `yield from`.
/// Skips nested `FunctionDecl`, `ClassDecl`, `TraitDecl`, and `InterfaceDecl`
/// boundaries — a yield inside any of these is its own generator.
/// Handles all statement kinds that can recursively contain other statements
/// or expressions.
fn stmt_contains_yield(stmt: &Stmt) -> bool {
    match &stmt.kind {
        // Closures form a fresh generator scope — don't peek into them.
        StmtKind::FunctionDecl { .. } | StmtKind::ClassDecl { .. } | StmtKind::TraitDecl { .. } => false,
        StmtKind::InterfaceDecl { .. } => false,
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            try_body.iter().any(stmt_contains_yield)
                || catches.iter().any(|c| c.body.iter().any(stmt_contains_yield))
                || finally_body
                    .as_ref()
                    .map(|f| f.iter().any(stmt_contains_yield))
                    .unwrap_or(false)
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_contains_yield(condition)
                || then_body.iter().any(stmt_contains_yield)
                || elseif_clauses
                    .iter()
                    .any(|(c, b)| expr_contains_yield(c) || b.iter().any(stmt_contains_yield))
                || else_body
                    .as_ref()
                    .map(|b| b.iter().any(stmt_contains_yield))
                    .unwrap_or(false)
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            then_body.iter().any(stmt_contains_yield)
                || else_body
                    .as_ref()
                    .map(|b| b.iter().any(stmt_contains_yield))
                    .unwrap_or(false)
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            expr_contains_yield(condition) || body.iter().any(stmt_contains_yield)
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            init.as_deref().map(stmt_contains_yield).unwrap_or(false)
                || condition.as_ref().map(expr_contains_yield).unwrap_or(false)
                || update.as_deref().map(stmt_contains_yield).unwrap_or(false)
                || body.iter().any(stmt_contains_yield)
        }
        StmtKind::Foreach { array, body, .. } => {
            expr_contains_yield(array) || body.iter().any(stmt_contains_yield)
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            expr_contains_yield(subject)
                || cases.iter().any(|(vals, body)| {
                    vals.iter().any(expr_contains_yield) || body.iter().any(stmt_contains_yield)
                })
                || default
                    .as_ref()
                    .map(|d| d.iter().any(stmt_contains_yield))
                    .unwrap_or(false)
        }
        StmtKind::Synthetic(stmts) | StmtKind::NamespaceBlock { body: stmts, .. } => {
            stmts.iter().any(stmt_contains_yield)
        }
        StmtKind::Echo(e) | StmtKind::ExprStmt(e) | StmtKind::Throw(e) => expr_contains_yield(e),
        StmtKind::Assign { value, .. }
        | StmtKind::TypedAssign { value, .. }
        | StmtKind::ConstDecl { value, .. }
        | StmtKind::ListUnpack { value, .. }
        | StmtKind::StaticVar { init: value, .. } => expr_contains_yield(value),
        StmtKind::ArrayAssign { index, value, .. } => {
            expr_contains_yield(index) || expr_contains_yield(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_contains_yield(target) || expr_contains_yield(value)
        }
        StmtKind::ArrayPush { value, .. } => expr_contains_yield(value),
        StmtKind::Return(opt) => opt.as_ref().map(expr_contains_yield).unwrap_or(false),
        StmtKind::Include { path, .. } => expr_contains_yield(path),
        StmtKind::PropertyAssign { object, value, .. } => {
            expr_contains_yield(object) || expr_contains_yield(value)
        }
        StmtKind::PropertyArrayPush { object, value, .. } => {
            expr_contains_yield(object) || expr_contains_yield(value)
        }
        StmtKind::PropertyArrayAssign { object, index, value, .. } => {
            expr_contains_yield(object) || expr_contains_yield(index) || expr_contains_yield(value)
        }
        StmtKind::StaticPropertyAssign { value, .. }
        | StmtKind::StaticPropertyArrayPush { value, .. } => expr_contains_yield(value),
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            expr_contains_yield(index) || expr_contains_yield(value)
        }
        _ => false,
    }
}


/// Returns whether a declared type annotation names `callable`, alone, nullable or as a union
/// member.
pub fn type_expr_declares_callable(type_expr: &TypeExpr) -> bool {
    match type_expr {
        TypeExpr::Named(name) => name.as_str().eq_ignore_ascii_case("callable"),
        TypeExpr::Nullable(inner) => type_expr_declares_callable(inner),
        TypeExpr::Union(members) => members.iter().any(type_expr_declares_callable),
        _ => false,
    }
}


/// (class_name, parent_name) — every SPL exception is a marker subclass that
/// inherits constructor, getMessage, and the message property from Exception
/// transitively.
pub const SPL_EXCEPTION_HIERARCHY: &[(&str, &str)] = &[
    ("LogicException", "Exception"),
    ("BadFunctionCallException", "LogicException"),
    ("BadMethodCallException", "BadFunctionCallException"),
    ("DomainException", "LogicException"),
    ("InvalidArgumentException", "LogicException"),
    ("LengthException", "LogicException"),
    ("OutOfRangeException", "LogicException"),
    ("RuntimeException", "Exception"),
    ("OutOfBoundsException", "RuntimeException"),
    ("OverflowException", "RuntimeException"),
    ("RangeException", "RuntimeException"),
    ("UnderflowException", "RuntimeException"),
    ("UnexpectedValueException", "RuntimeException"),
];

/// The hierarchy, for `builtin_throwable_gate` to check its own copy against.
///
/// The gate needs the parent EDGES to close a named exception over its ancestors, and a gate
/// Returns true when an expression contains an `eval(...)` call.
pub fn expr_contains_eval_call(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Runtime(runtime) => runtime.exprs().any(expr_contains_eval_call),
        ExprKind::Reference(inner) => expr_contains_eval_call(inner),
        ExprKind::FunctionCall { name, args } => {
            is_eval_call_name(name) || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::BinaryOp { left, right, .. } => {
            expr_contains_eval_call(left) || expr_contains_eval_call(right)
        }
        ExprKind::InstanceOf { value, target } => {
            expr_contains_eval_call(value) || instance_of_target_contains_eval_call(target)
        }
        ExprKind::Negate(expr)
        | ExprKind::Not(expr)
        | ExprKind::BitNot(expr)
        | ExprKind::Throw(expr)
        | ExprKind::Clone(expr)
        | ExprKind::ErrorSuppress(expr)
        | ExprKind::Print(expr)
        | ExprKind::Spread(expr)
        | ExprKind::Cast { expr, .. }
        | ExprKind::PtrCast { expr, .. }
        | ExprKind::BufferNew { len: expr, .. }
        | ExprKind::ObjectClassName { object: expr }
        | ExprKind::YieldFrom(expr) => expr_contains_eval_call(expr),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe { value, callable: default }
        | ExprKind::ArrayAccess { array: value, index: default } => {
            expr_contains_eval_call(value) || expr_contains_eval_call(default)
        }
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            expr_contains_eval_call(target)
                || expr_contains_eval_call(value)
                || result_target.as_ref().is_some_and(|target| expr_contains_eval_call(target))
                || body_contains_eval_call(prelude)
        }
        ExprKind::ArrayLiteral(items) => items.iter().any(expr_contains_eval_call),
        ExprKind::ArrayLiteralAssoc(entries) => entries
            .iter()
            .any(|(key, value)| expr_contains_eval_call(key) || expr_contains_eval_call(value)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(expr_contains_eval_call),
        ExprKind::Match { subject, arms, default } => {
            expr_contains_eval_call(subject)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(expr_contains_eval_call) || expr_contains_eval_call(value)
                })
                || default.as_ref().is_some_and(|default| expr_contains_eval_call(default))
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            expr_contains_eval_call(condition)
                || expr_contains_eval_call(then_expr)
                || expr_contains_eval_call(else_expr)
        }
        ExprKind::Closure { params, body, .. } => {
            params
                .iter()
                .any(|(_, _, default, _)| default.as_ref().is_some_and(expr_contains_eval_call))
                || body_contains_eval_call(body)
        }
        ExprKind::NamedArg { value, .. } => expr_contains_eval_call(value),
        ExprKind::ClosureCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => args.iter().any(expr_contains_eval_call),
        ExprKind::ExprCall { callee, args } => {
            expr_contains_eval_call(callee) || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_contains_eval_call(name_expr) || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::NewDynamicObject { class_name, args, .. } => {
            expr_contains_eval_call(class_name) || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_contains_eval_call(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_contains_eval_call(object) || expr_contains_eval_call(property)
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_contains_eval_call(object) || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            expr_contains_eval_call(object)
                || expr_contains_eval_call(method)
                || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::FirstClassCallable(target) => callable_target_contains_eval_call(target),
        ExprKind::Yield { key, value } => {
            key.as_ref().is_some_and(|key| expr_contains_eval_call(key))
                || value.as_ref().is_some_and(|value| expr_contains_eval_call(value))
        }
        ExprKind::IncludeValue { path, .. } => expr_contains_eval_call(path),
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::ConstRef(_)
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::This
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => false,
    }
}


/// Recursively checks each expression variant for `yield` or `yield from`.
/// Skips `Closure` expressions — a yield inside a closure belongs to that
/// closure's generator scope. Handles all expression kinds that can contain
/// nested expressions.
/// Returns `true` on the first match.
fn expr_contains_yield(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Yield { .. } | ExprKind::YieldFrom(_) => true,
        // Don't peek into closures — their yields belong to a different generator scope.
        ExprKind::Closure { .. } => false,
        ExprKind::BinaryOp { left, right, .. } => {
            expr_contains_yield(left) || expr_contains_yield(right)
        }
        ExprKind::InstanceOf { value, .. } => expr_contains_yield(value),
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. } => expr_contains_yield(inner),
        ExprKind::NullCoalesce { value, default } => {
            expr_contains_yield(value) || expr_contains_yield(default)
        }
        ExprKind::Pipe { value, callable } => {
            expr_contains_yield(value) || expr_contains_yield(callable)
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::StaticMethodCall { args, .. } => args.iter().any(expr_contains_yield),
        ExprKind::ExprCall { callee, args } => {
            expr_contains_yield(callee) || args.iter().any(expr_contains_yield)
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_contains_yield(object) || args.iter().any(expr_contains_yield)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            expr_contains_yield(object)
                || expr_contains_yield(method)
                || args.iter().any(expr_contains_yield)
        }
        ExprKind::ArrayLiteral(items) => items.iter().any(expr_contains_yield),
        ExprKind::ArrayLiteralAssoc(pairs) => pairs
            .iter()
            .any(|(k, v)| expr_contains_yield(k) || expr_contains_yield(v)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(expr_contains_yield),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            expr_contains_yield(subject)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(expr_contains_yield) || expr_contains_yield(value)
                })
                || default.as_ref().map(|d| expr_contains_yield(d)).unwrap_or(false)
        }
        ExprKind::ArrayAccess { array, index } => {
            expr_contains_yield(array) || expr_contains_yield(index)
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            expr_contains_yield(condition)
                || expr_contains_yield(then_expr)
                || expr_contains_yield(else_expr)
        }
        ExprKind::ShortTernary { value, default } => {
            expr_contains_yield(value) || expr_contains_yield(default)
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_contains_yield(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_contains_yield(object) || expr_contains_yield(property)
        }
        ExprKind::NamedArg { value, .. } => expr_contains_yield(value),
        ExprKind::BufferNew { len, .. } => expr_contains_yield(len),
        _ => false,
    }
}

/// Returns true when an `instanceof` target expression contains an `eval(...)` call.
pub fn instance_of_target_contains_eval_call(target: &InstanceOfTarget) -> bool {
    match target {
        InstanceOfTarget::Name(_) => false,
        InstanceOfTarget::Generic(_) => false,
        InstanceOfTarget::Expr(expr) => expr_contains_eval_call(expr),
    }
}


/// Returns true when a first-class callable target contains an `eval(...)` call.
pub fn callable_target_contains_eval_call(target: &CallableTarget) -> bool {
    match target {
        CallableTarget::Function(_) | CallableTarget::StaticMethod { .. } => false,
        CallableTarget::Method { object, .. } => expr_contains_eval_call(object),
    }
}


/// Returns true when a function call name resolves to PHP's `eval` construct.
pub fn is_eval_call_name(name: &Name) -> bool {
    php_symbol_key(name.as_str().trim_start_matches('\\')) == "eval"
}


/// Returns true when any statement body in `body` contains a `try` (with catches or a
/// finally), descending into every nested body and expression so a `try` inside a closure
/// literal counts too. Short-circuits on the first hit.
pub fn body_contains_try(body: &[Stmt]) -> bool {
    body.iter().any(stmt_contains_try)
}

/// Returns true when `stmt` or anything nested inside it is a `try` statement.
///
/// Exhaustive on `StmtKind` and `ExprKind` on purpose, like the other probes: a new variant
/// that can hold a body has to be classified here rather than silently skipped.
fn stmt_contains_try(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Try { .. } => true,
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_contains_try(condition)
                || then_body.iter().any(stmt_contains_try)
                || elseif_clauses
                    .iter()
                    .any(|(condition, body)| {
                        expr_contains_try(condition) || body.iter().any(stmt_contains_try)
                    })
                || else_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_contains_try))
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            then_body.iter().any(stmt_contains_try)
                || else_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_contains_try))
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            expr_contains_try(condition) || body.iter().any(stmt_contains_try)
        }
        StmtKind::Foreach { array, body, .. } => {
            expr_contains_try(array) || body.iter().any(stmt_contains_try)
        }
        StmtKind::FunctionDecl { params, body, .. } => {
            params.iter().any(|(_, _, default, _)| {
                default.as_ref().is_some_and(expr_contains_try)
            }) || body.iter().any(stmt_contains_try)
        }
        StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => body.iter().any(stmt_contains_try),
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_contains_try)
                || condition.as_ref().is_some_and(expr_contains_try)
                || update.as_deref().is_some_and(stmt_contains_try)
                || body.iter().any(stmt_contains_try)
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            expr_contains_try(subject)
                || cases.iter().any(|(labels, body)| {
                    labels.iter().any(expr_contains_try) || body.iter().any(stmt_contains_try)
                })
                || default
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_contains_try))
        }
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. }
        | StmtKind::EnumDecl { methods, .. } => {
            methods.iter().any(|method| method.body.iter().any(stmt_contains_try))
        }
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Return(Some(expr))
        | StmtKind::Include { path: expr, .. } => expr_contains_try(expr),
        StmtKind::Assign { value, .. }
        | StmtKind::TypedAssign { value, .. }
        | StmtKind::ConstDecl { value, .. }
        | StmtKind::ListUnpack { value, .. }
        | StmtKind::ArrayPush { value, .. }
        | StmtKind::StaticPropertyAssign { value, .. }
        | StmtKind::StaticPropertyArrayPush { value, .. } => expr_contains_try(value),
        StmtKind::RefAssign { source, .. } => expr_contains_try(source),
        StmtKind::StaticVar { init, .. } => expr_contains_try(init),
        StmtKind::ArrayAssign { index, value, .. } => {
            expr_contains_try(index) || expr_contains_try(value)
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            expr_contains_try(index) || expr_contains_try(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_contains_try(target) || expr_contains_try(value)
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            expr_contains_try(object) || expr_contains_try(value)
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            expr_contains_try(object)
                || expr_contains_try(index)
                || expr_contains_try(value)
        }
        StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. }
        | StmtKind::Return(None)
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::Global { .. } => false,
    }
}

/// Returns true when `expr` holds a closure or assignment prelude whose body contains a
/// `try`. Exhaustive on `ExprKind` for the same reason `stmt_contains_try` is exhaustive on
/// `StmtKind`.
fn expr_contains_try(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Runtime(runtime) => runtime.exprs().any(expr_contains_try),
        ExprKind::Reference(inner) => expr_contains_try(inner),
        ExprKind::NewGeneric { args, .. } => args.iter().any(expr_contains_try),
        ExprKind::Closure { params, body, .. } => {
            params.iter().any(|(_, _, default, _)| {
                default.as_ref().is_some_and(expr_contains_try)
            }) || body.iter().any(stmt_contains_try)
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            prelude.iter().any(stmt_contains_try)
                || expr_contains_try(target)
                || expr_contains_try(value)
                || result_target.as_deref().is_some_and(expr_contains_try)
        }
        ExprKind::BinaryOp { left, right, .. } => {
            expr_contains_try(left) || expr_contains_try(right)
        }
        ExprKind::InstanceOf { value, .. }
        | ExprKind::Negate(value)
        | ExprKind::Not(value)
        | ExprKind::BitNot(value)
        | ExprKind::Throw(value)
        | ExprKind::ErrorSuppress(value)
        | ExprKind::Print(value)
        | ExprKind::Cast { expr: value, .. }
        | ExprKind::NamedArg { value, .. }
        | ExprKind::IncludeValue { path: value, .. }
        | ExprKind::Spread(value)
        | ExprKind::Clone(value)
        | ExprKind::PropertyAccess { object: value, .. }
        | ExprKind::NullsafePropertyAccess { object: value, .. }
        | ExprKind::PtrCast { expr: value, .. }
        | ExprKind::BufferNew { len: value, .. }
        | ExprKind::ObjectClassName { object: value }
        | ExprKind::YieldFrom(value) => expr_contains_try(value),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            expr_contains_try(value) || expr_contains_try(default)
        }
        ExprKind::Pipe { value, callable } => {
            expr_contains_try(value) || expr_contains_try(callable)
        }
        ExprKind::ArrayAccess { array, index } => {
            expr_contains_try(array) || expr_contains_try(index)
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_contains_try(object) || expr_contains_try(property)
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            expr_contains_try(condition)
                || expr_contains_try(then_expr)
                || expr_contains_try(else_expr)
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            expr_contains_try(subject)
                || arms.iter().any(|(conditions, result)| {
                    conditions.iter().any(expr_contains_try) || expr_contains_try(result)
                })
                || default.as_deref().is_some_and(expr_contains_try)
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::ArrayLiteral(args) => args.iter().any(expr_contains_try),
        ExprKind::ArrayLiteralAssoc(entries) => entries
            .iter()
            .any(|(key, value)| expr_contains_try(key) || expr_contains_try(value)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .any(|entry| entry.exprs().any(expr_contains_try)),
        ExprKind::ExprCall { callee, args } => {
            expr_contains_try(callee) || args.iter().any(expr_contains_try)
        }
        ExprKind::NewDynamic {
            name_expr: receiver,
            args,
        }
        | ExprKind::NewDynamicObject {
            class_name: receiver,
            args,
            ..
        }
        | ExprKind::MethodCall {
            object: receiver,
            args,
            ..
        }
        | ExprKind::NullsafeMethodCall {
            object: receiver,
            args,
            ..
        } => expr_contains_try(receiver) || args.iter().any(expr_contains_try),
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            expr_contains_try(object)
                || expr_contains_try(method)
                || args.iter().any(expr_contains_try)
        }
        ExprKind::Yield { key, value } => {
            key.as_deref().is_some_and(expr_contains_try)
                || value.as_deref().is_some_and(expr_contains_try)
        }
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::ConstRef(_)
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::This
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => false,
    }
}
