//! Purpose:
//! Recognizes integer arithmetic values: an `int`, or a value that can only be an `int` or the
//! float PHP's integer overflow promotes an add, subtract, multiply or negation to. A declared
//! `array<int>` local appends such a value as its `int` element and refuses every float with a
//! `TypeError`, as eval does, instead of widening.
//!
//! Called from:
//! - `Checker::with_local_storage_context` and the top-level driver, which find a body's
//!   integer-valued locals before its statements are checked (`find`).
//! - Declared array append checking (`Checker::appended_value_is_integer_arithmetic`), and
//!   `stabilize_loop_storage`, which hands the loop-storage fixed point the appends it must not
//!   widen (`loop_integer_appends`).
//! - Typed and plain local assignment checking, which records an arithmetic store into a
//!   declared `int` local as a runtime `TypeError` site (`record_typed_int_local_store`).
//!
//! Key details:
//! - The local set is flow-insensitive: a local qualifies only when EVERY store in the body
//!   yields integer arithmetic.
//! - Values are judged on their shape alone, without inference or flow facts. Leaves are int
//!   literals, `(int)` casts, integer-only operators, qualifying locals, `int` parameters and
//!   captures, and calls whose declared return type is `int`; any other leaf disqualifies.
//! - An append and a local store share that one test. The loop-storage fixed point, which runs
//!   before a loop body is checked, and the body check therefore pick the same appends, wherever
//!   the locals they read are assigned (a statement, a condition, an operand).
//! - A read of a qualifying local holds an int, an overflowed float, or `null` before its first
//!   store. The append boundary is strict and refuses the float and the `null` with the
//!   `TypeError` eval raises, so the test needs no binding facts.
//! - A by-value `foreach` binding counts as an `int` store only when its source is an `int`
//!   array parameter the body never writes.
//! - A local declared with any type but `int` (`float $f = $k + 1`) holds the converted value,
//!   so it never qualifies, and neither does an assignment to it. That set is syntactic too
//!   (`converting_typed_locals`), since a declaration is only checked when the body reaches it.
//! - Any other write shape disqualifies the local: a reference taken to it or from it, `list()`,
//!   any other `foreach` binding, a `catch` binding, `unset`, `global`/`static`, a container write, or a call
//!   that may write it by reference (an assignment inside the call's arguments counts as one). A call whose writes are unknown (a callable value, `eval`,
//!   `extract`) or a runtime `include` disqualifies every local of the body. A top-level program
//!   global, which lives in a boxed cell other code can replace, never qualifies as a read.
//! - A checked `int|float` alone does not qualify: a declaration or a branch join of a real
//!   float produces it too, and the append would refuse a float PHP stores.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{BinOp, CastType, Expr, ExprKind, Stmt, StmtKind, TypeExpr};
use crate::types::PhpType;

use super::loop_storage::{collect_value_assignment_stmt, AssignedValue, LoopWrites};
use super::Checker;

impl Checker {
    /// Returns whether an appended value is integer arithmetic: its shape can only yield an
    /// `int`, the float an overflowing add, subtract, multiply or negation promoted it to, or
    /// `null` from a read before the local's first store.
    ///
    /// The test reads no flow facts, so the loop-storage fixed point and the body check give the
    /// same answer for the same append (`loop_integer_appends`).
    pub(crate) fn appended_value_is_integer_arithmetic(&self, value: &Expr) -> bool {
        store_is_integer_arithmetic(self, value, &|name| {
            self.integer_valued_locals.contains(name) && !self.local_storage_is_boxed_volatile(name)
        })
    }

    /// Records which operands of a bitwise or shift operator are proven integer arithmetic, for EIR lowering,
    /// and returns whether either one is: the result is then an `int` whatever the other holds.
    pub(super) fn observe_integer_operands(&mut self, left: &Expr, right: &Expr) -> bool {
        let mut any = false;
        for operand in [left, right] {
            let integer = self.appended_value_is_integer_arithmetic(operand);
            any |= integer;
            if operand.span.identifies_a_node() {
                self.integer_operand_observations.entry(operand.span)
                    .and_modify(|previous| *previous &= integer)
                    .or_insert(integer);
            }
        }
        any
    }

    /// Records add/sub/mul arithmetic stored into a declared `int` local as a runtime check.
    ///
    /// EIR lowering narrows such a value (`Op::TypedLocalCheckedToInt`) like an `int`
    /// parameter: in coercive mode a promoted float inside `[-2^63, 2^63)` is stored and any
    /// other throws `Typed local $name expects int`, as eval does; under
    /// `declare(strict_types=1)` every promoted float throws. The value's span joins
    /// `scalar_guard_arg_sites`, which the AST optimizer and the exception summaries consult, so
    /// no pass hoists the store out of a `try` or drops a `catch` it can reach. Recording a
    /// value lowering ends up not narrowing only keeps a store the optimizer could have moved.
    pub(super) fn record_typed_int_local_store(&mut self, declared: Option<&PhpType>, value: &Expr) {
        // A dummy span names no node, and the set is consulted by span everywhere.
        if declared == Some(&PhpType::Int)
            && value.span.identifies_a_node()
            && stores_checked_arithmetic(value)
        {
            self.record_scalar_guard_arg_site(value.span);
        }
    }

    /// Returns whether `name` is a declared `array<int>` local still holding `array<int>`.
    pub(crate) fn is_declared_int_array_local(&self, name: &str, current: &PhpType) -> bool {
        let is_int_array =
            |ty: &PhpType| matches!(ty, PhpType::Array(element) if **element == PhpType::Int);
        self.typed_local_names.get(name).is_some_and(is_int_array) && is_int_array(current)
    }
}

/// Recognizes a stored value EIR lowering may hand to a typed `int` local's strict narrowing:
/// add, subtract or multiply, whose overflow promotes to float.
fn stores_checked_arithmetic(value: &Expr) -> bool {
    match &value.kind {
        ExprKind::BinaryOp { op: BinOp::Add | BinOp::Sub | BinOp::Mul, .. } => true,
        ExprKind::ErrorSuppress(inner) => stores_checked_arithmetic(inner),
        _ => false,
    }
}

/// Finds the locals of one body whose every store yields integer arithmetic.
///
/// `Checker::converting_typed_locals` must already hold this body's set
/// (`converting_typed_locals`): a local declared as another type than `int` never qualifies.
/// `incoming` holds the bindings the body's frame starts with (parameters and by-value
/// captures) with their types; `ref_params` are the parameters bound by reference.
pub(super) fn find(
    checker: &Checker,
    body: &[Stmt],
    incoming: &HashMap<String, PhpType>,
    ref_params: &HashSet<String>,
) -> HashSet<String> {
    let mut writes = LoopWrites::default();
    for stmt in body {
        collect_value_assignment_stmt(stmt, &mut writes);
    }
    if writes.unbind_all || writes.runtime_include {
        return HashSet::new();
    }
    let mut excluded: HashSet<&str> = writes.references.iter().copied()
        .chain(writes.taken_references.iter().copied())
        .chain(writes.containers.iter().copied())
        .chain(writes.unbound.iter().copied())
        .chain(writes.shared_bindings.iter().copied())
        .chain(ref_params.iter().map(String::as_str))
        .collect();
    let mut call_writes = HashSet::new();
    for call in &writes.calls {
        match checker.boolean_operand_local_writes(call) {
            Some(written) => call_writes.extend(written),
            None => return HashSet::new(),
        }
    }
    excluded.extend(call_writes.iter().map(String::as_str));

    // A `foreach` value bound from an `int` array parameter the body never writes is an `int`.
    let written: HashSet<&str> = excluded.iter().copied()
        .chain(writes.values.iter().map(|(name, _)| *name))
        .collect();
    let mut int_foreach_values = HashMap::new();
    count_int_foreach_values(body, incoming, &written, &mut int_foreach_values);
    let mut opaque_bindings: HashMap<&str, usize> = HashMap::new();
    let mut stores: HashMap<&str, Vec<&Expr>> = HashMap::new();
    for (name, value) in &writes.values {
        match value {
            AssignedValue::Expr(expr) => stores.entry(name).or_default().push(expr),
            AssignedValue::Increment(_) => {
                stores.entry(name).or_default();
            }
            AssignedValue::Known(ty) if *ty == PhpType::Int => {
                stores.entry(name).or_default();
            }
            AssignedValue::Opaque => {
                *opaque_bindings.entry(name).or_default() += 1;
                stores.entry(name).or_default();
            }
            AssignedValue::Known(_) => {
                excluded.insert(name);
            }
        }
    }
    // Every opaque binding of the name (a `list()` target, a reference, a `foreach` key or
    // value) must be one of those `foreach` values.
    for (name, count) in opaque_bindings {
        if int_foreach_values.get(name) != Some(&count) {
            excluded.insert(name);
        }
    }
    // A frame binding starts with its incoming value, which must be an `int` too: an `int|float`
    // parameter or capture may hold a real float.
    for (name, ty) in incoming {
        if *ty == PhpType::Int {
            stores.entry(name.as_str()).or_default();
        } else {
            excluded.insert(name.as_str());
        }
    }
    let mut locals: HashSet<&str> = stores.keys().copied()
        .filter(|name| !excluded.contains(name) && *name != "this"
            && !checker.converting_typed_locals.contains(*name)
            && !crate::superglobals::is_superglobal(name))
        .collect();
    loop {
        let before = locals.len();
        let current = locals.clone();
        locals.retain(|name| {
            stores[name].iter().all(|value| {
                store_is_integer_arithmetic(checker, value, &|local| current.contains(local))
            })
        });
        if locals.len() == before {
            break;
        }
    }
    locals.into_iter().map(str::to_string).collect()
}

/// Counts, per local, the by-value `foreach` bindings whose source is an `int` array parameter.
///
/// `written` holds every local the body writes, binds by reference or may unbind; a parameter
/// in it may no longer hold its declared array when the loop runs.
fn count_int_foreach_values<'a>(
    body: &'a [Stmt],
    incoming: &HashMap<String, PhpType>,
    written: &HashSet<&str>,
    counts: &mut HashMap<&'a str, usize>,
) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Foreach { array, value_var, value_by_ref, body, .. } => {
                let int_source = !*value_by_ref && matches!(&array.kind,
                    ExprKind::Variable(source) if !written.contains(source.as_str())
                        && incoming.get(source).is_some_and(holds_int_elements));
                if int_source {
                    *counts.entry(value_var.as_str()).or_default() += 1;
                }
                count_int_foreach_values(body, incoming, written, counts);
            }
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                count_int_foreach_values(then_body, incoming, written, counts);
                for (_, clause) in elseif_clauses {
                    count_int_foreach_values(clause, incoming, written, counts);
                }
                if let Some(else_body) = else_body {
                    count_int_foreach_values(else_body, incoming, written, counts);
                }
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                count_int_foreach_values(then_body, incoming, written, counts);
                if let Some(else_body) = else_body {
                    count_int_foreach_values(else_body, incoming, written, counts);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body) => count_int_foreach_values(body, incoming, written, counts),
            StmtKind::Switch { cases, default, .. } => {
                for (_, case) in cases {
                    count_int_foreach_values(case, incoming, written, counts);
                }
                if let Some(default) = default {
                    count_int_foreach_values(default, incoming, written, counts);
                }
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                count_int_foreach_values(try_body, incoming, written, counts);
                for catch in catches {
                    count_int_foreach_values(&catch.body, incoming, written, counts);
                }
                if let Some(finally_body) = finally_body {
                    count_int_foreach_values(finally_body, incoming, written, counts);
                }
            }
            _ => {}
        }
    }
}

/// Returns whether an array type stores `int` elements.
fn holds_int_elements(ty: &PhpType) -> bool {
    match ty {
        PhpType::Array(element) => **element == PhpType::Int,
        PhpType::AssocArray { value, .. } => **value == PhpType::Int,
        _ => false,
    }
}

/// Returns whether a stored value is integer arithmetic when every local `is_local` accepts is.
fn store_is_integer_arithmetic(checker: &Checker, value: &Expr, is_local: &dyn Fn(&str) -> bool) -> bool {
    match &value.kind {
        ExprKind::IntLiteral(_) => true,
        ExprKind::Variable(name)
        | ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => is_local(name),
        ExprKind::Cast { target: CastType::Int, .. } => true,
        ExprKind::BinaryOp { left, op, right } => match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Mod | BinOp::BitAnd | BinOp::BitOr
            | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight => {
                store_is_integer_arithmetic(checker, left, is_local)
                    && store_is_integer_arithmetic(checker, right, is_local)
            }
            BinOp::Spaceship => true,
            _ => false,
        },
        ExprKind::Negate(inner) | ExprKind::BitNot(inner) | ExprKind::ErrorSuppress(inner) => {
            store_is_integer_arithmetic(checker, inner, is_local)
        }
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            store_is_integer_arithmetic(checker, then_expr, is_local)
                && store_is_integer_arithmetic(checker, else_expr, is_local)
        }
        ExprKind::FunctionCall { name, .. } => call_declares_int_return(checker, name.as_str()),
        // A chained assignment (`$i = $j = $k + 1`) yields the value it stores, unless its
        // target is a local declared as another type, which converts that value.
        ExprKind::Assignment { target, value, .. } => {
            matches!(&target.kind, ExprKind::Variable(name)
                if !checker.converting_typed_locals.contains(name))
                && store_is_integer_arithmetic(checker, value, is_local)
        }
        _ => false,
    }
}

/// Returns whether a direct call's callee declares an `int` return type.
///
/// A user function counts only with a declared `int` return, which its return boundary
/// enforces, and only when one variant of it exists. A builtin counts when its shared contract
/// declares `int`.
fn call_declares_int_return(checker: &Checker, name: &str) -> bool {
    let name = name.trim_start_matches('\\');
    if let Some(canonical) = checker.canonical_function_name_folded(name) {
        if let Some(sig) = checker.functions.get(&canonical) {
            let single_variant = checker.function_variant_groups.get(canonical.as_str())
                .is_none_or(|variants| variants.len() == 1);
            return sig.declared_return && sig.return_type == PhpType::Int
                && !sig.by_ref_return && !sig.is_generator && single_variant;
        }
    }
    crate::builtins::registry::lookup(&php_symbol_key(name))
        .is_some_and(|builtin| builtin.return_type == PhpType::Int && !builtin.by_ref_return)
}

/// Finds the appends of a loop body, and of a `for` loop's `update`, that the body check will
/// convert to a declared `array<int>`.
///
/// The loop-storage fixed point runs before the body is checked; it keeps the declared storage
/// for exactly these appends instead of widening it. The body check converts an append into a
/// declared `array<int>` with the same test (`Checker::appended_value_is_integer_arithmetic`),
/// which depends on no flow fact, so the loop contract and the body agree. Every other append
/// keeps the fixed point's ordinary inference, whose widening the body check then follows.
pub(super) fn loop_integer_appends(
    checker: &Checker,
    body: &[Stmt],
    update: Option<&Stmt>,
    entry: &crate::types::TypeEnv,
) -> HashSet<*const Expr> {
    let declared: HashSet<&str> = checker.typed_local_names.iter()
        .filter(|(name, _)| entry.get(name.as_str())
            .is_some_and(|current| checker.is_declared_int_array_local(name, current)))
        .map(|(name, _)| name.as_str())
        .collect();
    let mut appends = HashSet::new();
    if declared.is_empty() {
        return appends;
    }
    collect_integer_appends(checker, &declared, body, &mut appends);
    if let Some(update) = update {
        collect_integer_appends(checker, &declared, std::slice::from_ref(update), &mut appends);
    }
    appends
}

/// Adds the integer arithmetic appends to a `declared` `array<int>` local found in `body` and
/// in every statement nested in it.
fn collect_integer_appends(
    checker: &Checker,
    declared: &HashSet<&str>,
    body: &[Stmt],
    out: &mut HashSet<*const Expr>,
) {
    visit_nested_stmts(body, &mut |stmt| {
        if let StmtKind::ArrayPush { array, value } = &stmt.kind {
            // The body check converts only an append whose contract lowering can find.
            if stmt.span.identifies_a_node() && declared.contains(array.as_str())
                && checker.appended_value_is_integer_arithmetic(value)
            {
                out.insert(value as *const Expr);
            }
        }
    });
}

/// Finds the locals of one body declared with a type other than exactly `int`
/// (`float $f = ...`, `?int $n = ...`): every store into one converts its value, so neither the
/// local nor an assignment to it yields integer arithmetic.
///
/// The set is syntactic, like the rest of this module's facts: `Checker::typed_local_names`
/// only learns a declaration once the body check reaches it, which the loop-storage fixed
/// point may run before.
pub(super) fn converting_typed_locals(body: &[Stmt]) -> HashSet<String> {
    let mut names = HashSet::new();
    visit_nested_stmts(body, &mut |stmt| {
        if let StmtKind::TypedAssign { type_expr, name, .. } = &stmt.kind {
            if *type_expr != TypeExpr::Int {
                names.insert(name.clone());
            }
        }
    });
    names
}

/// Calls `visit` on every statement of `body` and on every statement nested in it, `for`
/// headers included. Function, class and closure bodies are not entered: they are checked as
/// bodies of their own.
fn visit_nested_stmts<'a>(body: &'a [Stmt], visit: &mut dyn FnMut(&'a Stmt)) {
    for stmt in body {
        visit(stmt);
        match &stmt.kind {
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                visit_nested_stmts(then_body, visit);
                for (_, clause) in elseif_clauses {
                    visit_nested_stmts(clause, visit);
                }
                if let Some(else_body) = else_body {
                    visit_nested_stmts(else_body, visit);
                }
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                visit_nested_stmts(then_body, visit);
                if let Some(else_body) = else_body {
                    visit_nested_stmts(else_body, visit);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::Foreach { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body) => visit_nested_stmts(body, visit),
            StmtKind::For { init, body, update, .. } => {
                for header in init.iter().chain(update.iter()) {
                    visit_nested_stmts(std::slice::from_ref(header.as_ref()), visit);
                }
                visit_nested_stmts(body, visit);
            }
            StmtKind::Switch { cases, default, .. } => {
                for (_, case) in cases {
                    visit_nested_stmts(case, visit);
                }
                if let Some(default) = default {
                    visit_nested_stmts(default, visit);
                }
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                visit_nested_stmts(try_body, visit);
                for catch in catches {
                    visit_nested_stmts(&catch.body, visit);
                }
                if let Some(finally_body) = finally_body {
                    visit_nested_stmts(finally_body, visit);
                }
            }
            _ => {}
        }
    }
}
