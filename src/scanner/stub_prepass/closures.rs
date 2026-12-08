//! Purpose:
//! Unused-closure prepass: finds local variable reads per PHP scope and clears direct
//! closure/arrow assignments whose variable is never read.
//!
//! Called from:
//! - `crate::scanner::stub_prepass::prepare_stub_program`.
//!
//! Key details:
//! - `$GLOBALS`, runtime eval, include, and symbol-table introspection disable stripping.
//! - Arrow bodies contribute their outer reads to the enclosing scope.

use std::collections::HashSet;

use crate::parser::ast::{CallableTarget, Expr, ExprKind, InstanceOfTarget, Stmt, StmtKind};

/// Clears bodies of closure literals assigned to variables that are never read in their scope.
pub(super) fn strip_unused_closures(program: &mut [Stmt]) {
    let mut escaped = HashSet::new();
    let mut dynamic = false;
    collect_nested_global_escapes(program, &mut escaped, &mut dynamic);
    if dynamic {
        return;
    }
    process_scope_with_escaped(program, &escaped);
}

/// Collects names made global-visible by `global` declarations anywhere in the program and
/// flags nested symbol-table introspection, so a nested function cannot hide a live closure.
fn collect_nested_global_escapes(
    statements: &[Stmt],
    escaped: &mut HashSet<String>,
    dynamic: &mut bool,
) {
    for statement in statements {
        collect_nested_global_stmt(statement, escaped, dynamic);
    }
}

/// Walks one statement (including declaration bodies and expression closures) for escapes.
fn collect_nested_global_stmt(
    statement: &Stmt,
    escaped: &mut HashSet<String>,
    dynamic: &mut bool,
) {
    match &statement.kind {
        StmtKind::Global { vars } => {
            escaped.extend(vars.iter().cloned());
        }
        StmtKind::FunctionDecl { body, params, .. } => {
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_nested_global_expr(default, escaped, dynamic);
                }
            }
            collect_nested_global_escapes(body, escaped, dynamic);
        }
        StmtKind::ClassDecl { methods, properties, .. }
        | StmtKind::TraitDecl { methods, properties, .. }
        | StmtKind::InterfaceDecl { methods, properties, .. } => {
            for property in properties {
                if let Some(default) = &property.default {
                    collect_nested_global_expr(default, escaped, dynamic);
                }
            }
            for method in methods {
                for (_, _, default, _) in &method.params {
                    if let Some(default) = default {
                        collect_nested_global_expr(default, escaped, dynamic);
                    }
                }
                collect_nested_global_escapes(&method.body, escaped, dynamic);
            }
        }
        StmtKind::EnumDecl { methods, .. } => {
            for method in methods {
                collect_nested_global_escapes(&method.body, escaped, dynamic);
            }
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_nested_global_expr(condition, escaped, dynamic);
            collect_nested_global_escapes(then_body, escaped, dynamic);
            for (condition, body) in elseif_clauses {
                collect_nested_global_expr(condition, escaped, dynamic);
                collect_nested_global_escapes(body, escaped, dynamic);
            }
            if let Some(body) = else_body {
                collect_nested_global_escapes(body, escaped, dynamic);
            }
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            collect_nested_global_escapes(then_body, escaped, dynamic);
            if let Some(body) = else_body {
                collect_nested_global_escapes(body, escaped, dynamic);
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            collect_nested_global_expr(condition, escaped, dynamic);
            collect_nested_global_escapes(body, escaped, dynamic);
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                collect_nested_global_stmt(init, escaped, dynamic);
            }
            if let Some(condition) = condition {
                collect_nested_global_expr(condition, escaped, dynamic);
            }
            if let Some(update) = update {
                collect_nested_global_stmt(update, escaped, dynamic);
            }
            collect_nested_global_escapes(body, escaped, dynamic);
        }
        StmtKind::Foreach { array, body, .. } => {
            collect_nested_global_expr(array, escaped, dynamic);
            collect_nested_global_escapes(body, escaped, dynamic);
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            collect_nested_global_expr(subject, escaped, dynamic);
            for (conditions, body) in cases {
                for condition in conditions {
                    collect_nested_global_expr(condition, escaped, dynamic);
                }
                collect_nested_global_escapes(body, escaped, dynamic);
            }
            if let Some(body) = default {
                collect_nested_global_escapes(body, escaped, dynamic);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            collect_nested_global_escapes(try_body, escaped, dynamic);
            for catch in catches {
                collect_nested_global_escapes(&catch.body, escaped, dynamic);
            }
            if let Some(body) = finally_body {
                collect_nested_global_escapes(body, escaped, dynamic);
            }
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => {
            collect_nested_global_escapes(body, escaped, dynamic);
        }
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. }
        | StmtKind::RefAssign { source: expr, .. }
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::Include { path: expr, .. }
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. } => {
            collect_nested_global_expr(expr, escaped, dynamic);
        }
        StmtKind::Return(Some(expr)) => collect_nested_global_expr(expr, escaped, dynamic),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            collect_nested_global_expr(index, escaped, dynamic);
            collect_nested_global_expr(value, escaped, dynamic);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            collect_nested_global_expr(target, escaped, dynamic);
            collect_nested_global_expr(value, escaped, dynamic);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_nested_global_expr(object, escaped, dynamic);
            collect_nested_global_expr(value, escaped, dynamic);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            collect_nested_global_expr(object, escaped, dynamic);
            collect_nested_global_expr(index, escaped, dynamic);
            collect_nested_global_expr(value, escaped, dynamic);
        }
        _ => {}
    }
}

/// Walks one expression for nested closures, assignment preludes, and `$GLOBALS` reads.
fn collect_nested_global_expr(
    expr: &Expr,
    escaped: &mut HashSet<String>,
    dynamic: &mut bool,
) {
    match &expr.kind {
        ExprKind::Variable(name) if name == "GLOBALS" => {
            *dynamic = true;
        }
        ExprKind::FunctionCall { name, args } => {
            let key = crate::names::php_symbol_key(name.as_str().trim_start_matches('\\'));
            if matches!(
                key.as_str(),
                "eval" | "compact" | "get_defined_vars" | "extract" | "parse_str"
            ) {
                *dynamic = true;
            }
            for arg in args {
                collect_nested_global_expr(arg, escaped, dynamic);
            }
        }
        ExprKind::Closure { body, .. } => {
            collect_nested_global_escapes(body, escaped, dynamic);
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            collect_nested_global_expr(target, escaped, dynamic);
            collect_nested_global_expr(value, escaped, dynamic);
            if let Some(target) = result_target {
                collect_nested_global_expr(target, escaped, dynamic);
            }
            collect_nested_global_escapes(prelude, escaped, dynamic);
        }
        ExprKind::BinaryOp { left, right, .. } => {
            collect_nested_global_expr(left, escaped, dynamic);
            collect_nested_global_expr(right, escaped, dynamic);
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            collect_nested_global_expr(value, escaped, dynamic);
            collect_nested_global_expr(default, escaped, dynamic);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_nested_global_expr(condition, escaped, dynamic);
            collect_nested_global_expr(then_expr, escaped, dynamic);
            collect_nested_global_expr(else_expr, escaped, dynamic);
        }
        ExprKind::Pipe { value, callable } => {
            collect_nested_global_expr(value, escaped, dynamic);
            collect_nested_global_expr(callable, escaped, dynamic);
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            collect_nested_global_expr(object, escaped, dynamic);
            for arg in args {
                collect_nested_global_expr(arg, escaped, dynamic);
            }
        }
        ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::ClosureCall { args, .. } => {
            for arg in args {
                collect_nested_global_expr(arg, escaped, dynamic);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_nested_global_expr(array, escaped, dynamic);
            collect_nested_global_expr(index, escaped, dynamic);
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                collect_nested_global_expr(item, escaped, dynamic);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                collect_nested_global_expr(key, escaped, dynamic);
                collect_nested_global_expr(value, escaped, dynamic);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for value in entry.exprs() {
                    collect_nested_global_expr(value, escaped, dynamic);
                }
            }
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            collect_nested_global_expr(subject, escaped, dynamic);
            for (conditions, value) in arms {
                for condition in conditions {
                    collect_nested_global_expr(condition, escaped, dynamic);
                }
                collect_nested_global_expr(value, escaped, dynamic);
            }
            if let Some(default) = default {
                collect_nested_global_expr(default, escaped, dynamic);
            }
        }
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs() {
                collect_nested_global_expr(value, escaped, dynamic);
            }
        }
        ExprKind::Reference(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::Clone(inner)
        | ExprKind::YieldFrom(inner)
        | ExprKind::IncludeValue { path: inner, .. }
        | ExprKind::InstanceOf { value: inner, .. } => {
            collect_nested_global_expr(inner, escaped, dynamic);
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_nested_global_expr(object, escaped, dynamic);
            collect_nested_global_expr(property, escaped, dynamic);
        }
        ExprKind::ExprCall { callee, args } => {
            collect_nested_global_expr(callee, escaped, dynamic);
            for arg in args {
                collect_nested_global_expr(arg, escaped, dynamic);
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            collect_nested_global_expr(name_expr, escaped, dynamic);
            for arg in args {
                collect_nested_global_expr(arg, escaped, dynamic);
            }
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            collect_nested_global_expr(class_name, escaped, dynamic);
            for arg in args {
                collect_nested_global_expr(arg, escaped, dynamic);
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            collect_nested_global_expr(object, escaped, dynamic);
            collect_nested_global_expr(method, escaped, dynamic);
            for arg in args {
                collect_nested_global_expr(arg, escaped, dynamic);
            }
        }
        _ => {}
    }
}

/// Analyzes one PHP variable scope, treating names that can escape through by-ref parameters,
/// by-ref captures, or `global` declarations as read.
fn process_scope_with_escaped(statements: &mut [Stmt], escaped: &HashSet<String>) {
    let mut reads = escaped.clone();
    let mut introspection = false;
    for statement in statements.iter() {
        collect_stmt_reads(statement, &mut reads, &mut introspection);
    }
    process_statements_in_scope(statements, &reads, introspection);
}

/// Unwraps transparent expression wrappers that preserve a closure literal's identity.
fn unwrap_transparent_expr_mut(expr: &mut Expr) -> &mut Expr {
    let transparent = matches!(
        &expr.kind,
        ExprKind::ErrorSuppress(_) | ExprKind::Reference(_) | ExprKind::NamedArg { .. }
    );
    if !transparent {
        return expr;
    }
    let inner = match &mut expr.kind {
        ExprKind::ErrorSuppress(inner)
        | ExprKind::Reference(inner)
        | ExprKind::NamedArg { value: inner, .. } => inner.as_mut(),
        _ => unreachable!("checked transparent wrapper above"),
    };
    unwrap_transparent_expr_mut(inner)
}

/// Processes statements inside one scope, descending into control flow but opening a fresh
/// scope for declarations and closure literals.
fn process_statements_in_scope(
    statements: &mut [Stmt],
    reads: &HashSet<String>,
    introspection: bool,
) {
    for statement in statements {
        match &mut statement.kind {
            StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
                if !introspection && !reads.contains(name) {
                    if let ExprKind::Closure { params, body, .. } =
                        &mut unwrap_transparent_expr_mut(value).kind
                    {
                        body.clear();
                        clear_defaults(params);
                        continue;
                    }
                }
                process_expr_scopes(value, reads, introspection);
                // Even a read closure keeps its body; only its parameter defaults are eligible
                // for the supplied-default prepass, which runs after this closure prepass.
            }
            StmtKind::FunctionDecl { params, body, .. } => {
                let escaped: HashSet<String> = params
                    .iter()
                    .filter(|(_, _, _, by_ref)| *by_ref)
                    .map(|(name, _, _, _)| name.clone())
                    .collect();
                for (_, _, default, _) in params {
                    if let Some(default) = default {
                        process_expr_scopes(default, reads, introspection);
                    }
                }
                process_scope_with_escaped(body, &escaped);
            }
            StmtKind::ClassDecl { methods, .. }
            | StmtKind::TraitDecl { methods, .. }
            | StmtKind::InterfaceDecl { methods, .. }
            | StmtKind::EnumDecl { methods, .. } => {
                for method in methods {
                    let escaped: HashSet<String> = method
                        .params
                        .iter()
                        .filter(|(_, _, _, by_ref)| *by_ref)
                        .map(|(name, _, _, _)| name.clone())
                        .collect();
                    process_scope_with_escaped(&mut method.body, &escaped);
                }
            }
            StmtKind::Echo(expr)
            | StmtKind::Throw(expr)
            | StmtKind::ExprStmt(expr)
            | StmtKind::RefAssign { source: expr, .. }
            | StmtKind::ConstDecl { value: expr, .. }
            | StmtKind::ListUnpack { value: expr, .. }
            | StmtKind::StaticVar { init: expr, .. }
            | StmtKind::Include { path: expr, .. }
            | StmtKind::ArrayPush { value: expr, .. }
            | StmtKind::StaticPropertyAssign { value: expr, .. }
            | StmtKind::StaticPropertyArrayPush { value: expr, .. } => {
                process_expr_scopes(expr, reads, introspection);
            }
            StmtKind::Return(Some(expr)) => process_expr_scopes(expr, reads, introspection),
            StmtKind::ArrayAssign { index, value, .. } => {
                process_expr_scopes(index, reads, introspection);
                process_expr_scopes(value, reads, introspection);
            }
            StmtKind::NestedArrayAssign { target, value } => {
                process_expr_scopes(target, reads, introspection);
                process_expr_scopes(value, reads, introspection);
            }
            StmtKind::PropertyAssign { object, value, .. }
            | StmtKind::PropertyArrayPush { object, value, .. } => {
                process_expr_scopes(object, reads, introspection);
                process_expr_scopes(value, reads, introspection);
            }
            StmtKind::PropertyArrayAssign {
                object,
                index,
                value,
                ..
            } => {
                process_expr_scopes(object, reads, introspection);
                process_expr_scopes(index, reads, introspection);
                process_expr_scopes(value, reads, introspection);
            }
            StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
                process_expr_scopes(index, reads, introspection);
                process_expr_scopes(value, reads, introspection);
            }
            StmtKind::If {
                condition,
                then_body,
                elseif_clauses,
                else_body,
            } => {
                process_expr_scopes(condition, reads, introspection);
                process_statements_in_scope(then_body, reads, introspection);
                for (condition, body) in elseif_clauses {
                    process_expr_scopes(condition, reads, introspection);
                    process_statements_in_scope(body, reads, introspection);
                }
                if let Some(body) = else_body {
                    process_statements_in_scope(body, reads, introspection);
                }
            }
            StmtKind::IfDef {
                then_body, else_body, ..
            } => {
                process_statements_in_scope(then_body, reads, introspection);
                if let Some(body) = else_body {
                    process_statements_in_scope(body, reads, introspection);
                }
            }
            StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
                process_expr_scopes(condition, reads, introspection);
                process_statements_in_scope(body, reads, introspection);
            }
            StmtKind::For {
                init,
                condition,
                update,
                body,
            } => {
                if let Some(init) = init {
                    process_statements_in_scope(std::slice::from_mut(init), reads, introspection);
                }
                if let Some(condition) = condition {
                    process_expr_scopes(condition, reads, introspection);
                }
                if let Some(update) = update {
                    process_statements_in_scope(std::slice::from_mut(update), reads, introspection);
                }
                process_statements_in_scope(body, reads, introspection);
            }
            StmtKind::Foreach { array, body, .. } => {
                process_expr_scopes(array, reads, introspection);
                process_statements_in_scope(body, reads, introspection);
            }
            StmtKind::Switch {
                subject,
                cases,
                default,
            } => {
                process_expr_scopes(subject, reads, introspection);
                for (conditions, body) in cases {
                    for condition in conditions {
                        process_expr_scopes(condition, reads, introspection);
                    }
                    process_statements_in_scope(body, reads, introspection);
                }
                if let Some(body) = default {
                    process_statements_in_scope(body, reads, introspection);
                }
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                process_statements_in_scope(try_body, reads, introspection);
                for catch in catches {
                    process_statements_in_scope(&mut catch.body, reads, introspection);
                }
                if let Some(body) = finally_body {
                    process_statements_in_scope(body, reads, introspection);
                }
            }
            StmtKind::Synthetic(body)
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. } => {
                process_statements_in_scope(body, reads, introspection);
            }
            _ => {}
        }
    }
}

/// Processes closure bodies nested inside expressions as fresh scopes.
fn process_expr_scopes(expr: &mut Expr, reads: &HashSet<String>, introspection: bool) {
    match &mut expr.kind {
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs_mut() {
                process_expr_scopes(value, reads, introspection);
            }
        }
        ExprKind::Reference(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::PropertyAccess { object: inner, .. }
        | ExprKind::NullsafePropertyAccess { object: inner, .. }
        | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::Clone(inner)
        | ExprKind::YieldFrom(inner)
        | ExprKind::IncludeValue { path: inner, .. } => {
            process_expr_scopes(inner, reads, introspection);
        }
        ExprKind::BinaryOp { left, right, .. } => {
            process_expr_scopes(left, reads, introspection);
            process_expr_scopes(right, reads, introspection);
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            process_expr_scopes(value, reads, introspection);
            process_expr_scopes(default, reads, introspection);
        }
        ExprKind::Pipe { value, callable } => {
            process_expr_scopes(value, reads, introspection);
            process_expr_scopes(callable, reads, introspection);
        }
        ExprKind::InstanceOf { value, target } => {
            process_expr_scopes(value, reads, introspection);
            if let InstanceOfTarget::Expr(target) = target {
                process_expr_scopes(target, reads, introspection);
            }
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            process_expr_scopes(target, reads, introspection);
            process_expr_scopes(value, reads, introspection);
            if let Some(result_target) = result_target {
                process_expr_scopes(result_target, reads, introspection);
            }
            process_statements_in_scope(prelude, reads, introspection);
        }
        ExprKind::ArrayAccess { array, index } => {
            process_expr_scopes(array, reads, introspection);
            process_expr_scopes(index, reads, introspection);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            process_expr_scopes(condition, reads, introspection);
            process_expr_scopes(then_expr, reads, introspection);
            process_expr_scopes(else_expr, reads, introspection);
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                process_expr_scopes(item, reads, introspection);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                process_expr_scopes(key, reads, introspection);
                process_expr_scopes(value, reads, introspection);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for value in entry.exprs_mut() {
                    process_expr_scopes(value, reads, introspection);
                }
            }
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            process_expr_scopes(subject, reads, introspection);
            for (conditions, body) in arms {
                for condition in conditions {
                    process_expr_scopes(condition, reads, introspection);
                }
                process_expr_scopes(body, reads, introspection);
            }
            if let Some(default) = default {
                process_expr_scopes(default, reads, introspection);
            }
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            process_expr_scopes(object, reads, introspection);
            process_expr_scopes(property, reads, introspection);
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            process_expr_scopes(object, reads, introspection);
            for arg in args {
                process_expr_scopes(arg, reads, introspection);
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            process_expr_scopes(object, reads, introspection);
            process_expr_scopes(method, reads, introspection);
            for arg in args {
                process_expr_scopes(arg, reads, introspection);
            }
        }
        ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::ClosureCall { args, .. } => {
            for arg in args {
                process_expr_scopes(arg, reads, introspection);
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            process_expr_scopes(name_expr, reads, introspection);
            for arg in args {
                process_expr_scopes(arg, reads, introspection);
            }
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            process_expr_scopes(class_name, reads, introspection);
            for arg in args {
                process_expr_scopes(arg, reads, introspection);
            }
        }
        ExprKind::ExprCall { callee, args } => {
            process_expr_scopes(callee, reads, introspection);
            for arg in args {
                process_expr_scopes(arg, reads, introspection);
            }
        }
        ExprKind::FunctionCall { args, .. } => {
            for arg in args {
                process_expr_scopes(arg, reads, introspection);
            }
        }
        ExprKind::BufferNew { len, .. } => process_expr_scopes(len, reads, introspection),
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                process_expr_scopes(key, reads, introspection);
            }
            if let Some(value) = value {
                process_expr_scopes(value, reads, introspection);
            }
        }
        ExprKind::Closure { params, capture_refs, body, .. } => {
            let mut escaped: HashSet<String> = capture_refs.iter().cloned().collect();
            escaped.extend(
                params
                    .iter()
                    .filter(|(_, _, _, by_ref)| *by_ref)
                    .map(|(name, _, _, _)| name.clone()),
            );
            process_scope_with_escaped(body, &escaped);
        }
        ExprKind::FirstClassCallable(CallableTarget::Method { object, .. }) => {
            process_expr_scopes(object, reads, introspection);
        }
        _ => {}
    }
}

/// Collects every variable a statement list reads in the current scope, stopping at nested
/// declaration/closure bodies; also tracks constructs that could read variables dynamically.
fn collect_stmt_reads(
    statement: &Stmt,
    reads: &mut HashSet<String>,
    introspection: &mut bool,
) {
    match &statement.kind {
        StmtKind::FunctionDecl { .. } => {}
        StmtKind::ClassDecl { .. }
        | StmtKind::TraitDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::EnumDecl { .. } => {}
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. }
        | StmtKind::RefAssign { source: expr, .. }
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. } => {
            collect_expr_reads(expr, reads, introspection);
        }
        StmtKind::Include { path, .. } => {
            *introspection = true;
            collect_expr_reads(path, reads, introspection);
        }
        StmtKind::Return(Some(expr)) => collect_expr_reads(expr, reads, introspection),
        StmtKind::ArrayAssign { array, index, value } => {
            if array == "GLOBALS" {
                *introspection = true;
            }
            collect_expr_reads(index, reads, introspection);
            collect_expr_reads(value, reads, introspection);
        }
        StmtKind::ArrayPush { array, value } => {
            if array == "GLOBALS" {
                *introspection = true;
            }
            collect_expr_reads(value, reads, introspection);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            collect_expr_reads(target, reads, introspection);
            collect_expr_reads(value, reads, introspection);
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            collect_expr_reads(index, reads, introspection);
            collect_expr_reads(value, reads, introspection);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_expr_reads(object, reads, introspection);
            collect_expr_reads(value, reads, introspection);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            collect_expr_reads(object, reads, introspection);
            collect_expr_reads(index, reads, introspection);
            collect_expr_reads(value, reads, introspection);
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_expr_reads(condition, reads, introspection);
            collect_body_reads(then_body, reads, introspection);
            for (condition, body) in elseif_clauses {
                collect_expr_reads(condition, reads, introspection);
                collect_body_reads(body, reads, introspection);
            }
            if let Some(body) = else_body {
                collect_body_reads(body, reads, introspection);
            }
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            collect_body_reads(then_body, reads, introspection);
            if let Some(body) = else_body {
                collect_body_reads(body, reads, introspection);
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            collect_expr_reads(condition, reads, introspection);
            collect_body_reads(body, reads, introspection);
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                collect_stmt_reads(init, reads, introspection);
            }
            if let Some(condition) = condition {
                collect_expr_reads(condition, reads, introspection);
            }
            if let Some(update) = update {
                collect_stmt_reads(update, reads, introspection);
            }
            collect_body_reads(body, reads, introspection);
        }
        StmtKind::Foreach { array, body, .. } => {
            collect_expr_reads(array, reads, introspection);
            collect_body_reads(body, reads, introspection);
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            collect_expr_reads(subject, reads, introspection);
            for (conditions, body) in cases {
                for condition in conditions {
                    collect_expr_reads(condition, reads, introspection);
                }
                collect_body_reads(body, reads, introspection);
            }
            if let Some(body) = default {
                collect_body_reads(body, reads, introspection);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            collect_body_reads(try_body, reads, introspection);
            for catch in catches {
                collect_body_reads(&catch.body, reads, introspection);
            }
            if let Some(body) = finally_body {
                collect_body_reads(body, reads, introspection);
            }
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => {
            collect_body_reads(body, reads, introspection);
        }
        StmtKind::Global { vars } => {
            reads.extend(vars.iter().cloned());
            *introspection = true;
        }
        _ => {}
    }
}

/// Collects reads from one same-scope statement list.
fn collect_body_reads(
    statements: &[Stmt],
    reads: &mut HashSet<String>,
    introspection: &mut bool,
) {
    for statement in statements {
        collect_stmt_reads(statement, reads, introspection);
    }
}

/// Collects variable reads from one expression without descending into closure bodies.
fn collect_expr_reads(expr: &Expr, reads: &mut HashSet<String>, introspection: &mut bool) {
    match &expr.kind {
        ExprKind::Variable(name) => {
            if name == "GLOBALS" {
                *introspection = true;
            }
            reads.insert(name.clone());
        }
        ExprKind::Closure {
            captures,
            capture_refs,
            is_arrow,
            body,
            ..
        } => {
            reads.extend(captures.iter().cloned());
            reads.extend(capture_refs.iter().cloned());
            if *is_arrow {
                collect_body_reads(body, reads, introspection);
            }
        }
        ExprKind::Runtime(runtime) => {
            *introspection = true;
            for value in runtime.exprs() {
                collect_expr_reads(value, reads, introspection);
            }
        }
        ExprKind::Reference(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::PropertyAccess { object: inner, .. }
        | ExprKind::NullsafePropertyAccess { object: inner, .. }
        | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::Clone(inner)
        | ExprKind::YieldFrom(inner) => collect_expr_reads(inner, reads, introspection),
        ExprKind::IncludeValue { path, .. } => {
            *introspection = true;
            collect_expr_reads(path, reads, introspection);
        }
        ExprKind::BinaryOp { left, right, .. } => {
            collect_expr_reads(left, reads, introspection);
            collect_expr_reads(right, reads, introspection);
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            collect_expr_reads(value, reads, introspection);
            collect_expr_reads(default, reads, introspection);
        }
        ExprKind::Pipe { value, callable } => {
            collect_expr_reads(value, reads, introspection);
            collect_expr_reads(callable, reads, introspection);
        }
        ExprKind::InstanceOf { value, target } => {
            collect_expr_reads(value, reads, introspection);
            if let InstanceOfTarget::Expr(target) = target {
                collect_expr_reads(target, reads, introspection);
            }
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            collect_expr_reads(target, reads, introspection);
            collect_expr_reads(value, reads, introspection);
            if let Some(result_target) = result_target {
                collect_expr_reads(result_target, reads, introspection);
            }
            collect_body_reads(prelude, reads, introspection);
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_expr_reads(array, reads, introspection);
            collect_expr_reads(index, reads, introspection);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_expr_reads(condition, reads, introspection);
            collect_expr_reads(then_expr, reads, introspection);
            collect_expr_reads(else_expr, reads, introspection);
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                collect_expr_reads(item, reads, introspection);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                collect_expr_reads(key, reads, introspection);
                collect_expr_reads(value, reads, introspection);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for value in entry.exprs() {
                    collect_expr_reads(value, reads, introspection);
                }
            }
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            collect_expr_reads(subject, reads, introspection);
            for (conditions, body) in arms {
                for condition in conditions {
                    collect_expr_reads(condition, reads, introspection);
                }
                collect_expr_reads(body, reads, introspection);
            }
            if let Some(default) = default {
                collect_expr_reads(default, reads, introspection);
            }
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_expr_reads(object, reads, introspection);
            collect_expr_reads(property, reads, introspection);
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            collect_expr_reads(object, reads, introspection);
            for arg in args {
                collect_expr_reads(arg, reads, introspection);
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            collect_expr_reads(object, reads, introspection);
            collect_expr_reads(method, reads, introspection);
            for arg in args {
                collect_expr_reads(arg, reads, introspection);
            }
        }
        ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. } => {
            for arg in args {
                collect_expr_reads(arg, reads, introspection);
            }
        }
        ExprKind::ClosureCall { var, args } => {
            reads.insert(var.clone());
            for arg in args {
                collect_expr_reads(arg, reads, introspection);
            }
        }
        ExprKind::FunctionCall { name, args } => {
            let key = crate::names::php_symbol_key(name.as_str().trim_start_matches('\\'));
            if matches!(
                key.as_str(),
                "eval" | "compact" | "get_defined_vars" | "extract" | "parse_str"
            ) {
                *introspection = true;
            }
            for arg in args {
                collect_expr_reads(arg, reads, introspection);
            }
        }
        ExprKind::ExprCall { callee, args } => {
            collect_expr_reads(callee, reads, introspection);
            for arg in args {
                collect_expr_reads(arg, reads, introspection);
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            collect_expr_reads(name_expr, reads, introspection);
            for arg in args {
                collect_expr_reads(arg, reads, introspection);
            }
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            collect_expr_reads(class_name, reads, introspection);
            for arg in args {
                collect_expr_reads(arg, reads, introspection);
            }
        }
        ExprKind::BufferNew { len, .. } => collect_expr_reads(len, reads, introspection),
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                collect_expr_reads(key, reads, introspection);
            }
            if let Some(value) = value {
                collect_expr_reads(value, reads, introspection);
            }
        }
        ExprKind::FirstClassCallable(CallableTarget::Method { object, .. }) => {
            collect_expr_reads(object, reads, introspection);
        }
        _ => {}
    }
}

/// Clears parameter defaults on a dead closure body.
fn clear_defaults(
    params: &mut [(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
) {
    for (_, _, default, _) in params {
        *default = None;
    }
}
