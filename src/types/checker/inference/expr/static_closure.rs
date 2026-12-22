//! Purpose:
//! Infers expression static closure forms for the checker.
//! Handles type facts and diagnostics for expression shapes that need more than scalar/operator inference.
//!
//! Called from:
//! - `crate::types::checker::inference::expr`
//!
//! Key details:
//! - One exhaustive walk answers both `$this` questions, with no wildcard arm: a missed node would
//!   silently drop the capture, so a new AST node must be a compile error here.
//! - Expression inference shares environments with statement checking, so variable and effect updates must stay synchronized.

use crate::errors::CompileError;
use crate::parser::ast::{
    CallableTarget, Expr, ExprKind, InstanceOfTarget, StaticReceiver, Stmt, StmtKind,
};
use crate::span::Span;

/// How the `$this` walk treats `isset()`.
#[derive(Clone, Copy, PartialEq)]
enum IssetRule {
    /// Every `isset()` counts as a use, so a closure that probes `$this` captures it.
    Counts,
    /// A bare `isset($this)` argument does not count; PHP allows the probe in static closures.
    ExemptsBareThis,
}

/// Walk a static closure body and reject any reference to `$this`. PHP forbids
/// `$this` inside `static function() {}` and `static fn() => ...` because the
/// closure isn't bound to an object instance.
pub(super) fn body_must_not_use_this(body: &[Stmt], span: Span) -> Result<(), CompileError> {
    if body_uses_this(body, IssetRule::ExemptsBareThis) {
        return Err(CompileError::new(
            span,
            "Cannot use $this inside a static closure",
        ));
    }
    Ok(())
}

/// Returns true if a closure body references `$this` anywhere, including inside
/// nested closures (which capture `$this` transitively from the enclosing
/// scope) and inside `isset($this)` probes. Unlike `body_must_not_use_this`,
/// which exempts bare `isset($this)` arguments (PHP allows the probe inside
/// static closures), this counts every `$this` mention so EIR lowering
/// captures `$this` for non-static closures that probe it via `isset`.
pub(crate) fn closure_body_uses_this(body: &[Stmt]) -> bool {
    body_uses_this(body, IssetRule::Counts)
}

/// Returns true if any statement in the list references `$this`.
fn body_uses_this(body: &[Stmt], isset: IssetRule) -> bool {
    body.iter().any(|stmt| stmt_uses_this(stmt, isset))
}

/// Returns true if the statement references `$this` anywhere.
fn stmt_uses_this(stmt: &Stmt, isset: IssetRule) -> bool {
    let in_expr = |expr: &Expr| expr_uses_this(expr, isset);
    let in_body = |body: &[Stmt]| body_uses_this(body, isset);
    match &stmt.kind {
        StmtKind::Echo(e)
        | StmtKind::Throw(e)
        | StmtKind::ExprStmt(e)
        | StmtKind::Include { path: e, .. }
        | StmtKind::ConstDecl { value: e, .. }
        | StmtKind::StaticVar { init: e, .. }
        | StmtKind::ListUnpack { value: e, .. }
        | StmtKind::RefAssign { source: e, .. }
        | StmtKind::Assign { value: e, .. }
        | StmtKind::TypedAssign { value: e, .. }
        | StmtKind::ArrayPush { value: e, .. } => in_expr(e),
        StmtKind::Return(value) => value.as_ref().is_some_and(in_expr),
        StmtKind::ArrayAssign { index, value, .. } => in_expr(index) || in_expr(value),
        StmtKind::NestedArrayAssign { target, value } => in_expr(target) || in_expr(value),
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => in_expr(object) || in_expr(value),
        StmtKind::PropertyArrayAssign { object, index, value, .. } => {
            in_expr(object) || in_expr(index) || in_expr(value)
        }
        StmtKind::StaticPropertyAssign { receiver, value, .. }
        | StmtKind::StaticPropertyArrayPush { receiver, value, .. } => {
            static_receiver_uses_this(receiver, isset) || in_expr(value)
        }
        StmtKind::StaticPropertyArrayAssign { receiver, index, value, .. } => {
            static_receiver_uses_this(receiver, isset) || in_expr(index) || in_expr(value)
        }
        StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
            in_expr(condition)
                || in_body(then_body)
                || elseif_clauses.iter().any(|(cond, body)| in_expr(cond) || in_body(body))
                || else_body.as_deref().is_some_and(in_body)
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            in_body(then_body) || else_body.as_deref().is_some_and(in_body)
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            in_expr(condition) || in_body(body)
        }
        StmtKind::For { init, condition, update, body } => {
            init.as_deref().is_some_and(|stmt| stmt_uses_this(stmt, isset))
                || condition.as_ref().is_some_and(in_expr)
                || update.as_deref().is_some_and(|stmt| stmt_uses_this(stmt, isset))
                || in_body(body)
        }
        StmtKind::Foreach { array, body, .. } => in_expr(array) || in_body(body),
        StmtKind::Switch { subject, cases, default } => {
            in_expr(subject)
                || cases
                    .iter()
                    .any(|(patterns, body)| patterns.iter().any(in_expr) || in_body(body))
                || default.as_deref().is_some_and(in_body)
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            in_body(try_body)
                || catches.iter().any(|catch| in_body(&catch.body))
                || finally_body.as_deref().is_some_and(in_body)
        }
        // A multi-operand `echo` parses to `Synthetic`, and included files are inlined as one.
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => in_body(body),
        // A nested declaration has its own `$this`, or none.
        StmtKind::FunctionDecl { .. }
        | StmtKind::ClassDecl { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::TraitDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. }
        | StmtKind::Break(_)
        | StmtKind::Continue(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Global { .. }
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. } => false,
    }
}

/// Returns true if the expression references `$this` anywhere, treating `isset()` arguments
/// as `isset` says.
fn expr_uses_this(expr: &Expr, isset: IssetRule) -> bool {
    let in_expr = |expr: &Expr| expr_uses_this(expr, isset);
    let in_args = |args: &[Expr]| args.iter().any(in_expr);
    match &expr.kind {
        ExprKind::This => true,
        ExprKind::Runtime(runtime) => runtime.exprs().any(in_expr),
        ExprKind::BinaryOp { left, right, .. } => in_expr(left) || in_expr(right),
        ExprKind::InstanceOf { value, target } => {
            in_expr(value)
                || match target {
                    InstanceOfTarget::Name(_) | InstanceOfTarget::Generic(_) => false,
                    InstanceOfTarget::Expr(target) => in_expr(target),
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
        | ExprKind::Clone(inner)
        | ExprKind::YieldFrom(inner)
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::BufferNew { len: inner, .. }
        | ExprKind::IncludeValue { path: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::PropertyAccess { object: inner, .. }
        | ExprKind::NullsafePropertyAccess { object: inner, .. } => in_expr(inner),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe { value, callable: default } => in_expr(value) || in_expr(default),
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            body_uses_this(prelude, isset)
                || in_expr(target)
                || in_expr(value)
                || result_target.as_deref().is_some_and(in_expr)
        }
        ExprKind::FunctionCall { name, args } if name.as_str().eq_ignore_ascii_case("isset") => {
            match isset {
                IssetRule::Counts => true,
                IssetRule::ExemptsBareThis => args
                    .iter()
                    .any(|arg| !matches!(arg.kind, ExprKind::This) && in_expr(arg)),
            }
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. } => in_args(args),
        ExprKind::NewScopedObject { receiver, args }
        | ExprKind::StaticMethodCall { receiver, args, .. } => {
            static_receiver_uses_this(receiver, isset) || in_args(args)
        }
        ExprKind::ExprCall { callee: head, args }
        | ExprKind::NewDynamic { name_expr: head, args }
        | ExprKind::NewDynamicObject { class_name: head, args, .. }
        | ExprKind::MethodCall { object: head, args, .. }
        | ExprKind::NullsafeMethodCall { object: head, args, .. } => in_expr(head) || in_args(args),
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            in_expr(object) || in_expr(method) || in_args(args)
        }
        ExprKind::ArrayLiteral(items) => in_args(items),
        ExprKind::ArrayLiteralAssoc(pairs) => pairs.iter().any(|(k, v)| in_expr(k) || in_expr(v)),
        ExprKind::ArrayLiteralMixed(entries) => {
            entries.iter().flat_map(|entry| entry.exprs()).any(in_expr)
        }
        ExprKind::ArrayAccess { array, index } => in_expr(array) || in_expr(index),
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            in_expr(condition) || in_expr(then_expr) || in_expr(else_expr)
        }
        ExprKind::Match { subject, arms, default } => {
            in_expr(subject)
                || arms.iter().any(|(patterns, value)| in_args(patterns) || in_expr(value))
                || default.as_deref().is_some_and(in_expr)
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            in_expr(object) || in_expr(property)
        }
        ExprKind::StaticPropertyAccess { receiver, .. }
        | ExprKind::ClassConstant { receiver }
        | ExprKind::ScopedConstantAccess { receiver, .. } => {
            static_receiver_uses_this(receiver, isset)
        }
        ExprKind::FirstClassCallable(target) => match target {
            CallableTarget::Function(_) => false,
            CallableTarget::StaticMethod { receiver, .. } => {
                static_receiver_uses_this(receiver, isset)
            }
            CallableTarget::Method { object, .. } => in_expr(object),
        },
        ExprKind::Yield { key, value } => {
            key.as_deref().is_some_and(in_expr) || value.as_deref().is_some_and(in_expr)
        }
        // Parameter defaults are constant expressions, which cannot name `$this`.
        ExprKind::Closure { body, .. } => body_uses_this(body, isset),
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::Variable(_)
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::ConstRef(_)
        | ExprKind::MagicConstant(_) => false,
    }
}

/// Returns true if a static receiver is a runtime class expression that references `$this`.
fn static_receiver_uses_this(receiver: &StaticReceiver, isset: IssetRule) -> bool {
    match receiver {
        StaticReceiver::Dynamic(class) => expr_uses_this(class, isset),
        StaticReceiver::Named(_)
        | StaticReceiver::Generic(_)
        | StaticReceiver::Self_
        | StaticReceiver::Static
        | StaticReceiver::Parent => false,
    }
}
