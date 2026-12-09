//! Purpose:
//! Implements constant propagation statement support: per-statement
//! environment updates, the reference-volatility ledger, and the
//! function-scope flag feeding the top-level globals guard.
//!
//! Called from:
//! - `crate::optimize::propagate`
//!
//! Key details:
//! - Statements remove only the names their `Invalidation` write set proves
//!   writable; reference-exposure points (`&`-aliases, `global`, `static`,
//!   by-ref captures/foreach/args, superglobals) mark names volatile so they
//!   never carry facts.

use super::*;

mod control;
mod declarations;
mod env;

use control::{
    propagate_do_while_stmt,
    propagate_for_stmt,
    propagate_foreach_stmt,
    propagate_if_stmt,
    propagate_ifdef_stmt,
    propagate_switch_stmt,
    propagate_try_stmt,
    propagate_while_stmt,
};
pub(crate) use declarations::propagate_params;
use declarations::{propagate_enum_case, propagate_method, propagate_property};
use env::{env_after_list_unpack, env_after_scalar_assign};

thread_local! {
    /// Variables that are bound by reference (`$x = &…`) somewhere in the program being
    /// propagated. Their value can change through the alias (another local, an object
    /// property, or a by-reference call result) without a visible local write, so they
    /// must never carry a propagated fact. Conservative across the whole program.
    static REFERENCE_VOLATILE: std::cell::RefCell<crate::fast_hash::FastSet<String>> =
        std::cell::RefCell::new(crate::fast_hash::FastSet::default());
    /// Reference parameters can alias one another; their names belong only to this body.
    static REFERENCE_PARAMETERS: std::cell::RefCell<HashSet<String>> =
        std::cell::RefCell::new(HashSet::default());
}

/// Clears the reference-volatile set before a fresh constant-propagation run.
pub(crate) fn reset_reference_volatile() {
    REFERENCE_VOLATILE.with(|cell| cell.borrow_mut().clear());
}

/// Isolates pre-check guard alias tracking from the regular post-check propagation pass.
pub(crate) fn with_fresh_reference_volatile<R>(f: impl FnOnce() -> R) -> R {
    REFERENCE_VOLATILE.with(|cell| {
        let previous = cell.replace(crate::superglobals::SUPERGLOBALS.iter()
            .map(|name| name.to_string()).collect());
        let result = f();
        cell.replace(previous);
        result
    })
}

/// Marks `name` as bound by reference, disabling constant propagation for it.
pub(in crate::optimize) fn mark_reference_volatile(name: &str) {
    REFERENCE_VOLATILE.with(|cell| {
        cell.borrow_mut().insert(name.to_string());
    });
}

/// Returns true when `name` is bound by reference and must not carry a propagated constant.
pub(in crate::optimize) fn is_reference_volatile(name: &str) -> bool {
    REFERENCE_VOLATILE.with(|cell| cell.borrow().contains(name))
        || REFERENCE_PARAMETERS.with(|cell| cell.borrow().contains(name))
}

/// Collects reference parameter names without changing declaration or variadic metadata.
pub(in crate::optimize) fn reference_parameter_names(
    params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
    variadic: Option<&str>, variadic_by_ref: bool,
) -> HashSet<String> {
    let mut names = params.iter().filter(|(_, _, _, by_ref)| *by_ref)
        .map(|(name, _, _, _)| name.clone()).collect::<HashSet<_>>();
    if let Some(name) = variadic.filter(|_| variadic_by_ref) { names.insert(name.to_string()); }
    names
}

/// Identifies closure bindings that copy values instead of inheriting an outer reference.
pub(in crate::optimize) fn closure_value_binding_names(
    params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
    captures: &[String], capture_refs: &[String],
    variadic: Option<&str>, variadic_by_ref: bool,
) -> HashSet<String> {
    let mut names = params.iter().filter(|(_, _, _, by_ref)| !*by_ref)
        .map(|(name, ..)| name.clone()).collect::<HashSet<_>>();
    names.extend(captures.iter().filter(|name| !capture_refs.contains(name)).cloned());
    if let Some(name) = variadic.filter(|_| !variadic_by_ref) { names.insert(name.to_string()); }
    names
}

/// Restores only the reference flags shadowed by a closure's by-value bindings.
struct ReferenceValueScope(Vec<(String, bool)>);

impl Drop for ReferenceValueScope {
    /// Keeps references discovered in unrelated bindings while restoring the enclosing values.
    fn drop(&mut self) {
        REFERENCE_VOLATILE.with(|cell| {
            let mut names = cell.borrow_mut();
            for (name, present) in &self.0 {
                if *present { names.insert(name.clone()); } else { names.remove(name); }
            }
        });
    }
}

/// Isolates by-value closure bindings from same-spelled exposed references in other scopes.
pub(in crate::optimize) fn with_reference_value_scope<R>(
    names: HashSet<String>, f: impl FnOnce() -> R,
) -> R {
    let _guard = ReferenceValueScope(REFERENCE_VOLATILE.with(|cell| {
        let mut current = cell.borrow_mut();
        names.into_iter().map(|name| {
            let present = current.remove(&name);
            (name, present)
        }).collect()
    }));
    f()
}

/// Restores reference parameter names without losing globally exposed aliases discovered in a body.
struct ReferenceParameterScope(HashSet<String>);

impl Drop for ReferenceParameterScope {
    /// Restores the enclosing function's parameters even if propagation unwinds.
    fn drop(&mut self) {
        REFERENCE_PARAMETERS.with(|cell| { cell.replace(std::mem::take(&mut self.0)); });
    }
}

/// Propagates one function-like body while refusing facts about possibly aliased parameters.
pub(in crate::optimize) fn with_reference_parameter_scope<R>(
    by_ref_return: bool, parameters: HashSet<String>, f: impl FnOnce() -> R,
) -> R {
    let _guard = ReferenceParameterScope(REFERENCE_PARAMETERS.with(|cell| cell.replace(parameters)));
    with_function_scope_mode(by_ref_return, f)
}

thread_local! {
    /// True while propagating a function, method, or closure body. Top-level
    /// locals are globals, so calls to global-writing callees invalidate
    /// everything there; inside function bodies the `global`-bound names are
    /// volatile instead.
    static IN_FUNCTION_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// True while propagating a function-like body whose return expression must remain an
    /// addressable place. Substituting a local with its constant value would destroy reference
    /// identity before EIR lowering sees the return.
    static IN_BY_REF_RETURN_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with the propagation scope marked as a function/method/closure
/// body, restoring the previous scope afterwards.
pub(in crate::optimize) fn with_function_scope<R>(f: impl FnOnce() -> R) -> R {
    with_function_scope_mode(false, f)
}

/// Runs `f` in a function-like scope while preserving by-reference return identity.
pub(in crate::optimize) fn with_function_scope_mode<R>(
    by_ref_return: bool,
    f: impl FnOnce() -> R,
) -> R {
    IN_FUNCTION_SCOPE.with(|cell| {
        let previous = cell.replace(true);
        let result = IN_BY_REF_RETURN_SCOPE.with(|by_ref_cell| {
            let previous_by_ref = by_ref_cell.replace(by_ref_return);
            let result = f();
            by_ref_cell.set(previous_by_ref);
            result
        });
        cell.set(previous);
        result
    })
}

/// Returns true while propagating inside a function/method/closure body.
pub(in crate::optimize) fn in_function_scope() -> bool {
    IN_FUNCTION_SCOPE.with(|cell| cell.get())
}

/// Returns true when a return expression must preserve its source place.
fn in_by_ref_return_scope() -> bool {
    IN_BY_REF_RETURN_SCOPE.with(|cell| cell.get())
}

/// Removes from the environment every local the given expressions can write
/// (targeted invalidation); an unknowable write set clears it entirely.
fn env_after_expr_side_effects(mut env: ConstantEnv, exprs: &[&Expr]) -> ConstantEnv {
    for expr in exprs {
        expr_invalidation(expr).apply(&mut env);
    }
    env
}

/// Propagates the key and the value of an element write in PHP's evaluation order.
///
/// An index *expression* is frozen into a temporary before the right-hand side runs, so it
/// folds against the environment as it stands here. A plain *variable* index is instead read
/// at store time, after the right-hand side, so folding it against the current environment
/// would bake in a value the right-hand side is still free to overwrite — turning
/// `$i = 0; $a[$i] = ($i = 1);` into a write to index 0. Folding it against the post-value
/// environment leaves it a variable whenever the right-hand side can touch it, which is what
/// lets IR lowering defer the read.
fn propagate_write_key_and_value(index: Expr, value: Expr, env: &ConstantEnv) -> (Expr, Expr) {
    let ExprKind::Variable(name) = &index.kind else {
        let index = propagate_expr(index, env);
        return (index, propagate_expr(value, env));
    };
    let value = propagate_expr(value, env);
    // Folding a bare variable consults exactly one entry, so carry that one through the
    // invalidation instead of cloning the whole environment: this runs on every element
    // write in the program and `ConstantEnv` is a map over every live local.
    let mut after: ConstantEnv = HashMap::default();
    if let Some(fact) = env.get(name.as_str()) {
        after.insert(name.clone(), fact.clone());
    }
    let after = env_after_expr_side_effects(after, &[&value]);
    (propagate_expr(index, &after), value)
}

/// Returns true when every part of a nested write target is a bare variable.
///
/// `$a[$i][$j]` qualifies; `$a[f()][$i]` does not. The distinction is what makes deferring the
/// WHOLE target past the right-hand side safe: with no index expression there is no side effect
/// whose order could change, so the only thing that moves is the READ of each variable — which is
/// exactly PHP's store-time rule, applied to a chain instead of one index.
fn nested_target_is_all_bare_variables(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::Variable(_) => true,
        ExprKind::ArrayAccess { array, index } => {
            matches!(index.kind, ExprKind::Variable(_))
                && nested_target_is_all_bare_variables(array)
        }
        _ => false,
    }
}

/// Iterates through a block of statements, propagating constants and stopping early
/// when a terminal effect (return, throw, exit) is encountered.
pub(crate) fn propagate_block(body: Vec<Stmt>, mut env: ConstantEnv) -> (Vec<Stmt>, ConstantEnv) {
    let mut propagated = Vec::new();
    for stmt in body {
        let (stmt, next_env) = propagate_stmt(stmt, env);
        let stops_here = !matches!(stmt_terminal_effect(&stmt), TerminalEffect::FallsThrough);
        propagated.push(stmt);
        env = next_env;
        if stops_here {
            break;
        }
    }
    (propagated, env)
}

/// Dispatches constant propagation for a single statement, applying expression-level
/// propagation and computing the output environment for each statement variant.
/// Returns the rewritten statement and the constant environment after the statement.
pub(crate) fn propagate_stmt(stmt: Stmt, env: ConstantEnv) -> (Stmt, ConstantEnv) {
    let profile = stmt.profile();
    crate::source::with_parse_mode(profile, || propagate_stmt_in_source_mode(stmt, env))
}

/// Propagates one statement while reconstructed nodes inherit its physical source mode.
fn propagate_stmt_in_source_mode(stmt: Stmt, env: ConstantEnv) -> (Stmt, ConstantEnv) {
    let span = stmt.span;
    match stmt.kind {
        StmtKind::Synthetic(stmts) => {
            let (stmts, next_env) = propagate_block(stmts, env);
            (Stmt::new(StmtKind::Synthetic(stmts), span), next_env)
        }
        StmtKind::IncludeOnceMark { source_path } => (
            Stmt::new(StmtKind::IncludeOnceMark { source_path }, span),
            HashMap::default(),
        ),
        StmtKind::IncludeOnceGuard { source_path, required, body } => {
            let (body, _) = propagate_block(body, HashMap::default());
            (
                Stmt::new(StmtKind::IncludeOnceGuard { source_path, required, body }, span),
                HashMap::default(),
            )
        }
        StmtKind::Echo(expr) => {
            let expr = propagate_expr(expr, &env);
            let next_env = env_after_expr_side_effects(env, &[&expr]);
            (Stmt::new(StmtKind::Echo(expr), span), next_env)
        }
        StmtKind::Assign { name, value } => {
            let value = propagate_expr(value, &env);
            let mut next_env = env_after_scalar_assign(env, &name, &value);
            (Stmt::new(StmtKind::Assign { name, value }, span), std::mem::take(&mut next_env))
        }
        StmtKind::RefAssign { target, source } => {
            // The target — and the local at the root of the source lvalue — alias one
            // storage cell; either side can change the other's value invisibly, so
            // neither may carry a constant. `$t = &$a[0]` exposes `$a`'s storage the
            // same way a plain-variable source exposes that variable.
            mark_reference_volatile(&target);
            if let Some(root) = lvalue_root(&source) {
                mark_reference_volatile(root);
            }
            (
                Stmt::new(StmtKind::RefAssign { target, source }, span),
                HashMap::default(),
            )
        }
        StmtKind::TypedAssign {
            type_expr,
            name,
            value,
        } => {
            let value = propagate_expr(value, &env);
            let mut next_env = env_after_scalar_assign(env, &name, &value);
            (
                Stmt::new(
                    StmtKind::TypedAssign {
                        type_expr,
                        name,
                        value,
                    },
                    span,
                ),
                std::mem::take(&mut next_env),
            )
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => propagate_if_stmt(condition, then_body, elseif_clauses, else_body, span, env),
        StmtKind::IfDef {
            symbol,
            then_body,
            else_body,
        } => propagate_ifdef_stmt(symbol, then_body, else_body, span, env),
        StmtKind::While { condition, body } => propagate_while_stmt(condition, body, span, env),
        StmtKind::DoWhile { body, condition } => propagate_do_while_stmt(body, condition, span, env),
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => propagate_for_stmt(init, condition, update, body, span, env),
        StmtKind::ArrayAssign {
            array,
            index,
            value,
        } => {
            let (index, value) = propagate_write_key_and_value(index, value, &env);
            let mut next_env = env_after_expr_side_effects(env, &[&index, &value]);
            // `$GLOBALS['name'] = …` writes the program-global `name` through the global
            // table (the lowering routes it to `StoreGlobal`), so every propagated binding —
            // the named global included — must be dropped here.
            if array == "GLOBALS" {
                next_env.clear();
            } else {
                next_env.remove(&array);
            }
            (
                Stmt::new(
                    StmtKind::ArrayAssign {
                        array,
                        index,
                        value,
                    },
                    span,
                ),
                next_env,
            )
        }
        StmtKind::NestedArrayAssign { target, value } => {
            // The root names writable storage, not an ordinary read. Substituting its
            // known literal lets later folding replace the parent by a detached scalar.
            let mut write_env = env.clone();
            let mut root = &target;
            while let ExprKind::ArrayAccess { array, .. } = &root.kind { root = array; }
            if let ExprKind::Variable(name) = &root.kind { write_env.remove(name); }
            // The store-time rule, extended to a chain. `$a[$i][$i] = ($i = 1)` reads BOTH
            // indices after the right-hand side, so folding them against the pre-value
            // environment writes through the old ones. Deferring the whole target is only sound
            // when it carries no index EXPRESSION — otherwise this would move a call across the
            // right-hand side — so the shape is checked first and anything else keeps its order.
            let (target, value) = if nested_target_is_all_bare_variables(&target) {
                let value = propagate_expr(value, &write_env);
                let after = env_after_expr_side_effects(write_env, &[&value]);
                (propagate_expr(target, &after), value)
            } else {
                let target = propagate_expr(target, &write_env);
                (target, propagate_expr(value, &write_env))
            };
            let mut next_env = env;
            let stmt = Stmt::new(StmtKind::NestedArrayAssign { target, value }, span);
            stmt_invalidation(&stmt).apply(&mut next_env);
            (stmt, next_env)
        }
        StmtKind::ArrayPush { array, value } => {
            let value = propagate_expr(value, &env);
            let mut next_env = env_after_expr_side_effects(env, &[&value]);
            next_env.remove(&array);
            (
                Stmt::new(StmtKind::ArrayPush { array, value }, span),
                next_env,
            )
        }
        StmtKind::Foreach {
            array,
            key_var,
            value_var,
            value_by_ref,
            body,
        } => propagate_foreach_stmt(array, key_var, value_var, value_by_ref, body, span, env),
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => propagate_switch_stmt(subject, cases, default, span, env),
        StmtKind::Include {
            path,
            once,
            required,
        } => (
            Stmt::new(
                StmtKind::Include {
                    path,
                    once,
                    required,
                },
                span,
            ),
            HashMap::default(),
        ),
        StmtKind::Throw(expr) => {
            let expr = propagate_expr(expr, &env);
            (Stmt::new(StmtKind::Throw(expr), span), HashMap::default())
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => propagate_try_stmt(try_body, catches, finally_body, span, env),
        StmtKind::Break(levels) => (Stmt::new(StmtKind::Break(levels), span), env),
        StmtKind::Continue(levels) => (Stmt::new(StmtKind::Continue(levels), span), env),
        // `goto` is lowered before any optimizer pass runs, and a label that survives belongs
        // to a file without one: it is an inert statement that no jump can reach.
        kind @ (StmtKind::Goto(_) | StmtKind::GotoLabel(_)) => (Stmt::new(kind, span), env),
        StmtKind::ExprStmt(expr) => {
            let expr = propagate_expr(expr, &env);
            // Targeted invalidation covers `unset` (including array-element
            // targets), by-ref call arguments, and the top-level globals guard.
            let mut next_env = env;
            expr_invalidation(&expr).apply(&mut next_env);
            (Stmt::new(StmtKind::ExprStmt(expr), span), next_env)
        }
        StmtKind::NamespaceDecl { name } => (Stmt::new(StmtKind::NamespaceDecl { name }, span), env),
        StmtKind::NamespaceBlock { name, body } => {
            let (body, _) = propagate_block(body, HashMap::default());
            (
                Stmt::new(StmtKind::NamespaceBlock { name, body }, span),
                env,
            )
        }
        StmtKind::UseDecl { imports } => (Stmt::new(StmtKind::UseDecl { imports }, span), env),
        StmtKind::FunctionDecl {
            by_ref_return,
            name,
            type_params,
            params,
            param_attributes,
            variadic,
            variadic_by_ref,
            variadic_type,
            return_type,
            body,
          } => {
              let reference_parameters = reference_parameter_names(&params, variadic.as_deref(), variadic_by_ref);
              (
                  Stmt::new(
                      StmtKind::FunctionDecl {
                          by_ref_return,
                          name,
                          type_params,
                          params: propagate_params(params),
                          param_attributes,
                          variadic,
                          variadic_by_ref,
                          variadic_type,
                          return_type,
                          body: with_reference_parameter_scope(by_ref_return, reference_parameters, || {
                              crate::optimize::generator_bodies::rewrite_preserving_yield(
                                  body,
                                  |body| propagate_block(body, HashMap::default()).0,
                              )
                          }),
                      },
                      span,
                  ),
                  env,
              )
          },
        StmtKind::Return(expr) => {
            let expr = if in_by_ref_return_scope() {
                expr
            } else {
                expr.map(|expr| propagate_expr(expr, &env))
            };
            (Stmt::new(StmtKind::Return(expr), span), env)
        }
        StmtKind::ConstDecl { name, value } => {
            let value = propagate_expr(value, &env);
            (Stmt::new(StmtKind::ConstDecl { name, value }, span), env)
        }
        StmtKind::ListUnpack { vars, value } => {
            let value = propagate_expr(value, &env);
            let next_env = env_after_list_unpack(env, &vars, &value);
            (
                Stmt::new(StmtKind::ListUnpack { vars, value }, span),
                next_env,
            )
        }
        StmtKind::Global { vars } => {
            // A global-bound local aliases global storage: any callee can rewrite it
            // without a visible local write, so it must never carry a constant.
            let mut next_env = env;
            for var in &vars {
                mark_reference_volatile(var);
                next_env.remove(var);
            }
            (Stmt::new(StmtKind::Global { vars }, span), next_env)
        }
        StmtKind::StaticVar { name, init } => {
            // A static-bound local aliases the function's shared static cell: a
            // recursive call can rewrite it, so it must never carry a constant.
            mark_reference_volatile(&name);
            let init = propagate_expr(init, &env);
            let mut next_env = env;
            next_env.remove(&name);
            (
                Stmt::new(StmtKind::StaticVar { name, init }, span),
                next_env,
            )
        }
        StmtKind::ClassDecl {
            generics,
            name,
            doc_comment,
            extends,
            implements,
            is_abstract,
            is_final,
            is_readonly_class,
            trait_uses,
            properties,
            methods,
        constants,
        } => (
            Stmt::new(
                StmtKind::ClassDecl {
                    generics,
                    name,
                    doc_comment,
                    extends,
                    implements,
                    is_abstract,
                    is_final,
                    is_readonly_class,
                    trait_uses,
                    properties: properties.into_iter().map(propagate_property).collect(),
                    methods: methods.into_iter().map(propagate_method).collect(),
                constants,
                },
                span,
            ),
            env,
        ),
        StmtKind::EnumDecl {
            name,
            generics,
            backing_type,
            cases,
            implements,
            trait_uses,
            methods,
            constants,
        } => (
            Stmt::new(
                StmtKind::EnumDecl {
                    name,
                    generics,
                    backing_type,
                    implements,
                    trait_uses,
                    methods: methods.into_iter().map(propagate_method).collect(),
                    constants,
                    cases: cases.into_iter().map(propagate_enum_case).collect(),
                },
                span,
            ),
            env,
        ),
        StmtKind::PackedClassDecl { name, fields } => {
            (Stmt::new(StmtKind::PackedClassDecl { name, fields }, span), env)
        }
        StmtKind::InterfaceDecl {
            generics,
            name,
            extends,
            properties,
            methods,
        constants,
        } => (
            Stmt::new(
                StmtKind::InterfaceDecl {
                    generics,
                    name,
                    extends,
                    properties: properties.into_iter().map(propagate_property).collect(),
                    methods: methods.into_iter().map(propagate_method).collect(),
                constants,
                },
                span,
            ),
            env,
        ),
        StmtKind::TraitDecl {
            name,
            generics,
            trait_uses,
            properties,
            methods,
        constants,
        } => (
            Stmt::new(
                StmtKind::TraitDecl {
                    name,
                    generics,
                    trait_uses,
                    properties: properties.into_iter().map(propagate_property).collect(),
                    methods: methods.into_iter().map(propagate_method).collect(),
                constants,
                },
                span,
            ),
            env,
        ),
        StmtKind::PropertyAssign {
            object,
            property,
            value,
        } => {
            let object = propagate_expr(*object, &env);
            let value = propagate_expr(value, &env);
            let next_env = env_after_expr_side_effects(env, &[&object, &value]);
            (
                Stmt::new(
                    StmtKind::PropertyAssign {
                        object: Box::new(object),
                        property,
                        value,
                    },
                    span,
                ),
                next_env,
            )
        }
        StmtKind::PropertyRefAssign {
            object,
            property,
            source,
        } => {
            if let Some(root) = lvalue_root(&source) {
                mark_reference_volatile(root);
            }
            let object = propagate_expr(*object, &env);
            let source = propagate_expr(source, &env);
            (
                Stmt::new(
                    StmtKind::PropertyRefAssign {
                        object: Box::new(object),
                        property,
                        source,
                    },
                    span,
                ),
                HashMap::default(),
            )
        }
        StmtKind::StaticPropertyAssign {
            receiver,
            property,
            value,
        } => {
            let value = propagate_expr(value, &env);
            let next_env = env_after_expr_side_effects(env, &[&value]);
            (
                Stmt::new(
                    StmtKind::StaticPropertyAssign {
                        receiver,
                        property,
                        value,
                    },
                    span,
                ),
                next_env,
            )
        }
        StmtKind::StaticPropertyArrayPush {
            receiver,
            property,
            value,
        } => {
            let value = propagate_expr(value, &env);
            let next_env = env_after_expr_side_effects(env, &[&value]);
            (
                Stmt::new(
                    StmtKind::StaticPropertyArrayPush {
                        receiver,
                        property,
                        value,
                    },
                    span,
                ),
                next_env,
            )
        }
        StmtKind::StaticPropertyArrayAssign {
            receiver,
            property,
            index,
            value,
        } => {
            // The store-time rule, as for the property and bare-local arms.
            let (index, value) = propagate_write_key_and_value(index, value, &env);
            let next_env = env_after_expr_side_effects(env, &[&index, &value]);
            (
                Stmt::new(
                    StmtKind::StaticPropertyArrayAssign {
                        receiver,
                        property,
                        index,
                        value,
                    },
                    span,
                ),
                next_env,
            )
        }
        StmtKind::StaticPropertyElementRefAssign {
            receiver,
            property,
            index,
            source,
        } => {
            let index = propagate_expr(index, &env);
            let source = propagate_expr(source, &env);
            let next_env = env_after_expr_side_effects(env, &[&index, &source]);
            (
                Stmt::new(
                    StmtKind::StaticPropertyElementRefAssign {
                        receiver,
                        property,
                        index,
                        source,
                    },
                    span,
                ),
                next_env,
            )
        }
        StmtKind::DynamicStaticPropertyWrite {
            receiver,
            property,
            index,
            append,
            value,
        } => {
            let property = propagate_expr(*property, &env);
            let index = index.map(|index| propagate_expr(index, &env));
            let value = propagate_expr(value, &env);
            let mut effect_exprs = vec![&property];
            if let Some(index) = &index {
                effect_exprs.push(index);
            }
            effect_exprs.push(&value);
            let next_env = env_after_expr_side_effects(env, &effect_exprs);
            (
                Stmt::new(
                    StmtKind::DynamicStaticPropertyWrite {
                        receiver,
                        property: Box::new(property),
                        index,
                        append,
                        value,
                    },
                    span,
                ),
                next_env,
            )
        }
        StmtKind::PropertyArrayPush {
            object,
            property,
            value,
        } => {
            let object = propagate_expr(*object, &env);
            let value = propagate_expr(value, &env);
            let next_env = env_after_expr_side_effects(env, &[&object, &value]);
            (
                Stmt::new(
                    StmtKind::PropertyArrayPush {
                        object: Box::new(object),
                        property,
                        value,
                    },
                    span,
                ),
                next_env,
            )
        }
        StmtKind::PropertyArrayAssign {
            object,
            property,
            index,
            value,
        } => {
            let object = propagate_expr(*object, &env);
            // Same store-time rule the bare-local `ArrayAssign` arm above follows: a plain
            // variable index is read AFTER the right-hand side, so folding it against the
            // pre-value environment writes to the old index. Fixing the lowering alone changes
            // nothing — this fold has already replaced `$i` with its constant by then.
            let (index, value) = propagate_write_key_and_value(index, value, &env);
            let next_env = env_after_expr_side_effects(env, &[&object, &index, &value]);
            (
                Stmt::new(
                    StmtKind::PropertyArrayAssign {
                        object: Box::new(object),
                        property,
                        index,
                        value,
                    },
                    span,
                ),
                next_env,
            )
        }
        StmtKind::ExternFunctionDecl {
            name,
            params,
            return_type,
            library,
        } => (
            Stmt::new(
                StmtKind::ExternFunctionDecl {
                    name,
                    params,
                    return_type,
                    library,
                },
                span,
            ),
            env,
        ),
        StmtKind::ExternClassDecl { name, fields } => (
            Stmt::new(StmtKind::ExternClassDecl { name, fields }, span),
            env,
        ),
        StmtKind::ClassLikeActivate { name, kind, source_path, starts_inactive } => (
            Stmt::new(StmtKind::ClassLikeActivate { name, kind, source_path, starts_inactive }, span),
            env,
        ),
        StmtKind::ExternGlobalDecl { name, c_type } => (
            Stmt::new(StmtKind::ExternGlobalDecl { name, c_type }, span),
            env,
        ),
        StmtKind::FunctionVariantGroup { name, variants } => (
            Stmt::new(StmtKind::FunctionVariantGroup { name, variants }, span),
            env,
        ),
        StmtKind::FunctionVariantMark { name, variant } => (
            Stmt::new(StmtKind::FunctionVariantMark { name, variant }, span),
            HashMap::default(),
        ),
    }
}
