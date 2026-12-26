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
//! - A literal `eval('...')` counts like a body written in place: the fragment runs against the same
//!   globals, so the names it declares `global` or addresses through `$GLOBALS` need shared storage
//!   too, and a computed `$GLOBALS` key in it can address any top-level variable. Without shared
//!   storage, main keeps such a name in a frame slot the fragment's write never reaches.
//! - `StmtKind::PackedClassDecl` is not one of those blind spots at all: a packed class declares
//!   typed FIELDS only, with no method bodies and no expressions, so there is nothing in it to walk.

use std::collections::HashSet;

use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;

/// One shared walk's results: declared global names, names created through `$GLOBALS`, and the
/// first dynamic `$GLOBALS` key that lowering cannot route. `eval_computed_key` records that a
/// literal `eval` fragment uses such a key, which the runtime can route.
#[derive(Default)]
struct GlobalScan {
    names: HashSet<String>,
    writes: HashSet<String>,
    dynamic_key: Option<Span>,
    eval_computed_key: bool,
    /// Names that literal `eval` fragments declare `global` or address through `$GLOBALS`.
    eval_names: HashSet<String>,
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

/// Collects the top-level names that need program storage in the whole `program`.
///
/// That is `collect_global_var_names`, plus every top-level variable when a literal `eval`
/// fragment uses a computed `$GLOBALS` key: the key can name any of them at run time. Only for a
/// whole program: applied to a function body it would turn the function's locals into globals.
pub(crate) fn collect_program_global_names(program: &[Stmt]) -> HashSet<String> {
    let mut scan = GlobalScan::default();
    collect_in_body(program, &mut scan);
    if scan.eval_computed_key {
        scan.names.extend(crate::eval_aot::variable_names(program));
    }
    scan.names
}

/// Collects the globals that literal `eval` fragments of `program` name.
///
/// They need program storage even when compiled code never touches them: each function call has
/// its own eval scope, so a value kept only there is gone before the next fragment runs.
pub(crate) fn collect_eval_fragment_global_names(program: &[Stmt]) -> std::collections::BTreeSet<String> {
    let mut scan = GlobalScan::default();
    collect_in_body(program, &mut scan);
    scan.eval_names.into_iter()
        .filter(|name| name != "GLOBALS")
        .collect()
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

/// Returns the first `$GLOBALS[...]` access whose key is not a string literal.
///
/// Program globals live in compile-time-named symbols, so a runtime key cannot address them.
/// Lowering refuses the program instead of reading or writing a detached `$GLOBALS` projection.
pub(crate) fn find_dynamic_globals_key(statements: &[Stmt]) -> Option<Span> {
    let mut scan = GlobalScan::default();
    collect_in_body(statements, &mut scan);
    scan.dynamic_key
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
        StmtKind::Foreach { array, body, .. } => {
            collect_in_expr(array, scan);
            collect_in_body(body, scan);
        }
        StmtKind::FunctionDecl { params, body, .. } => {
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_in_expr(default, scan);
                }
            }
            collect_in_body(body, scan);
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
                collect_in_body(&method.body, scan);
            }
        }
        // Statements whose children are EXPRESSIONS: a closure literal or an assignment prelude
        // inside any of them can declare a global.
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Return(Some(expr))
        | StmtKind::Include { path: expr, .. } => collect_in_expr(expr, scan),
        StmtKind::Assign { value, .. }
        | StmtKind::TypedAssign { value, .. }
        | StmtKind::ConstDecl { value, .. }
        | StmtKind::ListUnpack { value, .. }
        | StmtKind::ArrayPush { value, .. }
        | StmtKind::StaticPropertyAssign { value, .. }
        | StmtKind::StaticPropertyArrayPush { value, .. } => collect_in_expr(value, scan),
        StmtKind::RefAssign { source, .. } => {
            collect_globals_write_root(source, scan);
            collect_in_expr(source, scan);
        }
        StmtKind::StaticVar { init, .. } => collect_in_expr(init, scan),
        StmtKind::ArrayAssign { array, index, value } => {
            if array == "GLOBALS" {
                if !matches!(&index.kind, ExprKind::StringLiteral(_)) {
                    scan.dynamic_key.get_or_insert(stmt.span);
                }
                collect_globals_write_key(index, scan);
            }
            collect_in_expr(index, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            collect_in_expr(index, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::NestedArrayAssign { target, value } => {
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

/// Scans the fragment of a literal `eval('...')` call as if it were written in place.
///
/// A computed `$GLOBALS` key is not an error here: the runtime evaluates it, and
/// `collect_program_global_names` makes every top-level variable shared so the write reaches the one it
/// names. A fragment that does not parse declares nothing: the runtime raises its `ParseError`
/// when the call runs.
fn collect_in_literal_eval(args: &[Expr], scan: &mut GlobalScan) {
    let [Expr { kind: ExprKind::StringLiteral(source), .. }] = args else {
        return;
    };
    // Parsing every fragment of a program is wasted work when it cannot name a global.
    if !source.to_ascii_lowercase().contains("global") {
        return;
    }
    let Some(fragment) = crate::eval_aot::parse_literal_fragment(source, false)
        .or_else(|| crate::eval_aot::parse_literal_fragment(source, true))
    else {
        return;
    };
    let mut found = GlobalScan::default();
    collect_in_body(&fragment, &mut found);
    // The interpreter resolves names by their PHP bytes, whichever way the source escapes them.
    let spell = |name: String| crate::string_bytes::variable_name(&crate::string_bytes::literal_bytes(&name));
    found.names = found.names.into_iter().map(spell).collect();
    found.writes = found.writes.into_iter().map(spell).collect();
    scan.eval_names.extend(found.names.iter().cloned());
    scan.names.extend(found.names);
    scan.writes.extend(found.writes);
    scan.eval_computed_key |= found.eval_computed_key || found.dynamic_key.is_some();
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
        ExprKind::Reference(inner) => collect_in_expr(inner, scan),
        // `new Box<int>(…)` before instantiation: its arguments are ordinary expressions and the
        // declarations inside them still count.
        ExprKind::NewGeneric { args, .. } => {
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::Closure { params, body, .. } => {
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_in_expr(default, scan);
                }
            }
            collect_in_body(body, scan);
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            collect_in_body(prelude, scan);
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
            for arg in args {
                collect_in_expr(arg, scan);
            }
            if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("eval") {
                collect_in_literal_eval(args, scan);
            }
        }
        ExprKind::ClosureCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::ArrayLiteral(args) => {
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
            collect_in_expr(callee, scan);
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
        }
        | ExprKind::MethodCall {
            object: receiver,
            args,
            ..
        }
        | ExprKind::NullsafeMethodCall {
            object: receiver,
            args,
            ..
        } => {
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
