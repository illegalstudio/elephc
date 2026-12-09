//! Purpose:
//! Names the scalar type of a body's plain locals and typed by-value parameters from the syntax,
//! so the by-reference-parameter pre-pass can tell that `$cursor = $j` or `$i = $i + $step`
//! stores an int and leaves a hot cursor raw.
//!
//! Called from:
//! - `Checker::collect_widened_ref_params` (`ref_param_widening`), once per body that has a
//!   by-reference parameter of a plain scalar type.
//!
//! Key details:
//! - A local's type is the join of ALL its stores in the body, and it is only believed when the
//!   name can change by no other route: never bound by reference (`=&`, `&$v`, a by-reference
//!   argument or an unknown callee, a by-reference capture), never a `foreach`, `list()`,
//!   `catch`, `global` or `static` target, never an array write, and the body has no `eval`,
//!   `extract`, `compact`, `include` or other construct that reaches locals by name. Any such
//!   name stays unknown, which makes the store that reads it unnamed, which widens.
//! - Stores that read other locals form a cycle (`$j = $j + 1`), so the types are an
//!   optimistic assumption (the stores that need no other local) that a bounded fixpoint then
//!   verifies against every store, dropping a name whose store disagrees.
//! - A by-value parameter is a local too: it is believed at its declared type only while the
//!   body keeps every store of it at that type.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};
use crate::parser::ast::visit::{walk_nodes, Node};
use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind, TypeExpr};
use crate::types::PhpType;

use super::ref_param_widening::StoreCtx;
use super::Checker;

/// Names that reach a body's locals by NAME, which no syntactic proof survives.
const SCOPE_REACHING_CALLS: &[&str] = &[
    "eval",
    "extract",
    "compact",
    "get_defined_vars",
    "parse_str",
    "func_get_args",
    "func_get_arg",
];

/// Rounds of the verification fixpoint. A name only ever leaves the assumption, so the loop
/// ends on its own; the bound keeps a pathological body cheap.
const MAX_ROUNDS: usize = 8;

impl Checker {
    /// Returns the type of every local and typed by-value parameter of `body` that the syntax
    /// proves, keyed by name.
    pub(super) fn infer_scalar_locals(
        &self,
        params: &[(String, Option<TypeExpr>, bool)],
        body: &[Stmt],
        class: Option<&str>,
    ) -> ScalarLocals {
        let mut scan = Scan::default();
        scan.run(self, body);
        if scan.poisoned {
            return ScalarLocals {
                types: HashMap::default(),
                unreliable: params
                    .iter()
                    .filter(|(_, _, by_ref)| !*by_ref)
                    .map(|(name, _, _)| name.clone())
                    .collect(),
            };
        }
        let maybe_unassigned = maybe_unassigned_reads(body);
        let param_names: HashSet<&str> = params.iter().map(|(name, _, _)| name.as_str()).collect();
        let mut types: HashMap<String, PhpType> = HashMap::default();
        for (name, type_expr, by_ref) in params {
            if *by_ref || scan.tainted.contains(name) {
                continue;
            }
            let Some(type_expr) = type_expr else {
                continue;
            };
            if let Ok(declared) = self.resolve_type_expr(type_expr, crate::span::Span::dummy()) {
                if matches!(
                    declared,
                    PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str
                ) {
                    types.insert(name.clone(), declared);
                }
            }
        }
        // The optimistic seed of a local: the one type its stores agree on when each is read
        // without help from another local.
        // A store that reads a local not seeded yet is skipped, and the next round retries it;
        // the verification below checks EVERY store against the final types.
        let no_unreliable: HashSet<String> = HashSet::default();
        for _ in 0..MAX_ROUNDS {
            let mut grew = false;
            let ctx = StoreCtx { params, class, locals: &types, unreliable: &no_unreliable };
            let mut seeded: Vec<(String, PhpType)> = Vec::new();
            for (name, values) in &scan.stores {
                if scan.tainted.contains(*name)
                    || param_names.contains(name)
                    || maybe_unassigned.contains(*name)
                    || types.contains_key(*name)
                {
                    continue;
                }
                let mut seed: Option<PhpType> = None;
                let mut conflict = false;
                for value in values {
                    match self.stored_value_type(value, &ctx) {
                        Some(ty) if seed.as_ref().is_none_or(|known| *known == ty) => {
                            seed = Some(ty)
                        }
                        Some(_) => conflict = true,
                        None => {}
                    }
                }
                if let (Some(seed), false) = (seed, conflict) {
                    if matches!(
                        seed,
                        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str
                    ) {
                        seeded.push(((*name).to_string(), seed));
                    }
                }
            }
            for (name, ty) in seeded {
                types.insert(name, ty);
                grew = true;
            }
            if !grew {
                break;
            }
        }
        // `$s++` on a string changes its type, and `$n++` on a bool or a string-int does too.
        for name in &scan.incremented {
            if !matches!(types.get(name), Some(PhpType::Int | PhpType::Float)) {
                types.remove(name);
            }
        }
        for _ in 0..MAX_ROUNDS {
            let ctx = StoreCtx { params, class, locals: &types, unreliable: &no_unreliable };
            let mut dropped: Vec<String> = Vec::new();
            for (name, ty) in &types {
                let agrees = scan.stores.get(name.as_str()).is_none_or(|values| {
                    values.iter().all(|value| {
                        self.stored_value_type(value, &ctx).as_ref() == Some(ty)
                    })
                });
                if !agrees {
                    dropped.push(name.clone());
                }
            }
            if dropped.is_empty() {
                break;
            }
            for name in dropped {
                types.remove(&name);
            }
        }
        // A by-value parameter the body writes or hands away is no longer its declared type.
        let unreliable = params
            .iter()
            .filter(|(name, _, by_ref)| {
                !*by_ref
                    && !types.contains_key(name)
                    && (scan.tainted.contains(name)
                        || scan.incremented.contains(name)
                        || scan.stores.contains_key(name.as_str()))
            })
            .map(|(name, _, _)| name.clone())
            .collect();
        ScalarLocals { types, unreliable }
    }
}

/// What [`Checker::infer_scalar_locals`] proves about a body's locals.
pub(super) struct ScalarLocals {
    /// The scalar type of each local and by-value parameter the syntax pins down.
    pub(super) types: HashMap<String, PhpType>,
    /// By-value parameters whose declared type no longer describes them in this body.
    pub(super) unreliable: HashSet<String>,
}

/// The names that may be READ before they hold a value (`null` plus a warning in php) on some
/// path through `body`. A name is safe when every read of it follows a statement-level store on
/// every path: the analysis is a plain forward walk, so a loop or `try` body only contributes
/// to itself, and an `if`/`else` contributes the stores both sides make.
fn maybe_unassigned_reads(body: &[Stmt]) -> HashSet<String> {
    let mut bad: HashSet<String> = HashSet::default();
    let mut assigned: HashSet<String> = HashSet::default();
    assigned_block(body, &mut assigned, &mut bad);
    bad
}

/// Marks every variable `node` reads (and every closure capture) that `assigned` lacks.
fn check_reads(stmts: &[Stmt], assigned: &HashSet<String>, bad: &mut HashSet<String>) {
    walk_nodes(stmts, &mut |node| {
        if let Node::Expr(expr) = node {
            check_expr_node(expr, assigned, bad);
        }
    });
}

fn check_expr_node(expr: &Expr, assigned: &HashSet<String>, bad: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::Variable(name)
        | ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => {
            if !assigned.contains(name) {
                bad.insert(name.clone());
            }
        }
        ExprKind::Closure { captures, capture_refs, .. } => {
            for name in captures.iter().chain(capture_refs) {
                if !assigned.contains(name) {
                    bad.insert(name.clone());
                }
            }
        }
        _ => {}
    }
}

fn check_expr(expr: &Expr, assigned: &HashSet<String>, bad: &mut HashSet<String>) {
    crate::parser::ast::visit::walk_expr_nodes(expr, &mut |node| {
        if let Node::Expr(inner) = node {
            check_expr_node(inner, assigned, bad);
        }
    });
}

/// Walks `stmts` in order growing `assigned`; returns whether the block always diverges
/// (`return`, `throw`, `break`, `continue`), after which nothing in it runs.
fn assigned_block(
    stmts: &[Stmt],
    assigned: &mut HashSet<String>,
    bad: &mut HashSet<String>,
) -> bool {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::Assign { name, value } => {
                check_expr(value, assigned, bad);
                assigned.insert(name.clone());
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    check_expr(value, assigned, bad);
                }
                return true;
            }
            StmtKind::Throw(value) => {
                check_expr(value, assigned, bad);
                return true;
            }
            StmtKind::Break(_) | StmtKind::Continue(_) => return true,
            StmtKind::Synthetic(inner) => {
                if assigned_block(inner, assigned, bad) {
                    return true;
                }
            }
            StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
                check_expr(condition, assigned, bad);
                let mut finals: Vec<HashSet<String>> = Vec::new();
                let mut run = |body: &[Stmt], bad: &mut HashSet<String>| {
                    let mut inner = assigned.clone();
                    if !assigned_block(body, &mut inner, bad) {
                        finals.push(inner);
                    }
                };
                run(then_body, bad);
                for (cond, body) in elseif_clauses {
                    check_expr(cond, assigned, bad);
                    run(body, bad);
                }
                if let Some(body) = else_body {
                    run(body, bad);
                    match finals.split_first() {
                        None => return true,
                        Some((first, rest)) => {
                            for name in first {
                                if rest.iter().all(|set| set.contains(name)) {
                                    assigned.insert(name.clone());
                                }
                            }
                        }
                    }
                }
            }
            StmtKind::While { condition, body } => {
                check_expr(condition, assigned, bad);
                assigned_block(body, &mut assigned.clone(), bad);
            }
            StmtKind::DoWhile { body, condition } => {
                assigned_block(body, &mut assigned.clone(), bad);
                check_expr(condition, assigned, bad);
            }
            StmtKind::For { init, condition, update, body } => {
                if let Some(init) = init {
                    assigned_block(std::slice::from_ref(init), assigned, bad);
                }
                if let Some(condition) = condition {
                    check_expr(condition, assigned, bad);
                }
                assigned_block(body, &mut assigned.clone(), bad);
                if let Some(update) = update {
                    check_reads(std::slice::from_ref(update), assigned, bad);
                }
            }
            StmtKind::Foreach { array, body, .. } => {
                check_expr(array, assigned, bad);
                assigned_block(body, &mut assigned.clone(), bad);
            }
            StmtKind::Switch { subject, cases, default } => {
                check_expr(subject, assigned, bad);
                for (labels, body) in cases {
                    for label in labels {
                        check_expr(label, assigned, bad);
                    }
                    assigned_block(body, &mut assigned.clone(), bad);
                }
                if let Some(body) = default {
                    assigned_block(body, &mut assigned.clone(), bad);
                }
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                assigned_block(try_body, &mut assigned.clone(), bad);
                for clause in catches {
                    assigned_block(&clause.body, &mut assigned.clone(), bad);
                }
                if let Some(body) = finally_body {
                    assigned_block(body, &mut assigned.clone(), bad);
                }
            }
            _ => check_reads(std::slice::from_ref(stmt), assigned, bad),
        }
    }
    false
}

/// What one walk over a body found.
#[derive(Default)]
struct Scan<'a> {
    /// Every statement- and expression-form assignment `$name = <expr>`.
    stores: HashMap<&'a str, Vec<&'a Expr>>,
    /// Names that can change by a route other than those stores.
    tainted: HashSet<String>,
    /// Names written by `++` / `--`.
    incremented: HashSet<String>,
    /// The body reaches locals by name (`eval`, `extract`, `include`, ...).
    poisoned: bool,
}

impl<'a> Scan<'a> {
    fn run(&mut self, checker: &Checker, body: &'a [Stmt]) {
        walk_nodes(body, &mut |node| match node {
            Node::Stmt(stmt) => self.stmt(stmt),
            Node::Expr(expr) => self.expr(checker, expr),
        });
    }

    fn taint_root(&mut self, expr: &Expr) {
        let mut current = expr;
        loop {
            match &current.kind {
                ExprKind::Variable(name) => {
                    self.tainted.insert(name.clone());
                    return;
                }
                ExprKind::ArrayAccess { array, .. } => current = array,
                ExprKind::PropertyAccess { object, .. } => current = object,
                ExprKind::NamedArg { value, .. } => current = value,
                ExprKind::Spread(inner)
                | ExprKind::Reference(inner)
                | ExprKind::ArrayReference(inner) => current = inner,
                _ => return,
            }
        }
    }

    fn stmt(&mut self, stmt: &'a Stmt) {
        match &stmt.kind {
            StmtKind::Assign { name, value } => self.stores.entry(name.as_str()).or_default().push(value),
            StmtKind::TypedAssign { name, .. }
            | StmtKind::ArrayAssign { array: name, .. }
            | StmtKind::ArrayPush { array: name, .. }
            | StmtKind::StaticVar { name, .. } => {
                self.tainted.insert(name.clone());
            }
            StmtKind::RefAssign { target, source } => {
                self.tainted.insert(target.clone());
                self.taint_root(source);
            }
            StmtKind::NestedArrayAssign { target, .. } => self.taint_root(target),
            StmtKind::Foreach { key_var, value_var, .. } => {
                self.tainted.insert(value_var.clone());
                if let Some(key) = key_var {
                    self.tainted.insert(key.clone());
                }
            }
            StmtKind::Try { catches, .. } => {
                for clause in catches {
                    if let Some(variable) = &clause.variable {
                        self.tainted.insert(variable.clone());
                    }
                }
            }
            StmtKind::ListUnpack { vars, .. } | StmtKind::Global { vars } => {
                self.tainted.extend(vars.iter().cloned());
            }
            StmtKind::Include { .. }
            | StmtKind::Goto(_)
            | StmtKind::GotoLabel(_)
            | StmtKind::PropertyRefAssign { .. }
            | StmtKind::StaticPropertyElementRefAssign { .. } => self.poisoned = true,
            _ => {}
        }
    }

    fn expr(&mut self, checker: &Checker, expr: &'a Expr) {
        match &expr.kind {
            ExprKind::Assignment { target, value, .. } => match &target.kind {
                ExprKind::Variable(name) => {
                    self.stores.entry(name.as_str()).or_default().push(value);
                }
                _ => self.taint_root(target),
            },
            ExprKind::PreIncrement(name)
            | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name)
            | ExprKind::PostDecrement(name) => {
                self.incremented.insert(name.clone());
            }
            ExprKind::Closure { capture_refs, .. } => {
                self.tainted.extend(capture_refs.iter().cloned());
            }
            ExprKind::Reference(inner) | ExprKind::ArrayReference(inner) => self.taint_root(inner),
            ExprKind::Runtime(_) | ExprKind::IncludeValue { .. } => self.poisoned = true,
            ExprKind::ArrayLiteralMixed(entries) => {
                for entry in entries {
                    if let crate::parser::ast::ArrayEntry::Reference(place)
                    | crate::parser::ast::ArrayEntry::KeyReference(_, place) = entry
                    {
                        self.taint_root(place);
                    }
                }
            }
            ExprKind::FunctionCall { name, args } => self.function_call(checker, name.as_str(), args),
            ExprKind::ClosureCall { args, .. }
            | ExprKind::ExprCall { args, .. }
            | ExprKind::NewObject { args, .. }
            | ExprKind::NewGeneric { args, .. }
            | ExprKind::NewDynamic { args, .. }
            | ExprKind::NewDynamicObject { args, .. }
            | ExprKind::NewScopedObject { args, .. }
            | ExprKind::MethodCall { args, .. }
            | ExprKind::NullsafeMethodCall { args, .. }
            | ExprKind::NullsafeDynamicMethodCall { args, .. }
            | ExprKind::StaticMethodCall { args, .. } => {
                for arg in args {
                    self.taint_root(arg);
                }
            }
            _ => {}
        }
    }

    /// A call hands a local over by reference when the callee's parameter is, and no syntax says
    /// that for a callee this pass cannot resolve, so every variable it passes is then tainted.
    fn function_call(&mut self, checker: &Checker, name: &str, args: &'a [Expr]) {
        let last = name.rsplit('\\').next().unwrap_or(name).to_ascii_lowercase();
        if SCOPE_REACHING_CALLS.contains(&last.as_str()) {
            self.poisoned = true;
            return;
        }
        let key = crate::names::php_symbol_key(name.trim_start_matches('\\'));
        let canonical = checker
            .canonical_function_name_folded(name)
            .unwrap_or_else(|| name.to_string());
        let by_ref: Option<Vec<bool>> = if let Some(decl) = checker.fn_decls.get(&canonical) {
            Some(decl.ref_params.clone())
        } else {
            crate::types::builtin_call_sig(&key).map(|sig| sig.ref_params.clone())
        };
        let positional = !args
            .iter()
            .any(|arg| matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)));
        for (index, arg) in args.iter().enumerate() {
            let by_reference = match (&by_ref, positional) {
                (Some(flags), true) => flags.get(index).copied().unwrap_or(index >= flags.len()),
                _ => true,
            };
            if by_reference {
                self.taint_root(arg);
            }
        }
    }
}
