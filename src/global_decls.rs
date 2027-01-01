//! Purpose:
//! Collects the PHP variable names that any function-like body in a program declares with
//! `global`, so the checker and EIR lowering answer "does program storage back this name?" from
//! ONE walk instead of two that can drift.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl` (once per check, before the first walk)
//! - `crate::ir_lower::function::lower_main` and the per-body lowering entry points
//!
//! Key details:
//! - `global $x;` inside a function/method/closure binds `$x` to the program-global cell the TOP
//!   LEVEL also writes through its own local slot. The checker must therefore not end a top-level
//!   binding of such a name (`unset` would leave the name unbound while another body still reaches
//!   the storage by name), and lowering must not abandon its slot. Both sides read this set.
//! - ONE walk, SHARED, so the checker can never approve a decision lowering refuses (or vice
//!   versa). It descends into every statement body AND every expression, so a `global` written
//!   inside a closure literal, an assignment prelude or an enum method counts exactly like one
//!   written in a named function.
//! - That expression descent used to be a deliberate blind spot, and both directions of widening
//!   it were measured and rejected at the time:
//!   - Widening the set LOWERING reads changes STORAGE CLASS: a top-level name moves into the
//!     `_eir_global_*` symbol and is typed `Mixed` there, and the array builtins then had
//!     `Mixed`-array backend gaps, so `$d = function () { global $a; }; $a = [3, 1, 2];
//!     echo implode(",", $a);` crashed and `array_sum`/`sort`/`usort`/`in_array`/`array_map`/
//!     `array_keys`/`array_reverse` on such a name were a hard `unsupported EIR backend feature`.
//!     Those gaps are closed: every one of those builtins now runs on a global-backed local.
//!   - Widening the set the CHECKER's `unset`-kill veto reads withholds the kill from every name
//!     a nested body merely MENTIONS, so `$a = $argc; unset($a); $f = function () { global $a; };
//!     $a = "s";` is a permissive retype warning and a hard `cannot reassign` under
//!     `--strict-locals`. That is the price of correctness: with the blind spot, the closure's
//!     write went to storage main no longer read, and a `set_error_handler` or `ob_start`
//!     callback that rebinds a global callable was silently ignored after its `try`.
//! - The walk is EXHAUSTIVE on `StmtKind` AND `ExprKind` on purpose. Every arm that carries no
//!   body is listed as a deliberate no-op rather than swept into a catch-all, so a new variant
//!   that CAN hold a body has to be classified here instead of silently becoming an unnoticed
//!   blind spot — which is how the enum-method arm went unexamined for a whole campaign.
//! - Which globals get element writes is a whole-program fact as well: `global $g; return $g;` in one
//!   body hands out the boxed elements another body appended. Writes are matched to a global per
//!   body, so a local that merely shares a global's name does not count.
//! - Which `static` declarations a body also uses by reference is collected here too, per body, so
//!   the checker and lowering agree on the storage of each (`collect_referenced_statics`).
//! - `StmtKind::PackedClassDecl` is not one of those blind spots at all: a packed class declares
//!   typed FIELDS only, with no method bodies and no expressions, so there is nothing in it to walk.

use std::collections::HashSet;

use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;

/// One shared walk's results: declared global names, names created through `$GLOBALS`, globals
/// whose elements are written, and the first dynamic `$GLOBALS` key that lowering cannot route.
#[derive(Default)]
struct GlobalScan {
    names: HashSet<String>,
    writes: HashSet<String>,
    element_writes: HashSet<String>,
    by_ref_callees: HashSet<String>,
    referenced_statics: ReferencedStatics,
    body: BodyScan,
    dynamic_key: Option<Span>,
}

/// The `static` declarations, by name and declaration span, that their own body uses by reference.
#[derive(Default)]
pub(crate) struct ReferencedStatics {
    /// Every such declaration.
    pub referenced: HashSet<(String, Span)>,
    /// Those bound to another name (`$r = &$s`, a by-reference capture or element), through which
    /// the body can store a value of any type without naming the static.
    pub aliased: HashSet<(String, Span)>,
}

/// What the function-like body being walked declares `global`, and the variables it writes
/// elements of or hands to a reference such a write can go through. `statics` are its `static`
/// declarations, `referenced` the variables whose storage a reference may be bound to, `aliased`
/// those among them that get a second name, and `returns_reference` says the body belongs to a
/// `function &name()`.
#[derive(Default)]
struct BodyScan {
    globals: HashSet<String>,
    element_writes: HashSet<String>,
    statics: Vec<(String, Span)>,
    referenced: HashSet<String>,
    aliased: HashSet<String>,
    returns_reference: bool,
}

impl GlobalScan {
    /// Keeps the `static` declarations of a finished body that the body also used by reference.
    fn finish_statics(&mut self, body: BodyScan) {
        for declaration in body.statics {
            if body.aliased.contains(&declaration.0) {
                self.referenced_statics.aliased.insert(declaration.clone());
            }
            if body.referenced.contains(&declaration.0) {
                self.referenced_statics.referenced.insert(declaration);
            }
        }
    }
}

/// Collects the PHP variable names that any function-like body in `statements` declares `global`.
///
/// The one set both EIR lowering and the checker's `unset`-kill veto read. A closure literal, an
/// assignment prelude and an enum method count like any named function — see the module preamble
/// for why the expression descent is part of the contract.
pub(crate) fn collect_global_var_names(statements: &[Stmt]) -> HashSet<String> {
    let mut scan = GlobalScan::default();
    collect_in_body(statements, &mut scan);
    scan.names
}

/// Collects the literal names assigned through `$GLOBALS['name']` anywhere in `statements`.
///
/// The write set lets lowering distinguish a global that some body created from a name only
/// read through `$GLOBALS` (which must keep PHP's undefined-key warning when no storage exists).
pub(crate) fn collect_global_write_names(statements: &[Stmt]) -> HashSet<String> {
    let mut scan = GlobalScan::default();
    collect_in_body(statements, &mut scan);
    scan.writes
}

/// Collects the program globals some body writes elements of: through the variable itself, or
/// possibly through a reference bound to it.
///
/// A variable passed by reference to a user function counts, because the callee can write its
/// elements. Callees are told apart by name only, since no call has been resolved yet.
///
/// A global is stored boxed, so such a write stores a boxed element whatever the array held before.
/// Every write through `$GLOBALS['name']` counts too: no type check guards the value it stores,
/// and `$GLOBALS['name'][] = 1` is such a write of a temporary that was appended to.
pub(crate) fn collect_element_written_globals(statements: &[Stmt]) -> HashSet<String> {
    let mut declarations = GlobalScan::default();
    collect_in_body(statements, &mut declarations);
    let mut scan = GlobalScan { by_ref_callees: declarations.by_ref_callees, ..GlobalScan::default() };
    collect_in_body(statements, &mut scan);
    // The walk's outermost body is the top level, whose variables are the globals themselves.
    let top_level = std::mem::take(&mut scan.body.element_writes);
    scan.element_writes
        .extend(top_level.into_iter().filter(|name| scan.names.contains(name)));
    scan.element_writes.extend(scan.writes);
    scan.element_writes
}

/// Collects the `static` declarations whose variable the same body binds, passes or returns by
/// reference, loops over by reference, or unsets.
///
/// PHP binds such a name to the persistent value by reference. Lowering does the same for these,
/// while a static that is only read and written keeps direct storage.
pub(crate) fn collect_referenced_statics(statements: &[Stmt]) -> ReferencedStatics {
    let mut declarations = GlobalScan::default();
    collect_in_body(statements, &mut declarations);
    let mut scan = GlobalScan { by_ref_callees: declarations.by_ref_callees, ..GlobalScan::default() };
    collect_in_body(statements, &mut scan);
    let top_level = std::mem::take(&mut scan.body);
    scan.finish_statics(top_level);
    scan.referenced_statics
}

/// Returns the first `$GLOBALS[...]` access whose key is not a string literal.
///
/// Program globals live in compile-time-named symbols, so a runtime key cannot address them.
/// Lowering refuses the program instead of reading or writing a detached `$GLOBALS` projection.
pub(crate) fn find_dynamic_globals_key(statements: &[Stmt]) -> Option<Span> {
    let mut scan = GlobalScan::default();
    collect_in_body(statements, &mut scan);
    scan.dynamic_key
}

/// Scans the body of a function, method or closure, whose variables are its own unless it
/// declares them `global`.
fn collect_in_function_body(statements: &[Stmt], returns_reference: bool, scan: &mut GlobalScan) {
    let body = BodyScan { returns_reference, ..BodyScan::default() };
    let enclosing = std::mem::replace(&mut scan.body, body);
    collect_in_body(statements, scan);
    let body = std::mem::replace(&mut scan.body, enclosing);
    scan.element_writes
        .extend(body.element_writes.iter().filter(|name| body.globals.contains(*name)).cloned());
    scan.finish_statics(body);
}

/// Records the variable an element write such as `$a[] = 1` or `$a["k"]["n"] = 1` goes into,
/// looking through the elements of a destructuring pattern.
fn collect_element_write(target: &Expr, scan: &mut GlobalScan) {
    match &target.kind {
        ExprKind::ArrayAccess { array, .. } => {
            if let ExprKind::Variable(name) = &array.kind {
                scan.body.element_writes.insert(name.clone());
            } else {
                collect_element_write(array, scan);
            }
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                collect_element_write(item, scan);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (_, item) in entries {
                collect_element_write(item, scan);
            }
        }
        _ => {}
    }
}

/// Records a variable or `$GLOBALS['name']` bound by reference, whose elements can then be
/// written through the other name.
fn collect_reference_source(source: &Expr, scan: &mut GlobalScan) {
    collect_referenced_root(source, scan);
    collect_reference_element_write(source, scan);
}

/// Records the variable or global whose elements a reference to `source` can write.
fn collect_reference_element_write(source: &Expr, scan: &mut GlobalScan) {
    if let ExprKind::Variable(name) = &source.kind {
        scan.body.element_writes.insert(name.clone());
    } else if let Some(name) = globals_root_name(source) {
        scan.element_writes.insert(name.to_string());
    }
}

/// Records the variable whose storage a reference to `place` addresses: the variable itself, or the
/// one that holds the array an element is taken from.
fn collect_referenced_root(place: &Expr, scan: &mut GlobalScan) {
    match &place.kind {
        ExprKind::Variable(name) => {
            scan.body.referenced.insert(name.clone());
        }
        ExprKind::ArrayAccess { array: inner, .. }
        | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::ErrorSuppress(inner) => collect_referenced_root(inner, scan),
        _ => {}
    }
}

/// Records a variable that `place` gives a second name to.
fn collect_alias(place: &Expr, scan: &mut GlobalScan) {
    if let ExprKind::Variable(name) = &place.kind {
        scan.body.aliased.insert(name.clone());
    }
}

/// Records the arguments a builtin binds by reference, and the variables `unset` unbinds.
fn collect_builtin_reference_arguments(name: &str, args: &[Expr], scan: &mut GlobalScan) {
    let name = callee_key(name);
    if name == "unset" {
        for arg in args.iter().filter(|arg| matches!(arg.kind, ExprKind::Variable(_))) {
            collect_referenced_root(arg, scan);
        }
        return;
    }
    // `settype($v, ...)` is lowered as an assignment to `$v`, which direct storage supports.
    if name == "settype" {
        return;
    }
    let Some(builtin) = crate::builtins::registry::lookup(&name) else { return };
    for (index, arg) in args.iter().enumerate() {
        let by_ref = match &arg.kind {
            ExprKind::NamedArg { .. } => builtin.ref_params.contains(&true),
            _ => builtin
                .ref_params
                .get(index)
                .copied()
                .unwrap_or(builtin.spec.variadic_by_ref),
        };
        if by_ref {
            collect_referenced_root(arg, scan);
        }
    }
}

/// Callee key of a call through a value, which can reach any function, method or closure.
const ANONYMOUS_CALLEE: &str = "";

/// Returns the key a function or method is recorded under: its last name segment, in lower case.
fn callee_key(name: &str) -> String {
    name.rsplit(['\\', ':']).next().unwrap_or(name).to_ascii_lowercase()
}

/// Records a user function, method or closure that takes a parameter by reference.
fn collect_by_ref_callee(name: &str, by_ref: bool, scan: &mut GlobalScan) {
    if by_ref {
        scan.by_ref_callees.insert(callee_key(name));
        scan.by_ref_callees.insert(ANONYMOUS_CALLEE.to_string());
    }
}

/// Records the arguments of a call whose callee may bind them by reference.
fn collect_by_ref_arguments(name: &str, args: &[Expr], scan: &mut GlobalScan) {
    if !scan.by_ref_callees.contains(&callee_key(name)) {
        return;
    }
    for arg in args {
        let mut place = arg;
        while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &place.kind {
            place = value;
        }
        // Which storage an element argument needs depends on the parameter's type, so the checker
        // adds the static an element is taken from (`Checker::bind_static_element`).
        if matches!(place.kind, ExprKind::ArrayAccess { .. }) {
            collect_reference_element_write(place, scan);
        } else {
            collect_reference_source(place, scan);
        }
    }
}

/// Recursively scans statement bodies for `global` declarations.
fn collect_in_body(statements: &[Stmt], scan: &mut GlobalScan) {
    for stmt in statements {
        collect_in_stmt(stmt, scan);
    }
}

/// Scans one statement, every statement body nested inside it, and every expression it holds.
///
/// Exhaustive on `StmtKind`: a new statement that can carry a body or an expression has to be
/// classified here rather than defaulting to "declares nothing".
fn collect_in_stmt(stmt: &Stmt, scan: &mut GlobalScan) {
    match &stmt.kind {
        StmtKind::Global { vars } => {
            scan.names.extend(vars.iter().cloned());
            scan.body.globals.extend(vars.iter().cloned());
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_in_expr(condition, scan);
            collect_in_body(then_body, scan);
            for (condition, body) in elseif_clauses {
                collect_in_expr(condition, scan);
                collect_in_body(body, scan);
            }
            if let Some(body) = else_body {
                collect_in_body(body, scan);
            }
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            collect_in_body(then_body, scan);
            if let Some(body) = else_body {
                collect_in_body(body, scan);
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            collect_in_expr(condition, scan);
            collect_in_body(body, scan);
        }
        StmtKind::Foreach { array, body, value_by_ref, .. } => {
            if *value_by_ref {
                collect_reference_source(array, scan);
            }
            collect_in_expr(array, scan);
            collect_in_body(body, scan);
        }
        StmtKind::FunctionDecl { name, params, variadic_by_ref, by_ref_return, body, .. } => {
            collect_by_ref_callee(name, *variadic_by_ref || params.iter().any(|param| param.3), scan);
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_in_expr(default, scan);
                }
            }
            collect_in_function_body(body, *by_ref_return, scan);
        }
        StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => {
            collect_in_body(body, scan);
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                collect_in_stmt(init, scan);
            }
            if let Some(condition) = condition {
                collect_in_expr(condition, scan);
            }
            if let Some(update) = update {
                collect_in_stmt(update, scan);
            }
            collect_in_body(body, scan);
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            collect_in_expr(subject, scan);
            for (labels, body) in cases {
                for label in labels {
                    collect_in_expr(label, scan);
                }
                collect_in_body(body, scan);
            }
            if let Some(body) = default {
                collect_in_body(body, scan);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            collect_in_body(try_body, scan);
            for catch in catches {
                collect_in_body(&catch.body, scan);
            }
            if let Some(body) = finally_body {
                collect_in_body(body, scan);
            }
        }
        // Method bodies are function-like bodies. Enum methods included: they run like class
        // methods and reach program storage the same way.
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. }
        | StmtKind::EnumDecl { methods, .. } => {
            for method in methods {
                let by_ref = method.variadic_by_ref || method.params.iter().any(|param| param.3);
                collect_by_ref_callee(&method.name, by_ref, scan);
                collect_in_function_body(&method.body, method.by_ref_return, scan);
            }
        }
        // Statements whose children are EXPRESSIONS: a closure literal or an assignment prelude
        // inside any of them can declare a global.
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Include { path: expr, .. } => collect_in_expr(expr, scan),
        StmtKind::Assign { value, .. }
        | StmtKind::TypedAssign { value, .. }
        | StmtKind::ConstDecl { value, .. }
        | StmtKind::ListUnpack { value, .. }
        | StmtKind::StaticPropertyAssign { value, .. }
        | StmtKind::StaticPropertyArrayPush { value, .. } => collect_in_expr(value, scan),
        StmtKind::ArrayPush { array, value } => {
            scan.body.element_writes.insert(array.clone());
            collect_in_expr(value, scan);
        }
        StmtKind::RefAssign { target, source } => {
            scan.body.element_writes.insert(target.clone());
            scan.body.referenced.insert(target.clone());
            scan.body.aliased.insert(target.clone());
            collect_alias(source, scan);
            collect_reference_source(source, scan);
            collect_globals_write_root(source, scan);
            collect_in_expr(source, scan);
        }
        StmtKind::Return(Some(expr)) => {
            if scan.body.returns_reference {
                collect_referenced_root(expr, scan);
            }
            collect_in_expr(expr, scan);
        }
        StmtKind::StaticVar { name, init } => {
            scan.body.statics.push((name.clone(), stmt.span));
            collect_in_expr(init, scan);
        }
        StmtKind::ArrayAssign { array, index, value } => {
            if array == "GLOBALS" {
                if !matches!(&index.kind, ExprKind::StringLiteral(_)) {
                    scan.dynamic_key.get_or_insert(stmt.span);
                }
                collect_globals_write_key(index, scan);
            }
            scan.body.element_writes.insert(array.clone());
            collect_in_expr(index, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            collect_in_expr(index, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            collect_element_write(target, scan);
            if let Some(name) = globals_root_name(target) {
                collect_globals_name(name, &mut scan.names, &mut scan.writes);
            }
            collect_in_expr(target, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_in_expr(object, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            collect_in_expr(object, scan);
            collect_in_expr(index, scan);
            collect_in_expr(value, scan);
        }
        // A packed class declares typed FIELDS only — no bodies, no expressions, nothing to walk.
        StmtKind::PackedClassDecl { .. }
        // Externs are C declarations: types and names, never PHP statements.
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. }
        // Leaves: no sub-statements and no sub-expressions.
        | StmtKind::Return(None)
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        // Variant groups/marks carry function NAMES; the bodies live in their own `FunctionDecl`s.
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. } => {}
    }
}

/// Records a `$GLOBALS['name']` root that this body writes, adding it to both the global-name
/// set and the created-global/write set.
fn collect_globals_name(name: &str, names: &mut HashSet<String>, writes: &mut HashSet<String>) {
    names.insert(name.to_string());
    writes.insert(name.to_string());
}

/// Records a `$GLOBALS['name']` root that this body only READS.
///
/// A read must not enter the created-global/write set: PHP does not materialize a key just
/// because an expression looks it up, and the top-level `$GLOBALS` projection would otherwise
/// expose a phantom null entry to `array_key_exists`, `count`, and iteration.
fn collect_globals_read_name(name: &str, names: &mut HashSet<String>) {
    names.insert(name.to_string());
}

/// Records the `$GLOBALS['name']` root of a WRITE or reference-binding target.
fn collect_globals_write_root(expr: &Expr, scan: &mut GlobalScan) {
    if let Some(name) = globals_root_name(expr) {
        collect_globals_name(name, &mut scan.names, &mut scan.writes);
    }
}

/// Records a `$GLOBALS['name'] = ...` key as a created global.
fn collect_globals_write_key(index: &Expr, scan: &mut GlobalScan) {
    if let ExprKind::StringLiteral(name) = &index.kind {
        collect_globals_name(name, &mut scan.names, &mut scan.writes);
    }
}

/// Returns the literal global name addressed by a `$GLOBALS['name']` access chain.
fn globals_root_name(expr: &Expr) -> Option<&str> {
    let ExprKind::ArrayAccess { array, index } = &expr.kind else {
        return None;
    };
    if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
        if let ExprKind::StringLiteral(name) = &index.kind {
            return Some(name);
        }
    }
    globals_root_name(array)
}


/// Scans one expression for the function-like bodies it holds.
///
/// Only two expression forms carry STATEMENTS: a closure literal's body and an assignment's
/// synthesized prelude. Every other arm merely recurses into its operands so a closure nested
/// anywhere inside an expression is still found. Exhaustive on `ExprKind` for the same reason
/// `collect_in_stmt` is exhaustive on `StmtKind`.
fn collect_in_expr(expr: &Expr, scan: &mut GlobalScan) {
    match &expr.kind {
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs() {
                collect_in_expr(value, scan);
            }
        },
        ExprKind::Reference(inner) => {
            collect_alias(inner, scan);
            collect_reference_source(inner, scan);
            collect_in_expr(inner, scan);
        }
        // `new Box<int>(…)` before instantiation: its arguments are ordinary expressions and the
        // declarations inside them still count.
        ExprKind::NewGeneric { args, .. } => {
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::Closure { params, variadic_by_ref, by_ref_return, body, capture_refs, .. } => {
            let by_ref = *variadic_by_ref || params.iter().any(|param| param.3);
            collect_by_ref_callee(ANONYMOUS_CALLEE, by_ref, scan);
            scan.body.element_writes.extend(capture_refs.iter().cloned());
            scan.body.referenced.extend(capture_refs.iter().cloned());
            scan.body.aliased.extend(capture_refs.iter().cloned());
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_in_expr(default, scan);
                }
            }
            collect_in_function_body(body, *by_ref_return, scan);
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            collect_in_body(prelude, scan);
            collect_element_write(target, scan);
            collect_globals_write_root(target, scan);
            collect_in_expr(target, scan);
            collect_in_expr(value, scan);
            if let Some(result_target) = result_target {
                collect_in_expr(result_target, scan);
            }
        }
        ExprKind::BinaryOp { left, right, .. } => {
            collect_in_expr(left, scan);
            collect_in_expr(right, scan);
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
        | ExprKind::YieldFrom(value) => collect_in_expr(value, scan),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            collect_in_expr(value, scan);
            collect_in_expr(default, scan);
        }
        ExprKind::Pipe { value, callable } => {
            collect_in_expr(value, scan);
            collect_in_expr(callable, scan);
        }
        ExprKind::ArrayAccess { array, index } => {
            if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS")
                && !matches!(&index.kind, ExprKind::StringLiteral(_))
            {
                scan.dynamic_key.get_or_insert(expr.span);
            }
            if let Some(name) = globals_root_name(expr) {
                collect_globals_read_name(name, &mut scan.names);
            }
            collect_in_expr(array, scan);
            collect_in_expr(index, scan);
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_in_expr(object, scan);
            collect_in_expr(property, scan);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_in_expr(condition, scan);
            collect_in_expr(then_expr, scan);
            collect_in_expr(else_expr, scan);
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            collect_in_expr(subject, scan);
            for (conditions, result) in arms {
                for condition in conditions {
                    collect_in_expr(condition, scan);
                }
                collect_in_expr(result, scan);
            }
            if let Some(default) = default {
                collect_in_expr(default, scan);
            }
        }
        ExprKind::FunctionCall { name, args } => {
            if name.trim_start_matches('\\').eq_ignore_ascii_case("array_push") {
                if let Some(receiver) = args.first() {
                    collect_reference_source(receiver, scan);
                }
            }
            collect_by_ref_arguments(name, args, scan);
            collect_builtin_reference_arguments(name, args, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::ClosureCall { args, .. } => {
            collect_by_ref_arguments(ANONYMOUS_CALLEE, args, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::NewObject { args, .. } | ExprKind::NewScopedObject { args, .. } => {
            collect_by_ref_arguments("__construct", args, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::StaticMethodCall { method, args, .. } => {
            collect_by_ref_arguments(method, args, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::ArrayLiteral(args) => {
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                collect_in_expr(key, scan);
                collect_in_expr(value, scan);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for operand in entry.exprs() {
                    collect_in_expr(operand, scan);
                }
            }
        }
        ExprKind::ExprCall { callee, args } => {
            collect_by_ref_arguments(ANONYMOUS_CALLEE, args, scan);
            collect_in_expr(callee, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::MethodCall {
            object: receiver,
            method,
            args,
        }
        | ExprKind::NullsafeMethodCall {
            object: receiver,
            method,
            args,
        } => {
            collect_by_ref_arguments(method, args, scan);
            collect_in_expr(receiver, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::NewDynamic {
            name_expr: receiver,
            args,
        }
        | ExprKind::NewDynamicObject {
            class_name: receiver,
            args,
            ..
        } => {
            collect_by_ref_arguments("__construct", args, scan);
            collect_in_expr(receiver, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            collect_by_ref_arguments(ANONYMOUS_CALLEE, args, scan);
            collect_in_expr(object, scan);
            collect_in_expr(method, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                collect_in_expr(key, scan);
            }
            if let Some(value) = value {
                collect_in_expr(value, scan);
            }
        }
        // Leaves: literals, names, receivers and constants hold no expression a closure could
        // hide in. A static receiver names a class; the call's arguments are walked above.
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
        | ExprKind::MagicConstant(_) => {}
    }
}
