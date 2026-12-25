//! Purpose:
//! Answers whether a function body can store into one local, or bind it by reference, by
//! walking every statement and expression that shares the local's scope.
//!
//! Called from:
//! - `super::closures` for by-reference capture widening and element-write ordering checks.
//! - `crate::ir_lower::function` to select the statics that need a persistent reference cell.
//! - `crate::ir_lower::global_references` to order main's variables in scope listings.
//!
//! Key details:
//! - Both matches are exhaustive with no wildcard arm, so a new AST node is a compile error
//!   here rather than a silent "not used". Every shape that cannot be ruled out answers true.
//! - The reference question ignores plain assignments: they never expose the local's storage.
//! - Operands are visited in the order PHP compiles them, because the same walk also lists a
//!   body's variables in that order.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::parser::ast::{CallableTarget, Expr, ExprKind, InstanceOfTarget, Stmt, StmtKind};
use crate::types::{ClassInfo, FunctionSig};

/// The local being looked for, and which of its uses count.
#[derive(Clone, Copy)]
struct Probe<'a> {
    /// Local name without the leading `$`.
    name: &'a str,
    /// The program's callable signatures when only reference bindings count; `None` when
    /// every store does.
    callees: Option<Callees<'a>>,
    /// Look for the creation of a callable with a by-reference parameter instead of a local.
    seeks_callable: bool,
    /// Count `unset($name)`: in a function it leaves a global, so the name needs its own storage.
    counts_unset: bool,
    /// Collects the position at which each variable name first appears. The probed name is then
    /// empty, so nothing matches and the walk visits the whole body.
    seen: Option<&'a RefCell<HashMap<String, usize>>>,
}

/// Signatures that settle whether a call can bind a bare variable argument by reference.
#[derive(Clone, Copy)]
struct Callees<'a> {
    /// User functions by canonical name.
    functions: &'a HashMap<String, FunctionSig>,
    /// Classes by canonical name, for calls whose receiver type this walk does not know.
    classes: &'a HashMap<String, ClassInfo>,
    /// Whether the body itself creates a callable that takes a parameter by reference. Any
    /// other callable value is opaque and receives the static through a reference marker.
    local_callable: bool,
}

impl Callees<'_> {
    /// Returns whether any class declares a by-reference parameter on the named method, or on
    /// any method when the name is only known at run time.
    fn member_binds(&self, method: Option<&str>) -> bool {
        self.classes.values().any(|class| {
            class.methods.iter().chain(class.static_methods.iter()).any(|(name, sig)| {
                method.is_none_or(|method| method.eq_ignore_ascii_case(name))
                    && sig.ref_params.contains(&true)
            })
        })
    }
}

/// How a call names its target, as far as the walk can tell.
#[derive(Clone, Copy)]
enum Callee<'a> {
    /// A function called by name.
    Function(&'a str),
    /// A method or constructor of an unresolved class; `None` when its name is dynamic.
    Member(Option<&'a str>),
    /// A closure or another callable value.
    Value,
}

impl Probe<'_> {
    /// Returns whether a plain store to `target` counts as a use of the probed local.
    fn stores(&self, target: &str) -> bool {
        self.names(target) && self.callees.is_none()
    }

    /// Returns whether `variable` is the probed local, recording the name when positions are
    /// collected.
    fn names(&self, variable: &str) -> bool {
        if let Some(seen) = self.seen {
            let mut seen = seen.borrow_mut();
            if !seen.contains_key(variable) {
                let position = seen.len();
                seen.insert(variable.to_string(), position);
            }
        }
        variable == self.name
    }

    /// Returns whether binding `place` by reference exposes the probed local's storage, either
    /// whole or through one of its elements. Only the reference question asks this.
    fn references(&self, place: &Expr) -> bool {
        if self.callees.is_none() {
            return false;
        }
        match &place.kind {
            ExprKind::Variable(name) => name == self.name,
            ExprKind::ArrayAccess { array, .. } => self.references(array),
            _ => false,
        }
    }
}

/// Returns the function statics of one body that some construct in it binds by reference.
///
/// Such a static must own a persistent managed cell: PHP makes `$x` in `static $x` a reference
/// to the static's storage, so an alias, capture or by-reference parameter writes that storage.
pub(crate) fn statics_used_by_reference(
    body: &[Stmt],
    functions: &HashMap<String, FunctionSig>,
    classes: &HashMap<String, ClassInfo>,
) -> HashSet<String> {
    let mut names = HashSet::new();
    collect_static_names(body, &mut names);
    retain_names_used_by_reference(body, names, functions, classes, false)
}

/// Returns the program globals one body binds by reference, or leaves through `unset()`.
///
/// `candidates` are main's globals. A function passes `None`: only the names its own `global`
/// declarations introduce are global there.
pub(crate) fn globals_used_by_reference(
    body: &[Stmt],
    candidates: Option<&HashSet<String>>,
    functions: &HashMap<String, FunctionSig>,
    classes: &HashMap<String, ClassInfo>,
) -> HashSet<String> {
    let names = candidates.cloned()
        .unwrap_or_else(|| crate::global_decls::collect_global_var_names(body));
    // A call through a string or array callable can lower as a direct call, which addresses the
    // argument's storage instead of passing a reference marker.
    let callables = Callees { functions, classes, local_callable: false };
    let named_callable_binds = callables.member_binds(None)
        || functions.values().any(|sig| sig.ref_params.contains(&true));
    let mut unset = names.clone();
    unset.retain(|name| candidates.is_none() && body_uses_local(body, Probe {
        name, callees: Some(callables), seeks_callable: false, counts_unset: true, seen: None,
    }));
    let mut used = retain_names_used_by_reference(
        body, names, functions, classes, named_callable_binds,
    );
    used.extend(unset);
    used
}

/// Returns the position of each variable a body names, in the order PHP lists them in its scope.
///
/// Nested functions and closure bodies have their own scope and do not count.
pub(crate) fn variables_in_source_order(
    body: &[Stmt],
    functions: &HashMap<String, FunctionSig>,
    classes: &HashMap<String, ClassInfo>,
) -> HashMap<String, usize> {
    let seen = RefCell::new(HashMap::new());
    let callees = Some(Callees { functions, classes, local_callable: false });
    for stmt in body {
        // Statement by statement: a shape the walk cannot rule out only ends its own statement.
        stmt_uses_local(stmt, Probe {
            name: "", callees, seeks_callable: false, counts_unset: false, seen: Some(&seen),
        });
    }
    seen.into_inner()
}

/// Keeps the candidate names that some construct in the body binds by reference.
///
/// `callable_binds` makes every call through a callable value count, whatever the body creates.
fn retain_names_used_by_reference(
    body: &[Stmt],
    mut names: HashSet<String>,
    functions: &HashMap<String, FunctionSig>,
    classes: &HashMap<String, ClassInfo>,
    callable_binds: bool,
) -> HashSet<String> {
    if names.is_empty() {
        return names;
    }
    let mut callees = Callees { functions, classes, local_callable: false };
    // No PHP variable has an empty name, so this probe matches nothing but callables.
    callees.local_callable = callable_binds
        || body_uses_local(body, Probe { name: "", callees: Some(callees), seeks_callable: true, counts_unset: false, seen: None });
    let callees = Some(callees);
    names.retain(|name| body_uses_local(body, Probe { name, callees, seeks_callable: false, counts_unset: false, seen: None }));
    names
}

/// Collects the names a body declares `static`, including inside nested statement blocks.
fn collect_static_names(body: &[Stmt], names: &mut HashSet<String>) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::StaticVar { name, .. } => {
                names.insert(name.clone());
            }
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                collect_static_names(then_body, names);
                for (_, body) in elseif_clauses {
                    collect_static_names(body, names);
                }
                collect_static_names(else_body.as_deref().unwrap_or_default(), names);
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                collect_static_names(then_body, names);
                collect_static_names(else_body.as_deref().unwrap_or_default(), names);
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Foreach { body, .. }
            | StmtKind::Synthetic(body)
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. } => collect_static_names(body, names),
            StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    collect_static_names(body, names);
                }
                collect_static_names(default.as_deref().unwrap_or_default(), names);
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                collect_static_names(try_body, names);
                for clause in catches {
                    collect_static_names(&clause.body, names);
                }
                collect_static_names(finally_body.as_deref().unwrap_or_default(), names);
            }
            _ => {}
        }
    }
}

/// Returns true when an expression can store into the local named `name`.
pub(crate) fn expr_writes_local(expr: &Expr, name: &str) -> bool {
    expr_uses_local(expr, Probe { name, callees: None, seeks_callable: false, counts_unset: false, seen: None })
}

/// Returns true when `body` can STORE into the local named `name`.
///
/// Drives whether a by-reference capture's cell is widened to `Mixed`. The cell has to be able
/// to hold anything the closure stores through it, because a PHP reference has no type; a
/// capture the body only READS keeps its exact type, which is what stops the widening from
/// pushing unrelated locals into `Mixed`.
///
/// CONSERVATIVE BY CONSTRUCTION. Every shape this cannot rule out answers true, and both matches
/// below are exhaustive with no wildcard arm, so a new AST node is a compile error here rather
/// than a silent "not written". That polarity is the whole point: a missed write leaves the cell
/// narrowly typed and silently reinterprets whatever is stored through it — the exact defect
/// this gate exists to prevent — while a spurious true only widens a cell that did not need it.
pub(super) fn body_writes_local(body: &[Stmt], name: &str) -> bool {
    body_uses_local(body, Probe { name, callees: None, seeks_callable: false, counts_unset: false, seen: None })
}

/// Returns true when any statement of a body uses the probed local.
fn body_uses_local(body: &[Stmt], probe: Probe<'_>) -> bool {
    body.iter().any(|stmt| stmt_uses_local(stmt, probe))
}

/// Returns true when a statement uses the probed local.
fn stmt_uses_local(stmt: &Stmt, probe: Probe<'_>) -> bool {
    match &stmt.kind {
        // Direct stores to the bare name.
        StmtKind::Assign { name: target, value } | StmtKind::TypedAssign { name: target, value, .. } => {
            probe.stores(target) || expr_uses_local(value, probe)
        }
        StmtKind::ArrayAssign { array, index, value } => {
            probe.stores(array) || expr_uses_local(index, probe) || expr_uses_local(value, probe)
        }
        StmtKind::ArrayPush { array, value } => probe.stores(array) || expr_uses_local(value, probe),
        StmtKind::ListUnpack { vars, value } => {
            expr_uses_local(value, probe) || vars.iter().any(|var| probe.stores(var))
        }
        StmtKind::StaticVar { name: target, init } => probe.stores(target) || expr_uses_local(init, probe),
        StmtKind::Global { vars } => vars.iter().any(|var| probe.stores(var)),
        // `$name = &$x` rebinds the name; `$x = &$name` aliases it, and the alias can be stored
        // through afterwards, so either side counts.
        StmtKind::RefAssign { target, source } => {
            probe.names(target) || probe.references(source) || expr_uses_local(source, probe)
        }
        StmtKind::Foreach { array, key_var, value_var, value_by_ref, body } => {
            expr_uses_local(array, probe)
                || probe.stores(value_var)
                || key_var.as_deref().is_some_and(|key| probe.stores(key))
                || (*value_by_ref && (value_var == probe.name || probe.references(array)))
                || body_uses_local(body, probe)
        }

        // Pure recursion: these carry expressions or bodies but do not name a local themselves.
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. } => expr_uses_local(expr, probe),
        StmtKind::Return(expr) => expr.as_ref().is_some_and(|expr| expr_uses_local(expr, probe)),
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            expr_uses_local(index, probe) || expr_uses_local(value, probe)
        }
        StmtKind::PropertyArrayAssign { object, index, value, .. } => {
            expr_uses_local(object, probe)
                || expr_uses_local(index, probe)
                || expr_uses_local(value, probe)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_uses_local(target, probe) || expr_uses_local(value, probe)
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            expr_uses_local(object, probe) || expr_uses_local(value, probe)
        }
        StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
            expr_uses_local(condition, probe)
                || body_uses_local(then_body, probe)
                || elseif_clauses.iter().any(|(condition, body)| {
                    expr_uses_local(condition, probe) || body_uses_local(body, probe)
                })
                || else_body.as_ref().is_some_and(|body| body_uses_local(body, probe))
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            body_uses_local(then_body, probe)
                || else_body.as_ref().is_some_and(|body| body_uses_local(body, probe))
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            body_uses_local(body, probe) || expr_uses_local(condition, probe)
        }
        StmtKind::For { init, condition, update, body } => {
            init.as_deref().is_some_and(|stmt| stmt_uses_local(stmt, probe))
                || body_uses_local(body, probe)
                || update.as_deref().is_some_and(|stmt| stmt_uses_local(stmt, probe))
                || condition.as_ref().is_some_and(|expr| expr_uses_local(expr, probe))
        }
        StmtKind::Switch { subject, cases, default } => {
            expr_uses_local(subject, probe)
                || cases.iter().any(|(patterns, body)| {
                    patterns.iter().any(|pattern| expr_uses_local(pattern, probe))
                        || body_uses_local(body, probe)
                })
                || default.as_ref().is_some_and(|body| body_uses_local(body, probe))
        }
        StmtKind::Include { path, .. } => expr_uses_local(path, probe),
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => body_uses_local(body, probe),
        StmtKind::Try { try_body, catches, finally_body } => {
            body_uses_local(try_body, probe)
                || catches.iter().any(|catch_clause| {
                    // The caught variable is only listed: a catch never binds it by reference.
                    if let Some(variable) = &catch_clause.variable {
                        probe.names(variable);
                    }
                    body_uses_local(&catch_clause.body, probe)
                })
                || finally_body.as_ref().is_some_and(|body| body_uses_local(body, probe))
        }

        // A nested function or class body has its own scope: the enclosing local is not visible
        // there unless it is captured, which `ExprKind::Closure` handles on the expression side.
        StmtKind::FunctionDecl { .. }
        | StmtKind::ClassDecl { .. }
        | StmtKind::TraitDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => false,
    }
}

/// Returns true when an expression uses the probed local.
fn expr_uses_local(expr: &Expr, probe: Probe<'_>) -> bool {
    match &expr.kind {
        ExprKind::Runtime(_) => true,
        ExprKind::Reference(inner) => probe.references(inner) || expr_uses_local(inner, probe),
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            (probe.callees.is_none() && expr_is_variable(target, probe.name))
                || expr_uses_local(target, probe)
                || expr_uses_local(value, probe)
                || result_target.as_ref().is_some_and(|target| expr_uses_local(target, probe))
                || body_uses_local(prelude, probe)
        }
        ExprKind::PreIncrement(target)
        | ExprKind::PostIncrement(target)
        | ExprKind::PreDecrement(target)
        | ExprKind::PostDecrement(target) => probe.stores(target),
        // A nested closure that takes the same name BY REFERENCE can store through it from
        // anywhere, including after this one returns.
        ExprKind::Closure { params, variadic_by_ref, body, captures, capture_refs, .. } => {
            if probe.seen.is_some() {
                captures.iter().for_each(|capture| { probe.names(capture); });
            }
            (probe.seeks_callable && (*variadic_by_ref || params.iter().any(|param| param.3)))
                || capture_refs.iter().any(|capture| capture == probe.name)
                || params
                    .iter()
                    .any(|(_, _, default, _)| default.as_ref().is_some_and(|default| expr_uses_local(default, probe)))
                || (probe.callees.is_none() && body_uses_local(body, probe))
        }

        // Calls: a bare `$name` argument binds to a by-reference parameter for some callees and
        // not others. A BUILTIN says which in its registry entry, so `substr($s, $i)` does not
        // count as writing `$s`; anything this walk cannot resolve does count.
        ExprKind::FunctionCall { name: callee, args } => {
            if probe.counts_unset && callee.as_str().trim_start_matches('\\').eq_ignore_ascii_case("unset")
                && args.iter().any(|arg| expr_is_variable(arg, probe.name))
            {
                return true;
            }
            call_args_uses_local(Callee::Function(callee.as_str()), args, probe)
        }
        ExprKind::ClosureCall { var, args } => {
            probe.names(var);
            call_args_uses_local(Callee::Value, args, probe)
        }
        ExprKind::StaticMethodCall { method, args, .. } => {
            call_args_uses_local(Callee::Member(Some(method)), args, probe)
        }
        ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => {
            call_args_uses_local(Callee::Member(Some("__construct")), args, probe)
        }
        ExprKind::ExprCall { callee, args } => {
            expr_uses_local(callee, probe) || call_args_uses_local(Callee::Value, args, probe)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_uses_local(name_expr, probe)
                || call_args_uses_local(Callee::Member(Some("__construct")), args, probe)
        }
        ExprKind::NewDynamicObject { class_name, args, .. } => {
            expr_uses_local(class_name, probe)
                || call_args_uses_local(Callee::Member(Some("__construct")), args, probe)
        }
        ExprKind::MethodCall { object, method, args }
        | ExprKind::NullsafeMethodCall { object, method, args } => {
            expr_uses_local(object, probe)
                || call_args_uses_local(Callee::Member(Some(method)), args, probe)
        }
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            expr_uses_local(object, probe)
                || expr_uses_local(method, probe)
                || call_args_uses_local(Callee::Member(None), args, probe)
        }

        // Pure recursion.
        ExprKind::BinaryOp { left, right, .. } => {
            expr_uses_local(left, probe) || expr_uses_local(right, probe)
        }
        ExprKind::InstanceOf { value, target } => {
            expr_uses_local(value, probe) || instance_of_target_uses_local(target, probe)
        }
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::Clone(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::BufferNew { len: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::YieldFrom(inner) => expr_uses_local(inner, probe),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe { value, callable: default }
        | ExprKind::ArrayAccess { array: value, index: default } => {
            expr_uses_local(value, probe) || expr_uses_local(default, probe)
        }
        ExprKind::ArrayLiteral(items) => items.iter().any(|item| expr_uses_local(item, probe)),
        ExprKind::ArrayLiteralAssoc(entries) => entries
            .iter()
            .any(|(key, value)| expr_uses_local(key, probe) || expr_uses_local(value, probe)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(|expr| expr_uses_local(expr, probe)),
        ExprKind::Match { subject, arms, default } => {
            expr_uses_local(subject, probe)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(|pattern| expr_uses_local(pattern, probe))
                        || expr_uses_local(value, probe)
                })
                || default.as_ref().is_some_and(|default| expr_uses_local(default, probe))
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            expr_uses_local(condition, probe)
                || expr_uses_local(then_expr, probe)
                || expr_uses_local(else_expr, probe)
        }
        ExprKind::NamedArg { value, .. } => expr_uses_local(value, probe),
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_uses_local(object, probe),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_uses_local(object, probe) || expr_uses_local(property, probe)
        }
        ExprKind::FirstClassCallable(target) => callable_target_uses_local(target, probe),
        ExprKind::Yield { key, value } => {
            key.as_ref().is_some_and(|key| expr_uses_local(key, probe))
                || value.as_ref().is_some_and(|value| expr_uses_local(value, probe))
        }
        ExprKind::IncludeValue { path, .. } => expr_uses_local(path, probe),

        // Leaves. A bare `Variable` READ is the case this whole gate exists to spare: it is only
        // recorded when positions are collected.
        ExprKind::Variable(name) => {
            probe.names(name);
            false
        }
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_)
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::This
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => false,
    }
}

/// Returns true when a call can store into the local `name` through its arguments.
///
/// A bare `$name` argument is a write only where the callee takes that parameter BY REFERENCE.
/// `callee` names a plain function whose builtin registry entry settles it per position; `None`
/// — a method, a closure, a dynamic target, or a user function the registry does not carry —
/// leaves it unsettled, and unsettled counts as a write.
///
/// Resolving this matters beyond precision. Counting every bare argument as a write widened
/// `$subject` in the synthetic `RegexIterator` body, whose closure only ever passes it to
/// `substr()`, and the `preg_replace_callback` lowering then refused the now-`Mixed` subject —
/// eleven SPL tests failing on a program that had been compiling.
fn call_args_uses_local(callee: Callee<'_>, args: &[Expr], probe: Probe<'_>) -> bool {
    let (ref_params, variadic) = match callee {
        Callee::Function(callee) => {
            match (crate::builtins::registry::lookup(callee), probe.callees) {
                (Some(def), _) => (Some(def.ref_params.as_slice()), def.variadic.is_some()),
                (None, Some(callees)) => callees.functions.get(callee).map_or((None, false), |sig| {
                    (Some(sig.ref_params.as_slice()), sig.variadic.is_some())
                }),
                (None, None) => (None, false),
            }
        }
        Callee::Member(_) | Callee::Value => (None, false),
    };
    let unresolved_binds = match (callee, probe.callees) {
        (_, None) => true,
        (Callee::Function(_), Some(_)) => false,
        (Callee::Member(method), Some(callees)) => callees.member_binds(method),
        (Callee::Value, Some(callees)) => callees.local_callable,
    };
    args.iter().enumerate().any(|(index, arg)| {
        if expr_uses_local(arg, probe) {
            return true;
        }
        let place = match &arg.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => arg,
        };
        let passes_bare_local = expr_is_variable(place, probe.name) || probe.references(place);
        if !passes_bare_local {
            return false;
        }
        match ref_params {
            // A named argument does not sit at its positional index, so its parameter is not
            // identified here; treat it the same way as an unresolved callee.
            Some(_) if matches!(&arg.kind, ExprKind::NamedArg { .. }) => true,
            // Every trailing argument of a reference collector binds to its one parameter.
            Some(flags) if variadic && probe.callees.is_some() && index >= flags.len() => {
                flags.last().copied().unwrap_or(false)
            }
            Some(flags) => flags.get(index).copied().unwrap_or(false),
            None => unresolved_binds,
        }
    })
}

/// Returns true when `expr` is exactly the bare local `name`.
fn expr_is_variable(expr: &Expr, name: &str) -> bool {
    matches!(&expr.kind, ExprKind::Variable(variable) if variable == name)
}

/// Returns true when an `instanceof` target can store into the local named `name`.
fn instance_of_target_uses_local(target: &InstanceOfTarget, probe: Probe<'_>) -> bool {
    match target {
        InstanceOfTarget::Name(_) => false,
        InstanceOfTarget::Generic(_) => false,
        InstanceOfTarget::Expr(expr) => expr_uses_local(expr, probe),
    }
}

/// Returns true when a first-class callable target can store into the local named `name`.
fn callable_target_uses_local(target: &CallableTarget, probe: Probe<'_>) -> bool {
    match target {
        CallableTarget::Function(name) => {
            probe.seeks_callable && probe.callees.is_some_and(|callees| {
                callees.functions.get(name.as_str()).is_some_and(|sig| sig.ref_params.contains(&true))
            })
        }
        CallableTarget::StaticMethod { method, .. } => {
            probe.seeks_callable
                && probe.callees.is_some_and(|callees| callees.member_binds(Some(method)))
        }
        CallableTarget::Method { object, method } => {
            expr_uses_local(object, probe)
                || (probe.seeks_callable
                    && probe.callees.is_some_and(|callees| callees.member_binds(Some(method))))
        }
    }
}
