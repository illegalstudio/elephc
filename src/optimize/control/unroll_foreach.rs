//! Purpose:
//! Unrolls a `foreach` over a literal array whose body is a simple sequence of statements.
//!
//! Called from:
//! - `crate::optimize::control::fold::fold_block()`, before type checking.
//!
//! Key details:
//! - Each iteration gets an explicit assignment of the loop (and key) variable followed by a
//!   copy of the body whose reads of those variables are replaced by the literal. This is what
//!   lets `new ReflectionFunction($name)` and `new ReflectionMethod($class, $name)` reach the
//!   checker with the statically-known target names they require.
//! - Array keys are normalized the way PHP's hash table does it (booleans, `null`, integral
//!   floats and integer-valued strings), duplicate keys collapse to their first position and
//!   last value, and auto-indexing follows PHP 8.3+'s largest-integer-key rule.
//! - A level-one `continue` becomes a per-iteration skip flag. Bodies containing break, return,
//!   nested loops, declarations, writes to the loop variables, or a by-reference consumption of
//!   one are left as loops, as are literal shapes whose runtime behavior cannot be reproduced
//!   (a lossy float key or an append after `PHP_INT_MAX`). An empty literal unrolls to no
//!   statements, matching PHP's zero-iteration behavior.

use crate::parser::ast::{ArrayEntry, Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;

use super::fold::fold_stmt;

/// One element a literal `foreach` visits, after PHP array-key normalization.
struct LiteralElement {
    /// The normalized key, used to collapse duplicate entries the way PHP's hash table does.
    key: LiteralKey,
    /// The literal expression the key variable receives.
    key_expr: Expr,
    /// The literal expression the value variable receives.
    value: Expr,
}

/// A PHP array key: the hash table only stores integers and strings.
#[derive(Clone, PartialEq, Eq)]
enum LiteralKey {
    Int(i64),
    Str(String),
}

impl LiteralKey {
    /// Converts one normalized key literal back into the key it identifies.
    ///
    /// `normalized_literal_array_key` only ever returns an integer or string literal, so any
    /// other shape is a compiler invariant violation rather than a source-level error.
    fn from_literal(expr: &Expr, is_int: bool) -> Self {
        match (&expr.kind, is_int) {
            (ExprKind::IntLiteral(value), true) => Self::Int(*value),
            (ExprKind::StringLiteral(value), false) => Self::Str(value.clone()),
            _ => unreachable!("normalized literal array key is an int or string literal"),
        }
    }
}

/// Accumulates literal elements with PHP's array-build semantics.
#[derive(Default)]
struct LiteralElements {
    elements: Vec<LiteralElement>,
    /// Next auto index, or `None` until the first integer key establishes one.
    next_index: Option<i64>,
    /// Set once an integer key reaches `PHP_INT_MAX`; a later auto entry is a runtime `Error`.
    exhausted: bool,
}

impl LiteralElements {
    /// Adds one unkeyed element, which takes PHP's next auto index.
    fn push_auto(&mut self, value: Expr, span: Span) -> Option<()> {
        if self.exhausted {
            return None;
        }
        let index = self.next_index.unwrap_or(0);
        let key_expr = Expr::new(ExprKind::IntLiteral(index), span);
        self.observe_int_key(index);
        self.push(LiteralKey::Int(index), key_expr, value);
        Some(())
    }

    /// Adds one keyed element after normalizing its key.
    fn push_keyed(&mut self, key: &Expr, value: Expr) -> Option<()> {
        let (key_expr, is_int) =
            crate::optimize::fold::expr::normalized_literal_array_key(key)?;
        let key = LiteralKey::from_literal(&key_expr, is_int);
        if let LiteralKey::Int(index) = key {
            self.observe_int_key(index);
        }
        self.push(key, key_expr, value);
        Some(())
    }

    /// Advances the next auto index past an integer key, matching PHP 8.3+.
    ///
    /// The next index is the largest integer key plus one, even when that maximum is negative;
    /// only an array with no integer key starts again at zero. Reaching `PHP_INT_MAX` makes any
    /// later append a runtime error, which this unroller refuses to recreate.
    fn observe_int_key(&mut self, index: i64) {
        if index == i64::MAX {
            self.exhausted = true;
            return;
        }
        let candidate = index + 1;
        self.next_index = Some(self.next_index.map_or(candidate, |current| current.max(candidate)));
    }

    /// Stores one element, giving a duplicate key its last value but its first position.
    fn push(&mut self, key: LiteralKey, key_expr: Expr, value: Expr) {
        if let Some(index) = self.elements.iter().position(|element| element.key == key) {
            self.elements[index].value = value;
            return;
        }
        self.elements.push(LiteralElement {
            key,
            key_expr,
            value,
        });
    }
}

/// Rewrites a literal array into the elements its `foreach` visits, or returns `None`.
fn literal_elements(array: &Expr) -> Option<Vec<LiteralElement>> {
    let mut elements = LiteralElements::default();
    match &array.kind {
        ExprKind::ArrayLiteral(entries) => {
            for value in entries {
                elements.push_auto(literal(value)?, array.span)?;
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                elements.push_keyed(key, literal(value)?)?;
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                match entry {
                    ArrayEntry::Value(value) => {
                        elements.push_auto(literal(value)?, array.span)?;
                    }
                    ArrayEntry::Keyed(key, value) => {
                        elements.push_keyed(key, literal(value)?)?;
                    }
                    ArrayEntry::Spread(_)
                    | ArrayEntry::Reference(_)
                    | ArrayEntry::KeyReference(_, _) => return None,
                }
            }
        }
        _ => return None,
    }
    Some(elements.elements)
}

/// Returns the flattened statements for a literal `foreach`, or `None` when it must stay a loop.
pub(super) fn unroll(stmt: &Stmt) -> Option<Vec<Stmt>> {
    let StmtKind::Foreach {
        array,
        key_var,
        value_var,
        value_by_ref,
        body,
    } = &stmt.kind
    else {
        return None;
    };
    if *value_by_ref || !should_unroll(body, value_var, key_var.as_deref()) {
        return None;
    }
    let values = literal_elements(array)?;
    let continue_flag = continue_flag_name(stmt);
    let has_continue = body.iter().any(stmt_may_continue);
    let mut out = Vec::new();
    for (iteration, element) in values.into_iter().enumerate() {
        let key = element.key_expr;
        let value = element.value;
        let mut iteration_stmts = Vec::new();
        iteration_stmts.push(loop_assignment(stmt, value_var, value.clone()));
        if let Some(key_var) = key_var {
            iteration_stmts.push(loop_assignment(stmt, key_var, key.clone()));
        }
        let substituted = crate::optimize::fold::expr::with_variable_substitution(
            value_var,
            &value,
            || {
                body.iter()
                    .cloned()
                    .map(|statement| match key_var {
                        Some(key_var) => crate::optimize::fold::expr::with_variable_substitution(
                            key_var,
                            &key,
                            || fold_stmt(statement),
                        ),
                        None => fold_stmt(statement),
                    })
                    .collect::<Vec<_>>()
            },
        );
        if has_continue {
            iteration_stmts.push(flag_assignment(&continue_flag, false, stmt));
            iteration_stmts.extend(transform_block(substituted, &continue_flag, stmt));
        } else {
            iteration_stmts.extend(substituted);
        }
        offset_iteration_spans(&mut iteration_stmts, iteration);
        out.extend(iteration_stmts);
    }
    Some(out)
}

/// Gives every statement copied for one iteration a distinct source position.
///
/// The checker keys local binding decisions by `(line, column)` because spans carry no file.
/// Repeating the same body at the same span would look like several incompatible bindings of
/// `$x`; the column offset keeps each unrolled copy distinct while retaining the source line.
fn offset_iteration_spans(stmts: &mut [Stmt], iteration: usize) {
    for stmt in stmts {
        offset_stmt_span(stmt, iteration);
    }
}

/// Applies the iteration column offset to one statement and its nested blocks.
fn offset_stmt_span(stmt: &mut Stmt, iteration: usize) {
    if iteration == 0 {
        return;
    }
    let offset = (iteration as u32).saturating_mul(1000);
    let span = stmt.span;
    let start = crate::span::Span::new_in_source(
        span.line,
        span.col.saturating_add(offset),
        span.source_id(),
    );
    let end = crate::span::Span::new_in_source(
        span.end_line,
        span.end_column().saturating_add(offset),
        span.source_id(),
    );
    stmt.span = crate::span::Span::with_end_from(start, end);
    match &mut stmt.kind {
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            offset_iteration_spans(then_body, iteration);
            for (_, body) in elseif_clauses {
                offset_iteration_spans(body, iteration);
            }
            if let Some(body) = else_body {
                offset_iteration_spans(body, iteration);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            offset_iteration_spans(try_body, iteration);
            for clause in catches {
                offset_iteration_spans(&mut clause.body, iteration);
            }
            if let Some(body) = finally_body {
                offset_iteration_spans(body, iteration);
            }
        }
        StmtKind::Synthetic(body) | StmtKind::NamespaceBlock { body, .. } => {
            offset_iteration_spans(body, iteration);
        }
        _ => {}
    }
}

thread_local! {
    /// Distinguishes the skip flags of nested unrolled loops in one thread.
    static CONTINUE_FLAG_COUNTER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Mints a compiler-generated local name for one unrolled loop's `continue` flag.
fn continue_flag_name(stmt: &Stmt) -> String {
    let index = CONTINUE_FLAG_COUNTER.with(|counter| {
        let next = counter.get();
        counter.set(next + 1);
        next
    });
    crate::names::generated_local_name(&format!(
        "unroll_continue_{}_{}_{}",
        stmt.span.line, stmt.span.col, index
    ))
}

/// Creates the per-iteration assignment of a loop variable, retaining the foreach's source mode.
fn loop_assignment(stmt: &Stmt, name: &str, value: Expr) -> Stmt {
    let mut assignment = Stmt::new(
        StmtKind::Assign {
            name: name.to_string(),
            value,
        },
        stmt.span,
    );
    assignment.source_mode = stmt.source_mode;
    assignment.strict_types = stmt.strict_types;
    assignment
}

/// Accepts only side-effect-free scalar literals as a loop element or key.
fn literal(expr: &Expr) -> Option<Expr> {
    match &expr.kind {
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null => Some(expr.clone()),
        _ => None,
    }
}

/// Returns whether this body is a simple reflection-constructor loop the unroller owns.
pub(super) fn should_unroll(body: &[Stmt], value_var: &str, key_var: Option<&str>) -> bool {
    body_is_unrollable(body, value_var, key_var)
        && !body_consumes_loop_variable(body, value_var, key_var)
        && crate::optimize::fold::expr::body_mentions_reflection_constructor(body, value_var)
}

/// Returns whether the body writes, aliases, or passes a loop variable by reference.
///
/// The unroller replaces reads of `$value`/`$key` with the current literal. A body that stores
/// into either variable, takes a reference to it, or hands it to a callee that may bind it by
/// reference would then observe the literal instead of the mutated variable, so such a body has
/// to stay a runtime loop. Reflection constructors are the call this unroller exists for; they
/// read their class/function-name argument by value, so a direct variable argument is safe.
fn body_consumes_loop_variable(body: &[Stmt], value_var: &str, key_var: Option<&str>) -> bool {
    let mut names = vec![value_var];
    names.extend(key_var);
    body.iter()
        .any(|stmt| stmt_consumes_loop_variable(stmt, &names))
}

/// Returns whether one statement stores into or by-reference consumes a loop variable.
fn stmt_consumes_loop_variable(stmt: &Stmt, names: &[&str]) -> bool {
    match &stmt.kind {
        StmtKind::Echo(expr) | StmtKind::ExprStmt(expr) => {
            expr_consumes_loop_variable(expr, names)
        }
        StmtKind::Assign { name, value } => {
            names.contains(&name.as_str()) || expr_consumes_loop_variable(value, names)
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_consumes_loop_variable(condition, names)
                || then_body
                    .iter()
                    .any(|stmt| stmt_consumes_loop_variable(stmt, names))
                || elseif_clauses.iter().any(|(condition, body)| {
                    expr_consumes_loop_variable(condition, names)
                        || body
                            .iter()
                            .any(|stmt| stmt_consumes_loop_variable(stmt, names))
                })
                || else_body.as_ref().is_some_and(|body| {
                    body.iter()
                        .any(|stmt| stmt_consumes_loop_variable(stmt, names))
                })
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            try_body
                .iter()
                .any(|stmt| stmt_consumes_loop_variable(stmt, names))
                || catches
                    .iter()
                    .any(|clause| {
                        clause
                            .body
                            .iter()
                            .any(|stmt| stmt_consumes_loop_variable(stmt, names))
                    })
                || finally_body.as_ref().is_some_and(|body| {
                    body.iter()
                        .any(|stmt| stmt_consumes_loop_variable(stmt, names))
                })
        }
        StmtKind::Synthetic(body) | StmtKind::NamespaceBlock { body, .. } => body
            .iter()
            .any(|stmt| stmt_consumes_loop_variable(stmt, names)),
        StmtKind::Continue(_) => false,
        // Every other statement is already refused by `body_is_unrollable`; treat an
        // unexpected one as unsafe instead of silently copying it.
        _ => true,
    }
}

/// Returns whether `expr` is an lvalue rooted at a loop variable, such as `$v` or `$v[0]`.
fn lvalue_rooted_at_loop_variable(expr: &Expr, names: &[&str]) -> bool {
    crate::optimize::propagate::lvalue_root(expr)
        .is_some_and(|root| names.contains(&root))
}

/// Returns whether one positional argument lands on a by-reference parameter.
///
/// A position past the declared parameters binds the variadic tail, so the last entry decides.
fn positional_binds_by_ref(params: &[(String, bool)], position: usize) -> bool {
    params
        .get(position)
        .or_else(|| params.last())
        .is_some_and(|(_, by_ref)| *by_ref)
}

/// Returns whether passing `args` can expose a loop variable to a by-reference parameter.
///
/// `params` is the callee's `(name, by_ref)` list when the optimizer's program-wide by-ref scan
/// knows it. `None` keeps every lvalue-rooted argument unsafe: an unresolved callee may take
/// it by reference. A spread into a signature with any by-reference parameter is unsafe because
/// the runtime length decides which element lands on which parameter.
fn call_consumes_loop_variable(
    args: &[Expr],
    params: Option<&[(String, bool)]>,
    names: &[&str],
) -> bool {
    let Some(params) = params else {
        return args.iter().any(|arg| {
            lvalue_rooted_at_loop_variable(arg, names) || expr_consumes_loop_variable(arg, names)
        });
    };
    let has_by_ref = params.iter().any(|(_, by_ref)| *by_ref);
    let mut position = 0usize;
    let mut spread_seen = false;
    for arg in args {
        match &arg.kind {
            ExprKind::NamedArg { name, value } => {
                if crate::optimize::propagate::named_arg_binds_by_ref(params, name)
                    && lvalue_rooted_at_loop_variable(value, names)
                {
                    return true;
                }
                if expr_consumes_loop_variable(value, names) {
                    return true;
                }
            }
            ExprKind::Spread(inner) => {
                if has_by_ref {
                    return true;
                }
                if expr_consumes_loop_variable(inner, names) {
                    return true;
                }
                spread_seen = true;
            }
            _ => {
                if spread_seen && has_by_ref {
                    return true;
                }
                if positional_binds_by_ref(params, position)
                    && lvalue_rooted_at_loop_variable(arg, names)
                {
                    return true;
                }
                if expr_consumes_loop_variable(arg, names) {
                    return true;
                }
                position += 1;
            }
        }
    }
    false
}

/// Returns whether a non-reflection constructor call can bind a loop variable by reference.
fn constructor_consumes_loop_variable(args: &[Expr], names: &[&str]) -> bool {
    if crate::optimize::propagate::any_ctor_by_ref() {
        call_consumes_loop_variable(args, None, names)
    } else {
        args.iter()
            .any(|arg| expr_consumes_loop_variable(arg, names))
    }
}

/// Looks up a named function's by-ref parameters, tolerating either spelling the optimizer uses.
fn function_ref_params(name: &crate::names::Name) -> Option<Vec<(String, bool)>> {
    crate::optimize::propagate::function_by_ref_params(name.as_str())
        .or_else(|| crate::optimize::propagate::function_by_ref_params(&name.as_canonical()))
        .or_else(|| {
            crate::optimize::propagate::function_by_ref_params(
                name.as_str().trim_start_matches('\\'),
            )
        })
}

/// Returns whether one Reflection-constructor argument is unsafe for the substitution.
///
/// The constructors in [`is_reflection_constructor`] take their class/function-name argument
/// by value, so a direct `$loop` argument is the shape the unroller was built for. Any other
/// expression still has to be scanned for a store or an aliasing call.
fn reflection_argument_consumes_loop_variable(arg: &Expr, names: &[&str]) -> bool {
    let value = match &arg.kind {
        ExprKind::NamedArg { value, .. } => value.as_ref(),
        _ => arg,
    };
    if matches!(&value.kind, ExprKind::Variable(name) if names.contains(&name.as_str())) {
        return false;
    }
    lvalue_rooted_at_loop_variable(value, names)
        || expr_consumes_loop_variable(value, names)
}

/// Returns whether `class_name` is one of the Reflection constructors the unroller targets.
fn is_reflection_constructor(class_name: &crate::names::Name) -> bool {
    matches!(
        class_name
            .as_str()
            .trim_start_matches('\\')
            .to_ascii_lowercase()
            .as_str(),
        "reflectionfunction" | "reflectionmethod" | "reflectionclass"
    )
}

/// Returns whether an expression stores into, aliases, or by-reference consumes a loop variable.
fn expr_consumes_loop_variable(expr: &Expr, names: &[&str]) -> bool {
    match &expr.kind {
        ExprKind::Variable(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_)
        | ExprKind::This
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::MagicConstant(_) => false,
        // A runtime fragment's source is opaque: it can name the loop variable.
        ExprKind::Runtime(_) => true,
        ExprKind::Reference(inner) => {
            lvalue_rooted_at_loop_variable(inner, names)
                || expr_consumes_loop_variable(inner, names)
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            lvalue_rooted_at_loop_variable(target, names)
                || expr_consumes_loop_variable(target, names)
                || expr_consumes_loop_variable(value, names)
                || result_target
                    .as_ref()
                    .is_some_and(|target| expr_consumes_loop_variable(target, names))
                || prelude
                    .iter()
                    .any(|stmt| stmt_consumes_loop_variable(stmt, names))
        }
        ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => names.contains(&name.as_str()),
        ExprKind::Closure {
            params,
            body,
            capture_refs,
            ..
        } => {
            capture_refs
                .iter()
                .any(|capture| names.contains(&capture.as_str()))
                || params.iter().any(|(_, _, default, _)| {
                    default
                        .as_ref()
                        .is_some_and(|default| expr_consumes_loop_variable(default, names))
                })
                || body
                    .iter()
                    .any(|stmt| stmt_consumes_loop_variable(stmt, names))
        }
        ExprKind::NewObject { class_name, args } => {
            if is_reflection_constructor(class_name) {
                args.iter()
                    .any(|arg| reflection_argument_consumes_loop_variable(arg, names))
            } else {
                constructor_consumes_loop_variable(args, names)
            }
        }
        ExprKind::NewGeneric { args, .. } | ExprKind::NewScopedObject { args, .. } => {
            constructor_consumes_loop_variable(args, names)
        }
        ExprKind::FunctionCall { name, args } => {
            call_consumes_loop_variable(args, function_ref_params(name).as_deref(), names)
        }
        ExprKind::MethodCall { object, method, args }
        | ExprKind::NullsafeMethodCall { object, method, args } => {
            expr_consumes_loop_variable(object, names)
                || call_consumes_loop_variable(
                    args,
                    crate::optimize::propagate::method_by_ref_params(method).as_deref(),
                    names,
                )
        }
        ExprKind::StaticMethodCall { method, args, .. } => call_consumes_loop_variable(
            args,
            crate::optimize::propagate::method_by_ref_params(method).as_deref(),
            names,
        ),
        ExprKind::NewDynamic { name_expr, args } => {
            expr_consumes_loop_variable(name_expr, names)
                || call_consumes_loop_variable(args, None, names)
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            expr_consumes_loop_variable(class_name, names)
                || call_consumes_loop_variable(args, None, names)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            expr_consumes_loop_variable(object, names)
                || expr_consumes_loop_variable(method, names)
                || call_consumes_loop_variable(args, None, names)
        }
        ExprKind::ClosureCall { args, .. } => {
            call_consumes_loop_variable(args, None, names)
        }
        ExprKind::ExprCall { callee, args } => {
            expr_consumes_loop_variable(callee, names)
                || call_consumes_loop_variable(args, None, names)
        }
        ExprKind::Pipe { value, callable } => {
            // The pipe invokes `callable` with `value`; treat the piped value like a call
            // argument so a by-reference parameter cannot see a replaced literal.
            call_consumes_loop_variable(std::slice::from_ref(value), None, names)
                || expr_consumes_loop_variable(callable, names)
        }
        ExprKind::ArrayLiteral(items) => items
            .iter()
            .any(|item| expr_consumes_loop_variable(item, names)),
        ExprKind::ArrayLiteralAssoc(entries) => entries.iter().any(|(key, value)| {
            expr_consumes_loop_variable(key, names)
                || expr_consumes_loop_variable(value, names)
        }),
        ExprKind::ArrayLiteralMixed(entries) => entries.iter().any(|entry| match entry {
            ArrayEntry::Reference(value) | ArrayEntry::KeyReference(_, value) => {
                lvalue_rooted_at_loop_variable(value, names)
                    || expr_consumes_loop_variable(value, names)
            }
            _ => entry
                .exprs()
                .any(|expr| expr_consumes_loop_variable(expr, names)),
        }),
        ExprKind::BinaryOp { left, right, .. } => {
            expr_consumes_loop_variable(left, names)
                || expr_consumes_loop_variable(right, names)
        }
        ExprKind::InstanceOf { value, target } => {
            expr_consumes_loop_variable(value, names)
                || match target {
                    crate::parser::ast::InstanceOfTarget::Name(_)
                    | crate::parser::ast::InstanceOfTarget::Generic(_) => false,
                    crate::parser::ast::InstanceOfTarget::Expr(expr) => {
                        expr_consumes_loop_variable(expr, names)
                    }
                }
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::ArrayAccess {
            array: value,
            index: default,
        } => {
            expr_consumes_loop_variable(value, names)
                || expr_consumes_loop_variable(default, names)
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            expr_consumes_loop_variable(subject, names)
                || arms.iter().any(|(patterns, value)| {
                    patterns
                        .iter()
                        .any(|pattern| expr_consumes_loop_variable(pattern, names))
                        || expr_consumes_loop_variable(value, names)
                })
                || default
                    .as_ref()
                    .is_some_and(|default| expr_consumes_loop_variable(default, names))
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            expr_consumes_loop_variable(condition, names)
                || expr_consumes_loop_variable(then_expr, names)
                || expr_consumes_loop_variable(else_expr, names)
        }
        ExprKind::NamedArg { value, .. }
        | ExprKind::Negate(value)
        | ExprKind::Not(value)
        | ExprKind::BitNot(value)
        | ExprKind::Throw(value)
        | ExprKind::Clone(value)
        | ExprKind::ErrorSuppress(value)
        | ExprKind::Print(value)
        | ExprKind::Spread(value)
        | ExprKind::Cast { expr: value, .. }
        | ExprKind::PtrCast { expr: value, .. }
        | ExprKind::BufferNew { len: value, .. }
        | ExprKind::ObjectClassName { object: value }
        | ExprKind::YieldFrom(value) => expr_consumes_loop_variable(value, names),
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => {
            expr_consumes_loop_variable(object, names)
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_consumes_loop_variable(object, names)
                || expr_consumes_loop_variable(property, names)
        }
        ExprKind::FirstClassCallable(target) => match target {
            crate::parser::ast::CallableTarget::Method { object, .. } => {
                expr_consumes_loop_variable(object, names)
            }
            crate::parser::ast::CallableTarget::Function(_)
            | crate::parser::ast::CallableTarget::StaticMethod { .. } => false,
        },
        ExprKind::Yield { key, value } => {
            key.as_ref()
                .is_some_and(|key| expr_consumes_loop_variable(key, names))
                || value
                    .as_ref()
                    .is_some_and(|value| expr_consumes_loop_variable(value, names))
        }
        ExprKind::IncludeValue { path, .. } => expr_consumes_loop_variable(path, names),
        ExprKind::DynamicScopedConstantAccess { receiver, .. } => {
            expr_consumes_loop_variable(receiver, names)
        }
        ExprKind::ArrayReference(inner) => {
            lvalue_rooted_at_loop_variable(inner, names)
                || expr_consumes_loop_variable(inner, names)
        }
        ExprKind::DynamicStaticPropertyAccess { receiver, property } => {
            expr_consumes_loop_variable(property, names)
                || matches!(
                    receiver,
                    crate::parser::ast::StaticReceiver::Dynamic(class) if expr_consumes_loop_variable(class, names)
                )
        }
    }
}

/// Returns whether every statement in the loop body can be copied once per iteration.
fn body_is_unrollable(body: &[Stmt], value_var: &str, key_var: Option<&str>) -> bool {
    body.iter().all(|stmt| stmt_is_unrollable(stmt, value_var, key_var))
}

/// Returns whether one statement is a simple block or expression with no loop-variable write.
///
/// `continue` is allowed because the unroller turns it into a per-iteration skip flag. A
/// `try` is allowed only when it has no `finally`: a `continue` must still run a finally block,
/// which the plain statement sequence cannot model. Nested loops, break, return, switch and
/// declarations stay on the runtime iteration path.
fn stmt_is_unrollable(stmt: &Stmt, value_var: &str, key_var: Option<&str>) -> bool {
    match &stmt.kind {
        StmtKind::Echo(_) | StmtKind::ExprStmt(_) => true,
        StmtKind::Assign { name, .. } => Some(name.as_str()) != Some(value_var)
            && Some(name.as_str()) != key_var,
        StmtKind::Continue(1) => true,
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            body_is_unrollable(then_body, value_var, key_var)
                && elseif_clauses
                    .iter()
                    .all(|(_, body)| body_is_unrollable(body, value_var, key_var))
                && else_body
                    .as_ref()
                    .is_none_or(|body| body_is_unrollable(body, value_var, key_var))
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            finally_body.is_none()
                && body_is_unrollable(try_body, value_var, key_var)
                && catches
                    .iter()
                    .all(|clause| body_is_unrollable(&clause.body, value_var, key_var))
        }
        StmtKind::Synthetic(body) | StmtKind::NamespaceBlock { body, .. } => {
            body_is_unrollable(body, value_var, key_var)
        }
        _ => false,
    }
}

/// Returns whether executing `stmt` can reach a `continue`.
fn stmt_may_continue(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Continue(_) => true,
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            then_body.iter().any(stmt_may_continue)
                || elseif_clauses
                    .iter()
                    .any(|(_, body)| body.iter().any(stmt_may_continue))
                || else_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_may_continue))
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            try_body.iter().any(stmt_may_continue)
                || catches
                    .iter()
                    .any(|clause| clause.body.iter().any(stmt_may_continue))
                || finally_body
                    .as_ref()
                    .is_some_and(|body| body.iter().any(stmt_may_continue))
        }
        StmtKind::Synthetic(body) | StmtKind::NamespaceBlock { body, .. } => {
            body.iter().any(stmt_may_continue)
        }
        _ => false,
    }
}

/// Rewrites a block so a `continue` sets `flag` and later statements skip when it is set.
fn transform_block(body: Vec<Stmt>, flag: &str, source: &Stmt) -> Vec<Stmt> {
    let mut out = Vec::new();
    let mut guarded = false;
    for statement in body {
        let may_continue = stmt_may_continue(&statement);
        let mut transformed = transform_stmt(statement, flag, source);
        if guarded {
            transformed = vec![guard_stmt(flag, transformed, source)];
        }
        out.extend(transformed);
        guarded |= may_continue;
    }
    out
}

/// Rewrites one statement for an unrolled iteration.
fn transform_stmt(stmt: Stmt, flag: &str, source: &Stmt) -> Vec<Stmt> {
    let span = stmt.span;
    match stmt.kind {
        StmtKind::Continue(1) => vec![flag_assignment(flag, true, source)],
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => vec![Stmt::new(
            StmtKind::If {
                condition,
                then_body: transform_block(then_body, flag, source),
                elseif_clauses: elseif_clauses
                    .into_iter()
                    .map(|(condition, body)| {
                        (condition, transform_block(body, flag, source))
                    })
                    .collect(),
                else_body: else_body.map(|body| transform_block(body, flag, source)),
            },
            span,
        )],
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => vec![Stmt::new(
            StmtKind::Try {
                try_body: transform_block(try_body, flag, source),
                catches: catches
                    .into_iter()
                    .map(|mut clause| {
                        clause.body = transform_block(clause.body, flag, source);
                        clause
                    })
                    .collect(),
                finally_body,
            },
            span,
        )],
        StmtKind::Synthetic(body) => vec![Stmt::new(
            StmtKind::Synthetic(transform_block(body, flag, source)),
            span,
        )],
        StmtKind::NamespaceBlock { name, body } => vec![Stmt::new(
            StmtKind::NamespaceBlock {
                name,
                body: transform_block(body, flag, source),
            },
            span,
        )],
        kind => vec![Stmt::new(kind, span)],
    }
}

/// Builds `$flag = true|false;` with the loop's physical source profile.
fn flag_assignment(flag: &str, value: bool, source: &Stmt) -> Stmt {
    let mut assignment = Stmt::new(
        StmtKind::Assign {
            name: flag.to_string(),
            value: Expr::new(ExprKind::BoolLiteral(value), source.span),
        },
        source.span,
    );
    assignment.source_mode = source.source_mode;
    assignment.strict_types = source.strict_types;
    assignment
}

/// Wraps `body` in `if (!$flag) { … }` so a preceding `continue` skips it.
fn guard_stmt(flag: &str, body: Vec<Stmt>, source: &Stmt) -> Stmt {
    let mut guard = Stmt::new(
        StmtKind::If {
            condition: Expr::new(
                ExprKind::Not(Box::new(Expr::new(
                    ExprKind::Variable(flag.to_string()),
                    source.span,
                ))),
                source.span,
            ),
            then_body: body,
            elseif_clauses: Vec::new(),
            else_body: None,
        },
        source.span,
    );
    guard.source_mode = source.source_mode;
    guard.strict_types = source.strict_types;
    guard
}

/// Returns whether `expr` is an array literal made only of side-effect-free scalar literals.
pub(super) fn is_safe_literal_array(expr: &Expr) -> bool {
    let literal_entry = |expr: &Expr| literal(expr).is_some();
    match &expr.kind {
        ExprKind::ArrayLiteral(values) => values.iter().all(literal_entry),
        ExprKind::ArrayLiteralAssoc(entries) => entries
            .iter()
            .all(|(key, value)| literal_entry(key) && literal_entry(value)),
        ExprKind::ArrayLiteralMixed(entries) => entries.iter().all(|entry| match entry {
            ArrayEntry::Value(value) | ArrayEntry::Reference(value) => literal_entry(value),
            ArrayEntry::Keyed(key, value) | ArrayEntry::KeyReference(key, value) => {
                literal_entry(key) && literal_entry(value)
            }
            ArrayEntry::Spread(_) => false,
        }),
        _ => false,
    }
}
