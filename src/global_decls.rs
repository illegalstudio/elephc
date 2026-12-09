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
//! - `StmtKind::PackedClassDecl` is not one of those blind spots at all: a packed class declares
//!   typed FIELDS only, with no method bodies and no expressions, so there is nothing in it to walk.

use crate::fast_hash::FastSet as HashSet;

use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;

/// One shared walk's results: declared global names, names created through `$GLOBALS`, and the
/// first dynamic `$GLOBALS` key that lowering cannot route.
#[derive(Default)]
struct GlobalScan {
    names: HashSet<String>,
    writes: HashSet<String>,
    dynamic_key: Option<Span>,
}

/// Collects the PHP variable names that any function-like body in `statements` declares `global`.
///
/// The one set both EIR lowering and the checker's `unset`-kill veto read. A closure literal, an
/// assignment prelude and an enum method count like any named function — see the module preamble
/// for why the expression descent is part of the contract.
pub(crate) fn collect_global_var_names(statements: &[Stmt]) -> HashSet<String> {
    let mut names = collect_declared_global_var_names(statements);
    if declared_bodies_run_dynamic_php(statements) {
        // A function or method that runs `eval()` or a runtime `include` executes PHP text this
        // walk cannot see, and that text may write `global $g` (or `$GLOBALS['g']`) for ANY
        // top-level name. A top-level variable that stays in main's frame slot is invisible to
        // it: `function h() { eval('global $g; $g = 7;'); }` changed a global main never read.
        // Every name the top level spells is program-global storage then, as in php.
        // Compiler-internal names (`$__elephc_body_len` in the web request prelude, generated
        // temporaries) are not PHP variables: no PHP text can name them, and promoting them to
        // boxed global storage erased the types their builtins require
        // (`__elephc_ptr_read_string(..., $__elephc_body_len)` refused a Mixed length).
        let top_level = top_level_code(statements);
        // A top-level name bound by `$a =& $b` lives in a frame reference cell that `load_global`
        // and `store_global` never see: reading either side through the program symbol returned
        // the stale value (`$alias =& $text; g($text); echo $alias;` printed ""). Those names keep
        // their frame slot, like a name this walk does not widen at all; only text that spells
        // `global $name` for one of them stays unreachable, as it is for `global`-declared names.
        let reference_bound = top_level_reference_bound(&top_level);
        names.extend(
            crate::prelude_prune::usage::collect(&top_level)
                .variables
                .into_iter()
                .filter(|name| {
                    !name.starts_with("__elephc")
                        && !crate::names::is_generated_local_name(name)
                        && !reference_bound.contains(name)
                }),
        );
    }
    names
}

/// The names some body declares `global` in the source, without the widening a body that runs
/// dynamic PHP adds (see `collect_global_var_names`).
pub(crate) fn collect_declared_global_var_names(statements: &[Stmt]) -> HashSet<String> {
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

/// Returns the first `$GLOBALS[...]` access whose key is not a string literal.
///
/// Program globals live in compile-time-named symbols, so a runtime key cannot address them.
/// Lowering refuses the program instead of reading or writing a detached `$GLOBALS` projection.
pub(crate) fn find_dynamic_globals_key(statements: &[Stmt]) -> Option<Span> {
    let mut scan = GlobalScan::default();
    collect_in_body(statements, &mut scan);
    scan.dynamic_key
}

/// Returns whether a named function or a class-like method body runs PHP text unknown at compile
/// time (`eval`, or an `include`/`require` of a computed path).
fn declared_bodies_run_dynamic_php(statements: &[Stmt]) -> bool {
    let runs_dynamic = |body: &[Stmt]| {
        // Only code that can EXECUTE text: `introspects` also covers computed-name probes
        // (`function_exists($f)`), which reach no variable.
        let usage = crate::prelude_prune::usage::collect(body);
        usage.references("eval") || usage.includes_runtime_php
    };
    declarations_run_dynamic_php(statements, &runs_dynamic)
}

/// Applies `runs_dynamic` to every function and method body declared in `statements`, descending
/// into braced `namespace` blocks, whose declarations are as much a part of the file scope.
fn declarations_run_dynamic_php(statements: &[Stmt], runs_dynamic: &dyn Fn(&[Stmt]) -> bool) -> bool {
    statements.iter().any(|stmt| match &stmt.kind {
        StmtKind::FunctionDecl { body, .. } => runs_dynamic(body),
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::EnumDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. } => {
            methods.iter().any(|method| runs_dynamic(&method.body))
        }
        StmtKind::NamespaceBlock { body, .. } => declarations_run_dynamic_php(body, runs_dynamic),
        _ => false,
    })
}

/// Returns the plain variables a statement list binds with `$target =& $source` (both sides).
fn top_level_reference_bound(statements: &[Stmt]) -> HashSet<String> {
    let mut bound = HashSet::default();
    crate::parser::ast::visit::walk_stmts(statements, &mut |stmt| {
        if let StmtKind::RefAssign { target, source } = &stmt.kind {
            bound.insert(target.clone());
            if let ExprKind::Variable(name) = &source.kind {
                bound.insert(name.clone());
            }
        }
    });
    bound
}

/// Returns the top-level statements that run in the global scope (every declaration removed).
fn top_level_code(statements: &[Stmt]) -> Vec<Stmt> {
    let mut code = Vec::new();
    for stmt in statements {
        match &stmt.kind {
            StmtKind::FunctionDecl { .. }
            | StmtKind::ClassDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::InterfaceDecl { .. } => {}
            // The statements of a braced namespace run in the global scope too.
            StmtKind::NamespaceBlock { body, .. } => code.extend(top_level_code(body)),
            _ => code.push(stmt.clone()),
        }
    }
    code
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
        StmtKind::RefAssign { target, source } => {
            // `$GLOBALS['k'] = &$v` binds `k`'s global cell to `v`'s: `v` must be program-global
            // storage too, or the cell the rebind takes is a fresh one no top-level read of `$v`
            // ever sees.
            if crate::globals_array::is_alias(target) {
                if let ExprKind::Variable(name) = &source.kind {
                    scan.names.insert(name.clone());
                }
            }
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
        // Statement kinds with no walked children here. A `global` reaches the others only
        // through a closure body or an assignment prelude, which the arms above already cover.
        | StmtKind::PropertyRefAssign { .. }
        | StmtKind::StaticPropertyElementRefAssign { .. }
        | StmtKind::DynamicStaticPropertyWrite { .. }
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
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::ClassLikeActivate { .. } => {}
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
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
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
        ExprKind::ArrayReference(inner)
        | ExprKind::DynamicScopedConstantAccess { receiver: inner, .. } => {
            collect_in_expr(inner, scan);
        }
        ExprKind::DynamicStaticPropertyAccess { property, .. } => {
            collect_in_expr(property, scan);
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
