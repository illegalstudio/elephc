//! Purpose:
//! Recognizes integer arithmetic values: an `int`, or a value that can only be an `int` or the
//! float PHP's integer overflow promotes an add, subtract, multiply or negation to. A declared
//! `array<int>` local appends such a value as its `int` element and refuses an overflowed float
//! with a `TypeError`, as eval and a declared `int` property do, instead of widening.
//!
//! Called from:
//! - `Checker::with_local_storage_context`, which finds a body's integer-valued locals before
//!   its statements are checked.
//! - Binary and negation inference, which record integer arithmetic results by span.
//! - Declared array append checking, and `stabilize_loop_storage`, which hands the loop-storage
//!   fixed point the appends it must not widen (`loop_integer_appends`).
//! - Typed and plain local assignment checking, which records an arithmetic store into a
//!   declared `int` local as a runtime `TypeError` site (`record_typed_int_local_store`).
//!
//! Key details:
//! - The local set is flow-insensitive: a local qualifies only when EVERY store in the body
//!   yields integer arithmetic, so the loop-storage fixed point, which runs before a loop body
//!   is checked, reaches the same answer as the statement check at every read.
//! - Store values are judged without inference. Leaves are int literals, `(int)` casts,
//!   integer-only operators, qualifying locals, `int` parameters and captures, and calls whose
//!   declared return type is `int`; any other leaf disqualifies the store.
//! - A by-value `foreach` binding counts as an `int` store only when its source is an `int`
//!   array parameter the body never writes.
//! - Any other write shape disqualifies the local: a reference taken to it or from it, `list()`,
//!   any other `foreach` binding, a `catch` binding, `unset`, `global`/`static`, a container write, or a call
//!   that may write it by reference. A call whose writes are unknown (a callable value, `eval`,
//!   `extract`) or a runtime `include` disqualifies every local of the body.
//! - A read qualifies only once the local is definitely bound and its cell is not a boxed,
//!   volatile one (a global or a by-reference capture), since an unbound read is `null`.
//! - The fixed point's append test is a subset of the body check's: when it keeps a declared
//!   `array<int>` for an append, the body check converts that append, so the loop contract and
//!   the body agree. An append it cannot judge keeps its ordinary, widening inference.
//! - A checked `int|float` alone does not qualify: a declaration or a branch join of a real
//!   float produces it too, and converting `1.5` to `1` would change the stored value.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{BinOp, CastType, Expr, ExprKind, Stmt, StmtKind};
use crate::types::PhpType;

use super::loop_storage::{collect_value_assignment_stmt, AssignedValue, LoopWrites};
use super::Checker;

impl Checker {
    /// Returns whether a checked value is integer arithmetic.
    ///
    /// `ty` is the value's checked type. An `int` qualifies. A `mixed` or `int|float` value
    /// qualifies only when its shape proves it: an add, subtract, multiply or negation whose
    /// operands all qualified when it was inferred, or a read or increment of an integer-valued
    /// local. The type alone is not enough: `int|float` is also what a declaration or a branch
    /// join of a real float produces.
    pub(crate) fn value_is_integer_arithmetic(&self, value: &Expr, ty: &PhpType) -> bool {
        if *ty == PhpType::Int {
            return true;
        }
        if *ty != PhpType::Mixed && !ty.is_int_float_union() {
            return false;
        }
        match &value.kind {
            ExprKind::BinaryOp { .. } | ExprKind::Negate(_) => {
                value.span.identifies_a_node()
                    && self.integer_arithmetic_results.contains(&value.span)
            }
            ExprKind::Variable(name)
            | ExprKind::PreIncrement(name)
            | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name)
            | ExprKind::PostDecrement(name) => self.local_read_is_integer_valued(name),
            // An assignment yields the value it stores, unless its target is a local declared
            // as another type, which converts it.
            ExprKind::Assignment { target, value: stored, .. } => {
                matches!(&target.kind, ExprKind::Variable(name)
                    if self.typed_local_names.get(name).is_none_or(|declared| *declared == PhpType::Int))
                    && self.value_is_integer_arithmetic(stored, ty)
            }
            _ => false,
        }
    }

    /// Records whether an arithmetic expression just inferred is integer arithmetic.
    ///
    /// Each inference visit overwrites the previous answer for the span, so a consumer that
    /// reads it right after inferring the expression sees the facts of its own visit.
    pub(crate) fn record_integer_arithmetic_result(&mut self, expr: &Expr, integer: bool) {
        if !expr.span.identifies_a_node() {
            return;
        }
        if integer {
            self.integer_arithmetic_results.insert(expr.span);
        } else {
            self.integer_arithmetic_results.remove(&expr.span);
        }
    }

    /// Returns whether a read of `name` here yields integer arithmetic.
    fn local_read_is_integer_valued(&self, name: &str) -> bool {
        self.integer_valued_locals.contains(name)
            && self.definitely_bound_locals.contains(name)
            && !self.local_storage_is_boxed_volatile(name)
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
            && !crate::superglobals::is_superglobal(name))
        .collect();
    loop {
        let before = locals.len();
        let current = locals.clone();
        locals.retain(|name| {
            stores[name].iter().all(|value| store_is_integer_arithmetic(checker, value, &current))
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

/// Returns whether a stored value is integer arithmetic when every local in `locals` is.
fn store_is_integer_arithmetic(checker: &Checker, value: &Expr, locals: &HashSet<&str>) -> bool {
    match &value.kind {
        ExprKind::IntLiteral(_) => true,
        ExprKind::Variable(name)
        | ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => locals.contains(name.as_str()),
        ExprKind::Cast { target: CastType::Int, .. } => true,
        ExprKind::BinaryOp { left, op, right } => match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Mod | BinOp::BitAnd | BinOp::BitOr
            | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight => {
                store_is_integer_arithmetic(checker, left, locals)
                    && store_is_integer_arithmetic(checker, right, locals)
            }
            BinOp::Spaceship => true,
            _ => false,
        },
        ExprKind::Negate(inner) | ExprKind::BitNot(inner) | ExprKind::ErrorSuppress(inner) => {
            store_is_integer_arithmetic(checker, inner, locals)
        }
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            store_is_integer_arithmetic(checker, then_expr, locals)
                && store_is_integer_arithmetic(checker, else_expr, locals)
        }
        ExprKind::FunctionCall { name, .. } => call_declares_int_return(checker, name.as_str()),
        // A chained assignment (`$i = $j = $k + 1`) yields the value it stores, unless its
        // target is a local declared as another type, which converts that value.
        ExprKind::Assignment { target, value, .. } => {
            matches!(&target.kind, ExprKind::Variable(name)
                if checker.typed_local_names.get(name).is_none_or(|ty| *ty == PhpType::Int))
                && store_is_integer_arithmetic(checker, value, locals)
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
/// The loop-storage fixed point runs before the body is checked, so it cannot ask the body
/// check; it keeps the declared storage for exactly these appends instead of widening it. The
/// test here is a subset of `Checker::value_is_integer_arithmetic`, judged with the bindings
/// that will hold at the append: a read local must be bound on loop entry or by an assignment
/// statement that runs before the append in the same iteration. Every other append keeps the
/// fixed point's ordinary inference, whose widening the body check then follows.
pub(super) fn loop_integer_appends(
    checker: &Checker,
    body: &[Stmt],
    update: Option<&Stmt>,
    leading_condition: Option<&Expr>,
    entry: &crate::types::TypeEnv,
) -> HashSet<*const Expr> {
    let declared: HashSet<&str> = checker.typed_local_names.iter()
        .filter(|(name, _)| entry.get(name.as_str())
            .is_some_and(|current| checker.is_declared_int_array_local(name, current)))
        .map(|(name, _)| name.as_str())
        .collect();
    let mut appends = HashSet::new();
    if declared.is_empty() || checker.integer_valued_locals.is_empty() || has_goto_label(body) {
        return appends;
    }
    let scan = AppendScan { checker, declared: &declared };
    // A `while` or `for` condition runs before the body and the update; a `do`-`while` one
    // runs after the body, so its caller passes none.
    let mut tested = HashSet::new();
    if let Some(condition) = leading_condition {
        assignment_bindings(condition, &mut tested);
    }
    scan.block(body, tested.clone(), &mut appends);
    // A `for` update also runs after a `continue` that skipped part of the body, so it reads
    // only the bindings that hold on loop entry and after the condition.
    if let Some(update) = update {
        scan.stmt(update, &tested, &mut appends);
    }
    appends
}

/// Adds the locals a statement that ran binds: an assignment statement or an assignment
/// expression statement (`($i = 0);`), each with the locals of a chained value (`$i = $j = 0`
/// binds both), and each piece of a comma-separated `for` init (`for ($i = 1, $j = 2; ...)`,
/// which the parser wraps in `StmtKind::Synthetic`).
fn statement_bindings<'a>(stmt: &'a Stmt, bound: &mut HashSet<&'a str>) {
    match &stmt.kind {
        StmtKind::Assign { name, value, .. } | StmtKind::TypedAssign { name, value, .. } => {
            bound.insert(name.as_str());
            assignment_bindings(value, bound);
        }
        StmtKind::ExprStmt(expr) | StmtKind::ArrayPush { value: expr, .. } => assignment_bindings(expr, bound),
        StmtKind::Synthetic(pieces) => {
            for piece in pieces {
                statement_bindings(piece, bound);
            }
        }
        _ => {}
    }
}

/// Adds the locals an expression binds whenever it is evaluated, as the checker's
/// `infer_type_with_assignment_effects` does: an assignment to a variable (and its value),
/// both operands of an ordinary binary operator, the left operand of `&&`, `||` and `??`, a
/// ternary's condition, and the operand of a unary operator or cast. An operand that may not
/// run binds nothing, so the scan stays a subset of the body check.
fn assignment_bindings<'a>(expr: &'a Expr, bound: &mut HashSet<&'a str>) {
    match &expr.kind {
        ExprKind::Assignment { target, value, .. } => {
            assignment_bindings(value, bound);
            if let ExprKind::Variable(name) = &target.kind {
                bound.insert(name.as_str());
            }
        }
        ExprKind::BinaryOp { left, op, right } => {
            assignment_bindings(left, bound);
            if !matches!(op, BinOp::And | BinOp::Or | BinOp::NullCoalesce) {
                assignment_bindings(right, bound);
            }
        }
        ExprKind::NullCoalesce { value: inner, .. }
        | ExprKind::Ternary { condition: inner, .. }
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Cast { expr: inner, .. } => assignment_bindings(inner, bound),
        _ => {}
    }
}

/// Walks one loop body in execution order, tracking the locals each statement has bound.
struct AppendScan<'c> {
    checker: &'c Checker,
    declared: &'c HashSet<&'c str>,
}

impl AppendScan<'_> {
    /// Scans a statement list whose statements run in order.
    fn block<'a>(&self, body: &'a [Stmt], mut bound: HashSet<&'a str>, out: &mut HashSet<*const Expr>) {
        for stmt in body {
            self.stmt(stmt, &bound, out);
            statement_bindings(stmt, &mut bound);
        }
    }

    /// Scans one statement; nested bodies start from the bindings that hold where they begin.
    fn stmt<'a>(&self, stmt: &'a Stmt, bound: &HashSet<&'a str>, out: &mut HashSet<*const Expr>) {
        match &stmt.kind {
            StmtKind::ArrayPush { array, value } => {
                // The body check converts only an append whose contract lowering can find.
                if stmt.span.identifies_a_node() && self.declared.contains(array.as_str())
                    && self.value(value, bound)
                {
                    out.insert(value as *const Expr);
                }
            }
            StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
                // Each condition runs before its clause and every later one.
                let mut tested = bound.clone();
                assignment_bindings(condition, &mut tested);
                self.block(then_body, tested.clone(), out);
                for (clause_condition, clause) in elseif_clauses {
                    assignment_bindings(clause_condition, &mut tested);
                    self.block(clause, tested.clone(), out);
                }
                if let Some(else_body) = else_body {
                    self.block(else_body, tested, out);
                }
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                self.block(then_body, bound.clone(), out);
                if let Some(else_body) = else_body {
                    self.block(else_body, bound.clone(), out);
                }
            }
            // A `while` condition runs before every iteration of the body.
            StmtKind::While { condition, body } => {
                let mut tested = bound.clone();
                assignment_bindings(condition, &mut tested);
                self.block(body, tested, out);
            }
            StmtKind::DoWhile { body, .. }
            | StmtKind::Foreach { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body) => self.block(body, bound.clone(), out),
            StmtKind::For { init, condition, body, update } => {
                let mut inner = bound.clone();
                if let Some(init) = init {
                    self.stmt(init, bound, out);
                    statement_bindings(init, &mut inner);
                }
                // The condition runs before the body and before the update that follows it.
                if let Some(condition) = condition {
                    assignment_bindings(condition, &mut inner);
                }
                self.block(body, inner.clone(), out);
                // The update sees what holds before the body: a `continue` may skip the rest.
                if let Some(update) = update {
                    self.stmt(update, &inner, out);
                }
            }
            // The subject runs before any arm; a case label may not run.
            StmtKind::Switch { subject, cases, default } => {
                let mut tested = bound.clone();
                assignment_bindings(subject, &mut tested);
                for (_, case) in cases {
                    self.block(case, tested.clone(), out);
                }
                if let Some(default) = default {
                    self.block(default, tested, out);
                }
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                self.block(try_body, bound.clone(), out);
                for catch in catches {
                    self.block(&catch.body, bound.clone(), out);
                }
                if let Some(finally_body) = finally_body {
                    self.block(finally_body, bound.clone(), out);
                }
            }
            _ => {}
        }
    }

    /// Returns whether an appended value is integer arithmetic the body check also proves.
    fn value(&self, value: &Expr, bound: &HashSet<&str>) -> bool {
        match &value.kind {
            ExprKind::Variable(name)
            | ExprKind::PreIncrement(name)
            | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name)
            | ExprKind::PostDecrement(name) => {
                self.checker.integer_valued_locals.contains(name)
                    && !self.checker.local_storage_is_boxed_volatile(name)
                    && (bound.contains(name.as_str())
                        || self.checker.definitely_bound_locals.contains(name))
            }
            ExprKind::BinaryOp { left, op: BinOp::Add | BinOp::Sub | BinOp::Mul, right } => {
                self.operand(left, bound) && self.operand(right, bound)
            }
            // `$v[] = $i = $k + 1` appends the value it stores, unless `$i` is declared as
            // another type, which converts it.
            ExprKind::Assignment { target, value: stored, .. } => {
                matches!(&target.kind, ExprKind::Variable(name)
                    if self.checker.typed_local_names.get(name).is_none_or(|ty| *ty == PhpType::Int))
                    && self.value(stored, bound)
            }
            ExprKind::Negate(inner) => self.operand(inner, bound),
            _ => false,
        }
    }

    /// Returns whether an arithmetic operand is integer arithmetic or a value typed `int` in
    /// every flow: an integer literal, an `(int)` cast or a call declaring an `int` return.
    fn operand(&self, operand: &Expr, bound: &HashSet<&str>) -> bool {
        match &operand.kind {
            ExprKind::IntLiteral(_) | ExprKind::Cast { target: CastType::Int, .. } => true,
            ExprKind::FunctionCall { name, .. } => call_declares_int_return(self.checker, name.as_str()),
            _ => self.value(operand, bound),
        }
    }
}

/// Returns whether a body declares a `goto` label, which can reach a statement past the
/// assignments the append scan assumes ran before it.
fn has_goto_label(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match &stmt.kind {
        StmtKind::GotoLabel(_) => true,
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            has_goto_label(then_body)
                || elseif_clauses.iter().any(|(_, clause)| has_goto_label(clause))
                || else_body.as_deref().is_some_and(has_goto_label)
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            has_goto_label(then_body) || else_body.as_deref().is_some_and(has_goto_label)
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::Foreach { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::Synthetic(body) => has_goto_label(body),
        StmtKind::Switch { cases, default, .. } => {
            cases.iter().any(|(_, case)| has_goto_label(case))
                || default.as_deref().is_some_and(has_goto_label)
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            has_goto_label(try_body)
                || catches.iter().any(|catch| has_goto_label(&catch.body))
                || finally_body.as_deref().is_some_and(has_goto_label)
        }
        _ => false,
    })
}
