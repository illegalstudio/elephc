//! Purpose:
//! Hoists nested `ExprKind::IncludeValue` nodes out of statement expressions.
//! Finds IncludeValue anywhere in a statement's expression tree, expands each into
//! caller-scope prelude statements, and replaces the node with a Variable reference.
//!
//! Called from:
//! - `crate::resolver::engine::resolve_stmts()` before generic expression resolution.
//!
//! Key details:
//! - Runs after `try_expand_value_include` (which handles direct Assign/Return values)
//!   so only nested or non-Assign/Return contexts reach this pass.
//! - Each expanded include emits its body as prelude statements before the containing
//!   statement; the IncludeValue node becomes `Variable(__elephc_inc_N)`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};

use super::discovery::FunctionVariantRegistry;
use super::engine_includes::{expand_value_include, IncludeValueCapture};
use super::state::ResolveState;

/// Hoists every `IncludeValue` node found in `stmt`'s expressions into prelude
/// statements emitted before the statement. Returns the prelude statements and the
/// rewritten statement with each `IncludeValue` replaced by a `Variable` reference
/// to its hidden temporary.
///
/// This handles contexts `try_expand_value_include` does not: `StaticPropertyAssign`,
/// `PropertyAssign`, `Echo`, `Throw`, `ExprStmt`, and IncludeValue nested inside
/// larger expressions (call arguments, binary operands, ternary branches, etc.).
pub(super) fn hoist_stmt_include_values(
    stmt: Stmt,
    base_dir: &Path,
    declared_once: &mut HashSet<PathBuf>,
    include_chain: &mut Vec<PathBuf>,
    state: &mut ResolveState,
    function_variants: &FunctionVariantRegistry,
) -> Result<(Vec<Stmt>, Stmt), CompileError> {
    let mut prelude = Vec::new();
    let stmt = rewrite_stmt_exprs(
        stmt,
        &mut prelude,
        base_dir,
        declared_once,
        include_chain,
        state,
        function_variants,
    )?;
    Ok((prelude, stmt))
}

/// Recursively walks an expression, replacing each `IncludeValue` node with a
/// `Variable` reference to a hidden temporary. The expanded include body statements
/// are appended to `prelude`.
#[allow(clippy::too_many_arguments)]
fn rewrite_expr(
    expr: Expr,
    prelude: &mut Vec<Stmt>,
    base_dir: &Path,
    declared_once: &mut HashSet<PathBuf>,
    include_chain: &mut Vec<PathBuf>,
    state: &mut ResolveState,
    function_variants: &FunctionVariantRegistry,
) -> Result<Expr, CompileError> {
    let span = expr.span;
    // An IncludeValue at any depth is expanded and replaced with a Variable ref.
    if let ExprKind::IncludeValue {
        path,
        once,
        required,
    } = &expr.kind
    {
        let (stmts, tmp) = expand_value_include(
            span,
            path,
            *once,
            *required,
            IncludeValueCapture::Temp,
            base_dir,
            declared_once,
            include_chain,
            state,
            function_variants,
        )?;
        prelude.extend(stmts);
        return Ok(Expr::new(ExprKind::Variable(tmp), span));
    }

    let kind = match expr.kind {
        ExprKind::BinaryOp { left, op, right } => ExprKind::BinaryOp {
            left: Box::new(rewrite_expr(*left, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            op,
            right: Box::new(rewrite_expr(*right, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::InstanceOf { value, target } => ExprKind::InstanceOf {
            value: Box::new(rewrite_expr(*value, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            target,
        },
        ExprKind::Negate(inner) => ExprKind::Negate(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::Not(inner) => ExprKind::Not(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::BitNot(inner) => ExprKind::BitNot(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::Throw(inner) => ExprKind::Throw(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::ErrorSuppress(inner) => ExprKind::ErrorSuppress(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::Print(inner) => ExprKind::Print(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::Clone(inner) => ExprKind::Clone(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::Reference(inner) => ExprKind::Reference(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::NullCoalesce { value, default } => ExprKind::NullCoalesce {
            value: Box::new(rewrite_expr(*value, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            default: Box::new(rewrite_expr(*default, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::Pipe { value, callable } => ExprKind::Pipe {
            value: Box::new(rewrite_expr(*value, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            callable: Box::new(rewrite_expr(*callable, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude: assign_prelude,
            conditional_value_temp,
        } => ExprKind::Assignment {
            target: Box::new(rewrite_expr(*target, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            value: Box::new(rewrite_expr(*value, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            result_target: result_target
                .map(|t| rewrite_expr(*t, prelude, base_dir, declared_once, include_chain, state, function_variants).map(Box::new))
                .transpose()?,
            prelude: assign_prelude,
            conditional_value_temp,
        },
        ExprKind::FunctionCall { name, args } => ExprKind::FunctionCall {
            name,
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::ArrayLiteral(items) => ExprKind::ArrayLiteral(rewrite_exprs(items, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        ExprKind::ArrayLiteralAssoc(entries) => ExprKind::ArrayLiteralAssoc(
            entries
                .into_iter()
                .map(|(key, value)| {
                    Ok((
                        rewrite_expr(key, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
                        rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
                    ))
                })
                .collect::<Result<Vec<_>, CompileError>>()?,
        ),
        ExprKind::ArrayLiteralMixed(entries) => ExprKind::ArrayLiteralMixed(
            entries
                .iter()
                .map(|entry| {
                    entry.try_map_exprs(|expr| {
                        rewrite_expr(expr.clone(), prelude, base_dir, declared_once, include_chain, state, function_variants)
                    })
                })
                .collect::<Result<Vec<_>, CompileError>>()?,
        ),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => ExprKind::Match {
            subject: Box::new(rewrite_expr(*subject, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            arms: arms
                .into_iter()
                .map(|(patterns, value)| {
                    Ok((
                        rewrite_exprs(patterns, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
                        rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
                    ))
                })
                .collect::<Result<Vec<_>, CompileError>>()?,
            default: default
                .map(|expr| rewrite_expr(*expr, prelude, base_dir, declared_once, include_chain, state, function_variants).map(Box::new))
                .transpose()?,
        },
        ExprKind::ArrayAccess { array, index } => ExprKind::ArrayAccess {
            array: Box::new(rewrite_expr(*array, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            index: Box::new(rewrite_expr(*index, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => ExprKind::Ternary {
            condition: Box::new(rewrite_expr(*condition, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            then_expr: Box::new(rewrite_expr(*then_expr, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            else_expr: Box::new(rewrite_expr(*else_expr, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::ShortTernary { value, default } => ExprKind::ShortTernary {
            value: Box::new(rewrite_expr(*value, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            default: Box::new(rewrite_expr(*default, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::Cast { target, expr } => ExprKind::Cast {
            target,
            expr: Box::new(rewrite_expr(*expr, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::NamedArg { name, value } => ExprKind::NamedArg {
            name,
            value: Box::new(rewrite_expr(*value, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::Spread(inner) => ExprKind::Spread(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::ClosureCall { var, args } => ExprKind::ClosureCall {
            var,
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::ExprCall { callee, args } => ExprKind::ExprCall {
            callee: Box::new(rewrite_expr(*callee, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::NewObject { class_name, args } => ExprKind::NewObject {
            class_name,
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::NewGeneric { class_type, args } => ExprKind::NewGeneric {
            class_type,
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::NewDynamic { name_expr, args } => ExprKind::NewDynamic {
            name_expr: Box::new(rewrite_expr(*name_expr, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::NewDynamicObject {
            class_name,
            fallback_class,
            required_parent,
            args,
        } => ExprKind::NewDynamicObject {
            class_name: Box::new(rewrite_expr(*class_name, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            fallback_class,
            required_parent,
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::PropertyAccess { object, property } => ExprKind::PropertyAccess {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            property,
        },
        ExprKind::DynamicPropertyAccess { object, property } => ExprKind::DynamicPropertyAccess {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            property: Box::new(rewrite_expr(*property, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::NullsafePropertyAccess { object, property } => ExprKind::NullsafePropertyAccess {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            property,
        },
        ExprKind::NullsafeDynamicPropertyAccess { object, property } => ExprKind::NullsafeDynamicPropertyAccess {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            property: Box::new(rewrite_expr(*property, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::MethodCall { object, method, args } => ExprKind::MethodCall {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            method,
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::NullsafeMethodCall {
            object,
            method,
            args,
        } => ExprKind::NullsafeMethodCall {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            method,
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => ExprKind::NullsafeDynamicMethodCall {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            method: Box::new(rewrite_expr(*method, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::StaticMethodCall {
            receiver,
            method,
            args,
        } => ExprKind::StaticMethodCall {
            receiver,
            method,
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::PtrCast { target_type, expr } => ExprKind::PtrCast {
            target_type,
            expr: Box::new(rewrite_expr(*expr, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::BufferNew { element_type, len } => ExprKind::BufferNew {
            element_type,
            len: Box::new(rewrite_expr(*len, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::NewScopedObject { receiver, args } => ExprKind::NewScopedObject {
            receiver,
            args: rewrite_exprs(args, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        ExprKind::ObjectClassName { object } => ExprKind::ObjectClassName {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        },
        ExprKind::Yield { key, value } => ExprKind::Yield {
            key: key
                .map(|k| rewrite_expr(*k, prelude, base_dir, declared_once, include_chain, state, function_variants).map(Box::new))
                .transpose()?,
            value: value
                .map(|v| rewrite_expr(*v, prelude, base_dir, declared_once, include_chain, state, function_variants).map(Box::new))
                .transpose()?,
        },
        ExprKind::YieldFrom(inner) => ExprKind::YieldFrom(Box::new(rewrite_expr(*inner, prelude, base_dir, declared_once, include_chain, state, function_variants)?)),
        ExprKind::ListDestructuring {
            temp,
            value,
            prelude: list_prelude,
        } => ExprKind::ListDestructuring {
            temp,
            value: Box::new(rewrite_expr(*value, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            prelude: list_prelude,
        },
        // Closures have isolated bodies — their IncludeValue nodes are handled when
        // the closure body is resolved via resolve_isolated, not here.
        // Runtime expressions are desugared by a separate path.
        // All other variants are leaves or carry no child expressions.
        other => other,
    };
    Ok(Expr::new(kind, span))
}

/// Maps `rewrite_expr` over a vector of expressions.
#[allow(clippy::too_many_arguments)]
fn rewrite_exprs(
    exprs: Vec<Expr>,
    prelude: &mut Vec<Stmt>,
    base_dir: &Path,
    declared_once: &mut HashSet<PathBuf>,
    include_chain: &mut Vec<PathBuf>,
    state: &mut ResolveState,
    function_variants: &FunctionVariantRegistry,
) -> Result<Vec<Expr>, CompileError> {
    exprs
        .into_iter()
        .map(|expr| rewrite_expr(expr, prelude, base_dir, declared_once, include_chain, state, function_variants))
        .collect()
}

/// Rewrites all expression-bearing fields of a statement, hoisting any `IncludeValue`
/// nodes found within them. Statement bodies (control-flow, function/class bodies) are
/// not walked here — they are resolved recursively by `resolve_stmts` which applies
/// this same hoisting at each level.
#[allow(clippy::too_many_arguments)]
fn rewrite_stmt_exprs(
    stmt: Stmt,
    prelude: &mut Vec<Stmt>,
    base_dir: &Path,
    declared_once: &mut HashSet<PathBuf>,
    include_chain: &mut Vec<PathBuf>,
    state: &mut ResolveState,
    function_variants: &FunctionVariantRegistry,
) -> Result<Stmt, CompileError> {
    let span = stmt.span;
    let attributes = stmt.attributes.clone();
    let kind = match stmt.kind {
        StmtKind::Echo(expr) => StmtKind::Echo(rewrite_expr(expr, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        StmtKind::Throw(expr) => StmtKind::Throw(rewrite_expr(expr, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        StmtKind::ExprStmt(expr) => StmtKind::ExprStmt(rewrite_expr(expr, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
        StmtKind::Return(expr) => StmtKind::Return(
            expr.map(|e| rewrite_expr(e, prelude, base_dir, declared_once, include_chain, state, function_variants))
                .transpose()?,
        ),
        StmtKind::Assign { name, value } => StmtKind::Assign {
            name,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::TypedAssign {
            type_expr,
            name,
            value,
        } => StmtKind::TypedAssign {
            type_expr,
            name,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::ConstDecl { name, value } => StmtKind::ConstDecl {
            name,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::ListUnpack { vars, value } => StmtKind::ListUnpack {
            vars,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::StaticVar { name, init } => StmtKind::StaticVar {
            name,
            init: rewrite_expr(init, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::ArrayAssign {
            array,
            index,
            value,
        } => StmtKind::ArrayAssign {
            array,
            index: rewrite_expr(index, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::NestedArrayAssign { target, value } => StmtKind::NestedArrayAssign {
            target: rewrite_expr(target, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::ArrayPush { array, value } => StmtKind::ArrayPush {
            array,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::PropertyAssign {
            object,
            property,
            value,
        } => StmtKind::PropertyAssign {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            property,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::PropertyArrayPush {
            object,
            property,
            value,
        } => StmtKind::PropertyArrayPush {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            property,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::PropertyArrayAssign {
            object,
            property,
            index,
            value,
        } => StmtKind::PropertyArrayAssign {
            object: Box::new(rewrite_expr(*object, prelude, base_dir, declared_once, include_chain, state, function_variants)?),
            property,
            index: rewrite_expr(index, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::StaticPropertyAssign {
            receiver,
            property,
            value,
        } => StmtKind::StaticPropertyAssign {
            receiver,
            property,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::StaticPropertyArrayPush {
            receiver,
            property,
            value,
        } => StmtKind::StaticPropertyArrayPush {
            receiver,
            property,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::StaticPropertyArrayAssign {
            receiver,
            property,
            index,
            value,
        } => StmtKind::StaticPropertyArrayAssign {
            receiver,
            property,
            index: rewrite_expr(index, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
            value: rewrite_expr(value, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => StmtKind::If {
            condition: rewrite_expr(condition, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
            then_body,
            elseif_clauses: elseif_clauses
                .into_iter()
                .map(|(cond, body)| {
                    Ok((
                        rewrite_expr(cond, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
                        body,
                    ))
                })
                .collect::<Result<Vec<_>, CompileError>>()?,
            else_body,
        },
        StmtKind::While { condition, body } => StmtKind::While {
            condition: rewrite_expr(condition, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
            body,
        },
        StmtKind::DoWhile { body, condition } => StmtKind::DoWhile {
            body,
            condition: rewrite_expr(condition, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
        },
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => StmtKind::For {
            init,
            condition: condition
                .map(|e| rewrite_expr(e, prelude, base_dir, declared_once, include_chain, state, function_variants))
                .transpose()?,
            update,
            body,
        },
        StmtKind::Foreach {
            array,
            key_var,
            value_var,
            value_by_ref,
            body,
        } => StmtKind::Foreach {
            array: rewrite_expr(array, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
            key_var,
            value_var,
            value_by_ref,
            body,
        },
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => StmtKind::Switch {
            subject: rewrite_expr(subject, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
            cases: cases
                .into_iter()
                .map(|(values, body)| {
                    Ok((
                        rewrite_exprs(values, prelude, base_dir, declared_once, include_chain, state, function_variants)?,
                        body,
                    ))
                })
                .collect::<Result<Vec<_>, CompileError>>()?,
            default,
        },
        // All other statement kinds either carry no expressions or have their
        // expressions resolved through other paths (function/class bodies via
        // resolve_isolated, include paths via resolve_include_stmt).
        other => other,
    };
    Ok(Stmt::with_attributes(kind, span, attributes))
}
