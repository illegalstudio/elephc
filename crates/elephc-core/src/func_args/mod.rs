//! Purpose:
//! Implements PHP's variadic-argument introspection functions — `func_num_args()`,
//! `func_get_args()` and `func_get_arg($position)` — by desugaring them into ordinary
//! PHP the rest of the compiler already understands.
//!
//! Called from:
//! - `crate::pipeline::compile()`, right after `autoload::run` and before the AST optimizer.
//!
//! Key details:
//! - PHP lets any function be called with more positional arguments than it declares; the
//!   surplus is reachable only through these three functions. elephc models that by giving
//!   every function whose body uses one of them a hidden trailing variadic parameter
//!   `mixed ...$__elephc_func_args`, so the *existing* variadic call machinery (planner,
//!   EIR lowering, ABI) packs the surplus with no new ABI surface.
//! - Because the introspection calls are rewritten away here, no builtin registry entry
//!   exists for them. PHP accepts direct calls and literal `call_user_func*` forms, while
//!   rejecting a callback first stored in a variable or created with first-class syntax.
//! - The pass runs *after* name resolution and autoloading so autoloaded declarations are
//!   covered too. Call names are therefore matched on their unqualified last segment,
//!   case-insensitively, which accepts both the canonical `func_num_args` and the
//!   `Foo\func_num_args` a namespaced unqualified call resolves to when no such user
//!   function exists. A program that declares its own function with one of the three names
//!   disables the pass entirely (see `program_declares_introspection_name`).
//! - Supported scopes are functions, methods (instance and static) and closures/arrow
//!   functions. Source variadics are snapshotted on entry so later writes do not rewrite the
//!   argument history. Optional parameters carry internal count metadata so omitted defaults
//!   remain distinguishable from arguments the caller supplied.

pub mod static_spread;
mod build;
mod walk;

use std::collections::HashSet;

use crate::builtin_semantics::{regular_param_count, FunctionSig};
use crate::errors::CompileError;
use elephc_chopper::syntax::names::{php_symbol_key, Name};
use elephc_chopper::syntax::parser::ast::{Expr, ExprKind, Program, Stmt, StmtKind};

/// Name of the hidden variadic parameter that collects the surplus positional arguments.
///
/// Every name in this group carries `elephc_chopper::syntax::names::GENERATED_LOCAL_MARKER`, so none of them can
/// be spelled by PHP source, named as an argument in an `eval()` fragment, or confused with a
/// user variable that merely happens to start with `__elephc_`. The name also never appears in
/// a PHP-visible signature position because it is added after the source declaration has been
/// parsed.
pub const HIDDEN_ARGS_PARAM: &str = "__elephc_func_args#gen";

/// Hidden regular parameter carrying the actual count when a source variadic owns the tail slot.
pub const HIDDEN_ARGC_PARAM: &str = "__elephc_func_argc#gen";

/// Name of the hidden local that holds the evaluated `func_get_arg()` position when the
/// position expression is not already side-effect free, so it is evaluated exactly once
/// across the range checks and the indexed read.
const POSITION_TEMP: &str = "__elephc_func_arg_pos#gen";

/// Key local of the entry-time snapshot loop over a source-declared variadic parameter.
pub const SNAPSHOT_KEY_LOCAL: &str = "__elephc_func_arg_key#gen";

/// Value local of the entry-time snapshot loop over a source-declared variadic parameter.
pub const SNAPSHOT_VALUE_LOCAL: &str = "__elephc_func_arg_value#gen";

/// The three PHP argument-introspection functions this pass rewrites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IntrospectionCall {
    /// `func_num_args()` — the number of arguments actually passed.
    NumArgs,
    /// `func_get_args()` — a fresh list of the arguments actually passed.
    GetArgs,
    /// `func_get_arg($position)` — one argument by zero-based position.
    GetArg,
}

impl IntrospectionCall {
    /// Returns the introspection call named by `name`, matching PHP's case-insensitive
    /// function names on the unqualified last segment so `func_num_args`,
    /// `\func_num_args` and the `Foo\func_num_args` produced by resolving an unqualified
    /// call inside a namespace all map to the same construct.
    fn from_name(name: &Name) -> Option<Self> {
        let segment = name.last_segment()?;
        Self::from_segment(segment)
    }

    /// Returns the introspection call spelled by a single unqualified identifier.
    fn from_segment(segment: &str) -> Option<Self> {
        if segment.eq_ignore_ascii_case("func_num_args") {
            Some(Self::NumArgs)
        } else if segment.eq_ignore_ascii_case("func_get_args") {
            Some(Self::GetArgs)
        } else if segment.eq_ignore_ascii_case("func_get_arg") {
            Some(Self::GetArg)
        } else {
            None
        }
    }

    /// Returns the canonical PHP spelling, used in every diagnostic this pass emits.
    fn php_name(self) -> &'static str {
        match self {
            Self::NumArgs => "func_num_args",
            Self::GetArgs => "func_get_args",
            Self::GetArg => "func_get_arg",
        }
    }

    /// Returns how many arguments PHP's signature accepts: none for `func_num_args()` and
    /// `func_get_args()`, exactly one (`$position`) for `func_get_arg()`.
    fn arity(self) -> usize {
        match self {
            Self::NumArgs | Self::GetArgs => 0,
            Self::GetArg => 1,
        }
    }
}

/// Rewrites every supported use of `func_num_args()`, `func_get_args()` and
/// `func_get_arg()` into plain PHP, adding the hidden variadic parameter to each function
/// scope that needed one.
///
/// Returns the rewritten program, or the combined diagnostics for every unsupported use.
/// A program that declares its own function named after one of the three constructs is
/// returned untouched, so the user's declaration keeps winning exactly as it does in PHP.
///
/// Runs under `elephc_chopper::syntax::compiler_stack::with_compiler_stack` (issue #1149): both the detector and the
/// rewriter walk the whole program, so an embedder calling it without the CLI driver's wrapper gets
/// the same stack budget.
pub fn desugar(program: Program) -> Result<Program, CompileError> {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        desugar_on_compiler_stack(program)
    })
}

/// The body of [`desugar`], run on the stack `with_compiler_stack` sized.
fn desugar_on_compiler_stack(program: Program) -> Result<Program, CompileError> {
    let mut program = program;
    // The gate walks the program in place: its detector mode performs no rewrite, so there is
    // no reason to hand it a full copy of the AST.
    let capture_all_frames = walk::program_uses_backtrace(&mut program);
    let rewrite_introspection = !program_declares_introspection_name(&program);
    if !rewrite_introspection && !capture_all_frames {
        return Ok(program);
    }
    let mut rewriter = walk::Rewriter::new(capture_all_frames, rewrite_introspection)
        .with_declared_forwarders(declared_forwarding_functions(&program));
    rewriter.walk_stmts(&mut program);
    match rewriter.into_errors() {
        errors if errors.is_empty() => Ok(program),
        errors => Err(CompileError::from_many(errors)),
    }
}

/// Removes the compiler-added surplus-argument collector from a signature used at a C
/// callback boundary.
///
/// Eval/backtrace programs give every PHP function-like scope the hidden
/// `mixed ...$__elephc_func_args` tail. C callbacks have a fixed ABI, so the hidden tail is
/// dropped before validating or emitting a trampoline; the function still receives an empty
/// collector when the trampoline invokes it.
pub fn strip_hidden_args_collector(sig: &mut FunctionSig) {
    if sig.variadic.as_deref() != Some(HIDDEN_ARGS_PARAM) {
        return;
    }
    if !sig.params.is_empty() {
        sig.params.pop();
        sig.param_type_exprs.pop();
        sig.param_attributes.pop();
        sig.defaults.pop();
        sig.ref_params.pop();
        sig.declared_params.pop();
    }
    sig.variadic = None;
}

/// Returns whether `sig`'s variadic parameter is the hidden one this pass appends rather
/// than a variadic the source function declared.
///
/// The distinction matters at every call site: PHP accepts unknown *named* arguments for a
/// user-declared variadic (they become string-keyed variadic entries) but rejects them for
/// a function that declares no variadic at all — which, as far as the program is concerned,
/// is exactly what a scope carrying only the hidden parameter still is.
pub fn sig_collects_surplus_args(sig: &FunctionSig) -> bool {
    sig.variadic.as_deref() == Some(HIDDEN_ARGS_PARAM)
}

/// Returns whether the hidden collector must begin with the actual PHP argument count.
pub fn sig_collects_optional_arg_count(sig: &FunctionSig) -> bool {
    if !sig_collects_surplus_args(sig) {
        return false;
    }
    let regular = regular_param_count(sig);
    sig.defaults
        .iter()
        .take(regular)
        .any(|default| default.is_some())
}

/// Returns whether a source-variadic signature carries the internal actual-count parameter.
pub fn sig_has_hidden_argc_param(sig: &FunctionSig) -> bool {
    sig.params
        .iter()
        .any(|(name, _)| name == HIDDEN_ARGC_PARAM)
}

/// Returns `true` if `expr` is an `ArrayLiteralAssoc` and any of its keys
/// resolve to a named (string) key in PHP array-unpack semantics.
///
/// A literal that mixes keys with a nested spread (`ExprKind::ArrayLiteralMixed`) contributes
/// its nested source's keys, which are unknowable here. Answering "yes, this may carry named
/// arguments" is the safe direction: every caller treats `true` as "decline the static shortcut
/// and keep the call dynamic".
pub fn static_assoc_spread_has_named_args(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::ArrayLiteralMixed(_) => true,
        ExprKind::ArrayLiteralAssoc(pairs) => pairs.iter().any(|(key, _)| {
            matches!(static_assoc_spread_key(key), Some(StaticAssocSpreadKey::Named(_)))
        }),
        _ => false,
    }
}

/// Returns `true` if `args` contains any `NamedArg` expressions or spread
/// expressions that expand to a static associative array with named keys.
pub fn has_named_args(args: &[Expr]) -> bool {
    args.iter().any(|arg| match &arg.kind {
        ExprKind::NamedArg { .. } => true,
        ExprKind::Spread(inner) => static_assoc_spread_has_named_args(inner),
        _ => false,
    })
}

/// Projects a planned positional call into values for builtin signature checking.
/// Only fully static indexed unpacks are flattened; callers must validate source
/// ordering first. General planning retains spread nodes for runtime arity guards.
pub fn expand_planned_positional_spreads(args: &[Expr]) -> Option<Vec<Expr>> {
    if has_named_args(args) || !args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        return None;
    }
    let mut expanded = Vec::new();
    for arg in args {
        if let ExprKind::Spread(inner) = &arg.kind {
            let ExprKind::ArrayLiteral(items) = &inner.kind else {
                return None;
            };
            if items.iter().any(|item| matches!(item.kind, ExprKind::Spread(_))) {
                return None;
            }
            expanded.extend(items.iter().cloned());
        } else {
            expanded.push(arg.clone());
        }
    }
    Some(expanded)
}

/// Classifies a single array literal key as either a positional (integer-like)
/// key or a named (string) key according to PHP array-unpack semantics.
pub enum StaticAssocSpreadKey {
    Positional(i64),
    Named(String),
}

/// Returns `Some(StaticAssocSpreadKey::Positional)` for integer-like literal keys,
/// `Some(StaticAssocSpreadKey::Named(name))` for non-integer string literals,
/// or `None` if the key is not a statically resolvable literal.
pub fn static_assoc_spread_key(key: &Expr) -> Option<StaticAssocSpreadKey> {
    match &key.kind {
        ExprKind::IntLiteral(value) => Some(StaticAssocSpreadKey::Positional(*value)),
        ExprKind::BoolLiteral(value) => {
            Some(StaticAssocSpreadKey::Positional(i64::from(*value)))
        }
        ExprKind::FloatLiteral(value) => {
            Some(StaticAssocSpreadKey::Positional(*value as i64))
        }
        ExprKind::StringLiteral(value) if elephc_chopper::syntax::call_args::is_php_integer_array_key(value) => {
            Some(StaticAssocSpreadKey::Positional(value.parse().ok()?))
        }
        ExprKind::StringLiteral(value) => Some(StaticAssocSpreadKey::Named(value.clone())),
        _ => None,
    }
}

/// Returns whether the program declares a function named after one of the three
/// introspection constructs.
///
/// PHP resolves an unqualified call inside a namespace to the namespaced function when one
/// exists, so such a program must keep its own definition. Detecting the name anywhere is
/// deliberately conservative: the cost of a false positive is that the introspection
/// constructs stay unsupported in that one program, which is exactly the behaviour before
/// this pass existed.
fn program_declares_introspection_name(program: &[Stmt]) -> bool {
    let mut collides = false;
    visit_declared_function_names(program, &mut |name| collides |= declared_name_collides(name));
    collides
}

/// Returns the keys of the functions named `forward_static_call` or
/// `forward_static_call_array` the program declares in a namespace: a call spelled like the
/// builtin there resolves to the user function.
fn declared_forwarding_functions(program: &[Stmt]) -> HashSet<String> {
    let mut declared = HashSet::new();
    visit_bound_function_names(program, &mut |name| {
        let segment = name.rsplit('\\').next().unwrap_or(name);
        if segment.eq_ignore_ascii_case("forward_static_call")
            || segment.eq_ignore_ascii_case("forward_static_call_array")
        {
            declared.insert(php_symbol_key(name.trim_start_matches('\\')));
        }
    });
    declared
}

/// Calls `visit` with the name of every function a call can resolve to at compile time: the
/// declarations name resolution binds (`collect_symbols`), at the top level, in namespaces and
/// in `if` branches. An included function is bound through its `FunctionVariantGroup`, whose
/// name is the public one.
///
/// A function declared anywhere else (a function or method body, a loop, an `ifdef`, a
/// `switch`, a `try`, a `declare` block or an included file's conditional) is not bound, so a
/// call spelled like it in the global namespace still names the builtin.
fn visit_bound_function_names(stmts: &[Stmt], visit: &mut dyn FnMut(&str)) {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. } | StmtKind::FunctionVariantGroup { name, .. } => visit(name),
            StmtKind::NamespaceBlock { body, .. } => visit_bound_function_names(body, visit),
            StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                visit_bound_function_names(then_body, visit);
                for (_, body) in elseif_clauses {
                    visit_bound_function_names(body, visit);
                }
                if let Some(body) = else_body {
                    visit_bound_function_names(body, visit);
                }
            }
            _ => {}
        }
    }
}

/// Calls `visit` with the name of every function a statement list declares, including the
/// declarations nested in function and method bodies, namespaces, conditionals, loops,
/// `switch` and `try`.
///
/// A closure body can declare a function too, but that function only becomes visible once the
/// closure runs, so it can never be the compile-time resolution target of a call this pass
/// rewrites. A method's own name is never visited: methods are reached through `->`/`::` call
/// syntax, never as free functions.
fn visit_declared_function_names(stmts: &[Stmt], visit: &mut dyn FnMut(&str)) {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, body, .. } => {
                visit(name);
                visit_declared_function_names(body, visit);
            }
            StmtKind::ClassDecl { methods, .. }
            | StmtKind::EnumDecl { methods, .. }
            | StmtKind::InterfaceDecl { methods, .. }
            | StmtKind::TraitDecl { methods, .. } => {
                for method in methods {
                    visit_declared_function_names(&method.body, visit);
                }
            }
            StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body)
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::Foreach { body, .. } => visit_declared_function_names(body, visit),
            StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                visit_declared_function_names(then_body, visit);
                for (_, body) in elseif_clauses {
                    visit_declared_function_names(body, visit);
                }
                if let Some(body) = else_body {
                    visit_declared_function_names(body, visit);
                }
            }
            StmtKind::IfDef {
                then_body,
                else_body,
                ..
            } => {
                visit_declared_function_names(then_body, visit);
                if let Some(body) = else_body {
                    visit_declared_function_names(body, visit);
                }
            }
            StmtKind::For {
                init, update, body, ..
            } => {
                for clause in [init.as_deref(), update.as_deref()].into_iter().flatten() {
                    visit_declared_function_names(std::slice::from_ref(clause), visit);
                }
                visit_declared_function_names(body, visit);
            }
            StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    visit_declared_function_names(body, visit);
                }
                if let Some(body) = default {
                    visit_declared_function_names(body, visit);
                }
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                visit_declared_function_names(try_body, visit);
                for catch in catches {
                    visit_declared_function_names(&catch.body, visit);
                }
                if let Some(body) = finally_body {
                    visit_declared_function_names(body, visit);
                }
            }
            _ => {}
        }
    }
}

/// Returns whether a declared function name collides with one of the three introspection
/// constructs, comparing the unqualified last segment case-insensitively.
fn declared_name_collides(name: &str) -> bool {
    let segment = name.rsplit('\\').next().unwrap_or(name);
    IntrospectionCall::from_segment(segment).is_some()
}

#[cfg(test)]
mod tests {
    use super::{
        HIDDEN_ARGC_PARAM, HIDDEN_ARGS_PARAM, POSITION_TEMP, SNAPSHOT_KEY_LOCAL,
        SNAPSHOT_VALUE_LOCAL,
    };
    use elephc_chopper::syntax::names::is_generated_local_name;

    /// Every frame local this pass mints is recognised by the one shared generated-local predicate.
    ///
    /// `get_defined_vars()` and eval scope synchronization both filter on that predicate, so a
    /// name added here without the marker would immediately leak into PHP-visible scope.
    #[test]
    fn every_hidden_frame_local_carries_the_generated_marker() {
        for name in [
            HIDDEN_ARGS_PARAM,
            HIDDEN_ARGC_PARAM,
            POSITION_TEMP,
            SNAPSHOT_KEY_LOCAL,
            SNAPSHOT_VALUE_LOCAL,
        ] {
            assert!(is_generated_local_name(name), "{name}");
        }
    }

    /// The user variable that shares a hidden local's readable stem stays PHP-visible.
    #[test]
    fn a_user_variable_spelled_like_a_hidden_local_is_not_generated() {
        assert!(!is_generated_local_name("__elephc_func_arg_value"));
        assert!(!is_generated_local_name("__elephc_func_args"));
    }

    /// Compiler-owned collectors remain stable when eval forces another frame-capture pass.
    #[test]
    fn existing_hidden_collector_is_not_reinterpreted_as_a_source_variadic() {
        let tokens = elephc_chopper::syntax::lexer::tokenize("<?php function countArguments(int $value = 1): int { return func_num_args(); } eval($source);").unwrap();
        let program = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
        let once = super::desugar(program).unwrap();
        let twice = super::desugar(once).unwrap();
        let elephc_chopper::syntax::parser::ast::StmtKind::FunctionDecl { params, variadic, body, .. } = &twice[0].kind else {
            panic!("the fixture function must remain first");
        };
        assert_eq!(params.len(), 1, "a hidden count parameter must not be added on the second pass");
        assert_eq!(variadic.as_deref(), Some(HIDDEN_ARGS_PARAM));
        assert_eq!(body.len(), 1, "the existing collector must not receive a new snapshot loop");
    }
}
