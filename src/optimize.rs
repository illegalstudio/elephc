//! Purpose:
//! Provides the optimizer entry points used by the compile pipeline.
//! Coordinates constant folding, propagation, control normalization, pruning, effect modeling, and DCE.
//!
//! Called from:
//! - `crate::pipeline::compile()`
//!
//! Key details:
//! - Passes must preserve PHP-visible side effects and run after magic constants and type checking have produced canonical AST metadata.

use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{
    BinOp, CallableTarget, CastType, ClassMethod, ClassProperty, EnumCaseDecl, Expr, ExprKind,
    InstanceOfTarget, Program, Stmt, StmtKind, TypeExpr,
};
use crate::span::Span;
use crate::codegen_support::platform::Target;
use crate::termination::{block_terminal_effect, stmt_terminal_effect, TerminalEffect};
use std::cell::RefCell;
use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};
use std::rc::Rc;

mod binding_decisions;
mod control;
mod effect_analysis;
mod return_boundaries;
mod effects;
mod exception_flow;
pub(crate) mod fold;
/// Keeps a declaration PHP calls a generator recognizable as one through the AST passes.
mod generator_bodies;
mod namespace_fallbacks;
mod output;
mod propagate;
mod target_guards;
pub mod reachability;

use binding_decisions::{with_local_binding_decision_spans, with_mixed_storage_locals};
use control::*;
use effect_analysis::{
    collect_instance_dispatch_metadata, compute_program_callable_effects, method_effect_key,
    FunctionEffectLookup,
};
use effects::*;
use exception_flow::{with_exception_flow_analysis, ExceptionFlowAnalysis};
use fold::*;
use propagate::*;

pub use reachability::prune_unreachable_declarations;
pub(crate) use exception_flow::{CheckerExceptionAnalysis, CheckerThrownTypes};
#[cfg(test)]
pub(crate) use exception_flow::CHECKER_EXCEPTION_ANALYSIS_BUILDS;
pub use binding_decisions::install_scalar_guard_arg_sites;
pub(crate) use binding_decisions::{
    begin_body_probes, end_body_probes, note_analysis_query, reset_body_probes, start_guard_query_log,
    take_guard_query_log, without_guard_query_log, BodyProbes,
};
#[cfg(test)]
pub(crate) use binding_decisions::call_has_scalar_guard_arg;
pub(crate) use return_boundaries::{ReturnBoundaryFacts, with_return_boundary_facts, active_return_boundary_checks_source, active_scalar_return_needs_guard, active_return_boundary_releases_refused_value};
pub use output::with_hosted_output;
pub(crate) use control::expr_has_side_effects;

/// Returns true when evaluating `expr` can raise a catchable error or has an observable effect,
/// so a caller holding a half-built owner across it must keep that owner reachable from unwinding.
pub(crate) fn expr_may_throw(expr: &crate::parser::ast::Expr) -> bool {
    let effect = effects::expr_effect(expr);
    effect.may_throw || effect.has_side_effects
}

/// Returns true when running `user` (the statements of `program` that are not prelude declarations)
/// can raise a catchable error, judged with the callable summaries of the whole `program`, the same
/// facts the dead-code passes use to drop a `catch` that nothing can reach.
pub(crate) fn block_may_raise(program: &[crate::parser::ast::Stmt], user: &[crate::parser::ast::Stmt]) -> bool {
    let analysis = CallableEffectAnalysis::from_program(program);
    with_callable_effect_analysis(&analysis, || effects::block_may_throw(user))
}

#[cfg(test)]
mod tests;

thread_local! {
    static ACTIVE_FUNCTION_EFFECTS: RefCell<Option<FunctionEffectLookup>> = const { RefCell::new(None) };
    static ACTIVE_STATIC_METHOD_EFFECTS: RefCell<Option<Rc<HashMap<String, Effect>>>> = const { RefCell::new(None) };
    static ACTIVE_INSTANCE_METHOD_EFFECTS: RefCell<Option<Rc<HashMap<String, Effect>>>> = const { RefCell::new(None) };
    static ACTIVE_INSTANCE_DISPATCH_METADATA: RefCell<Option<Rc<InstanceDispatchMetadata>>> = const { RefCell::new(None) };
    static ACTIVE_CLASS_EFFECT_CONTEXT: RefCell<Option<ClassEffectContext>> = const { RefCell::new(None) };
    static ACTIVE_CALLABLE_ALIAS_EFFECTS: RefCell<Option<HashMap<String, Effect>>> = const { RefCell::new(None) };
    static ACTIVE_FOLD_TARGET: RefCell<Option<Target>> = const { RefCell::new(None) };
    static ACTIVE_FOLD_USER_FUNCTIONS: RefCell<Option<HashSet<String>>> = const { RefCell::new(None) };
    static ACTIVE_TARGET_GUARD_CONDITION: RefCell<bool> = const { RefCell::new(false) };
    static ACTIVE_DEPRECATION_READING_CONSTANTS: RefCell<Option<Rc<HashSet<String>>>> = const { RefCell::new(None) };
    static ACTIVE_DECLARED_CONSTANT_NAMES: RefCell<Option<Rc<HashSet<String>>>> = const { RefCell::new(None) };
}

/// Reports whether reading `Receiver::name` can only fail at run time because the compiled
/// program declares no class constant or enum case called `name` (php raises `Error: Undefined
/// constant` when the read executes, so the read is not a pure expression). A named receiver
/// counts only when the program declares that class; builtin classes are never flagged.
pub(in crate::optimize) fn class_constant_is_undeclared(class_key: Option<&str>, name: &str) -> bool {
    ACTIVE_DECLARED_CONSTANT_NAMES.with(|slot| {
        slot.borrow().as_ref().is_some_and(|names| {
            !names.contains(name)
                && class_key.is_none_or(|class| names.contains(&format!("\0class:{}", class.trim_start_matches('\\').to_ascii_lowercase())))
        })
    })
}

/// Reports whether a user class constant named `name` may read a deprecated constant when it is
/// first evaluated, so a read of it raises `E_DEPRECATED` and is not a pure expression.
pub(in crate::optimize) fn class_constant_may_deprecate(name: &str) -> bool {
    ACTIVE_DEPRECATION_READING_CONSTANTS.with(|slot| slot.borrow().as_ref().is_some_and(|names| names.contains(name)))
}

/// Borrows the active function-effect summary without cloning its whole map.
pub(in crate::optimize) fn with_active_function_effects<R>(
    f: impl FnOnce(Option<&FunctionEffectLookup>) -> R,
) -> R {
    ACTIVE_FUNCTION_EFFECTS.with(|slot| f(slot.borrow().as_ref()))
}

/// Borrows the active static-method summary without cloning its whole map.
pub(in crate::optimize) fn with_active_static_method_effects<R>(
    f: impl FnOnce(Option<&HashMap<String, Effect>>) -> R,
) -> R {
    ACTIVE_STATIC_METHOD_EFFECTS.with(|slot| f(slot.borrow().as_deref()))
}

/// Borrows the active instance-method summary without cloning its whole map.
pub(in crate::optimize) fn with_active_instance_method_effects<R>(
    f: impl FnOnce(Option<&HashMap<String, Effect>>) -> R,
) -> R {
    ACTIVE_INSTANCE_METHOD_EFFECTS.with(|slot| f(slot.borrow().as_deref()))
}

/// Borrows the active instance-dispatch metadata without cloning it.
pub(in crate::optimize) fn with_active_instance_dispatch_metadata<R>(
    f: impl FnOnce(Option<&InstanceDispatchMetadata>) -> R,
) -> R {
    ACTIVE_INSTANCE_DISPATCH_METADATA.with(|slot| f(slot.borrow().as_deref()))
}

/// Folds constant expressions to their compile-time values.
///
/// Also gives a CLI program the superglobals PHP's CLI SAPI would already have
/// created. That is not folding, and it rides here for a reason spelled out in
/// `superglobals::COMPILING_FOR_WEB`: this function is the last phase every one of
/// the thirteen hand-rolled pipelines calls before the checker, so a semantic pass
/// placed here cannot be forgotten by one of them. It runs FIRST so the literal it
/// prepends folds like any other.
pub fn fold_constants(program: Program) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        let program = crate::superglobals::seed_cli_populated_superglobals(program);
        with_known_class_constants(program, |program| {
            fold_block(program)
        })
    })
}

/// Folds one standalone constant expression without adding program-level runtime metadata.
///
/// Trait composition uses this to compare declarations by their resolved
/// compile-time value rather than by raw expression syntax.
pub(crate) fn fold_constant_expression(expr: Expr) -> Expr {
    fold_expr(expr)
}

/// Folds constants whose values or builtin availability depend on the compile target.
///
/// This variant is used before type checking so portable `PHP_OS[_FAMILY]` and
/// `function_exists()` guards can remove branches containing target-unavailable builtins.
pub fn fold_constants_for_target(program: Program, target: Target) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        let signatures = collect_by_ref_signatures(&program);
        with_fresh_reference_volatile(|| {
            with_by_ref_signatures(signatures, || ACTIVE_FOLD_TARGET.with(|slot| {
                let previous = slot.replace(Some(target));
                let user_functions = collect_top_level_user_functions(&program);
                let previous_functions =
                    ACTIVE_FOLD_USER_FUNCTIONS.with(|functions| functions.replace(Some(user_functions)));
                let folded = flatten_file_scope_synthetic_blocks(fold_constants(program));
                // A target guard can turn a conditional polyfill declaration into an unconditional
                // declaration. Refresh the inventory so later probes see the retained function.
                // Avoid `fold_constants` here, which would seed CLI superglobals twice.
                let materialized_functions = collect_top_level_user_functions(&folded);
                ACTIVE_FOLD_USER_FUNCTIONS
                    .with(|functions| functions.replace(Some(materialized_functions)));
                let folded = namespace_fallbacks::fold_after_pruning(folded);
                ACTIVE_FOLD_USER_FUNCTIONS.with(|functions| functions.replace(previous_functions));
                slot.replace(previous);
                folded
            }))
        })
    })
}

/// Splices file-scope `Synthetic` blocks into their parent statement list.
///
/// Folding replaces an `if` whose condition the target decides with a `Synthetic` block of the
/// taken branch. At file scope that block is unconditional code, so a declaration in it IS a
/// file-scope declaration, but the declaration passes and the checker only collect direct
/// file-scope (and namespace-block) statements, and `conditional_classes` lifts only out of
/// conditional branches. Polyfills are written exactly this way:
/// `if (\PHP_VERSION_ID < 80600) { enum SortDirection { ... } }` vanished, so Laravel's
/// `orderBy($column, $direction = SortDirection::Ascending)` reached through Eloquent's dynamic
/// forwarding had no enum to materialize and killed `/api/posts`. A block has no scope of its
/// own, so splicing it changes nothing else; function and class bodies are left alone.
///
/// Only a block that DECLARES something is spliced. The parser builds `Synthetic` groups of its
/// own, and lowering recognizes them by shape: `C::$items[0][] = 3` is a read/push/write-back
/// group that `try_lower_array_root` fuses into one for-write fetch (false-to-array conversion,
/// autovivification, a shared bucket detached). Spliced, the three statements lowered one by one,
/// the push went to a detached copy, and file-scope code silently dropped the write.
fn flatten_file_scope_synthetic_blocks(program: Program) -> Program {
    let mut out = Vec::with_capacity(program.len());
    for mut stmt in program {
        match stmt.kind {
            StmtKind::Synthetic(body) if body.iter().any(declares_at_file_scope) => {
                out.extend(flatten_file_scope_synthetic_blocks(body))
            }
            StmtKind::NamespaceBlock { name, body } => {
                stmt.kind = StmtKind::NamespaceBlock {
                    name,
                    body: flatten_file_scope_synthetic_blocks(body),
                };
                out.push(stmt);
            }
            kind => {
                stmt.kind = kind;
                out.push(stmt);
            }
        }
    }
    out
}

/// Returns whether a statement, or a `Synthetic` block it opens, declares a file-scope symbol
/// that the declaration passes collect only from direct file-scope statements.
fn declares_at_file_scope(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Synthetic(body) => body.iter().any(declares_at_file_scope),
        StmtKind::FunctionDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::ConstDecl { .. }
        | StmtKind::ClassDecl { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::TraitDecl { .. }
        | StmtKind::ClassLikeActivate { .. }
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::NamespaceBlock { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => true,
        _ => false,
    }
}

/// Borrows the target selected for the current constant-folding pass.
pub(in crate::optimize) fn active_fold_target() -> Option<Target> {
    ACTIVE_FOLD_TARGET.with(|slot| *slot.borrow())
}

/// Returns whether the target-folding program declares a top-level function with this name.
pub(in crate::optimize) fn active_fold_user_function_exists(name: &str) -> bool {
    let key = php_symbol_key(name);
    ACTIVE_FOLD_USER_FUNCTIONS.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|functions| functions.contains(&key))
    })
}

/// Returns whether constant folding is currently evaluating a target-dependent guard condition.
pub(in crate::optimize) fn active_target_guard_condition() -> bool {
    ACTIVE_TARGET_GUARD_CONDITION.with(|slot| *slot.borrow())
}

/// Folds an `if` condition while marking literal target guards as safe for eager availability folds.
pub(in crate::optimize) fn fold_condition_expr(expr: Expr) -> Expr {
    if active_fold_target().is_none() || !target_dependent_condition(&expr) {
        return fold_expr(expr);
    }
    ACTIVE_TARGET_GUARD_CONDITION.with(|slot| {
        let previous = slot.replace(true);
        let folded = fold_expr(expr);
        slot.replace(previous);
        folded
    })
}

/// Collects unconditional user functions that can shadow a builtin during `function_exists()`.
fn collect_top_level_user_functions(program: &[Stmt]) -> HashSet<String> {
    let mut functions = HashSet::default();
    collect_top_level_user_functions_from_block(program, &mut functions);
    functions
}

/// Walks declaration-transparent compiler wrappers without treating conditional PHP blocks as eager.
fn collect_top_level_user_functions_from_block(
    program: &[Stmt],
    functions: &mut HashSet<String>,
) {
    for stmt in program {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. } | StmtKind::FunctionVariantGroup { name, .. } => {
                functions.insert(php_symbol_key(name));
            }
            StmtKind::Synthetic(body)
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. } => {
                collect_top_level_user_functions_from_block(body, functions);
            }
            _ => {}
        }
    }
}

/// Propagates scalar constants across statements and control flow.
///
/// `mixed_storage_locals` comes from `CheckResult::mixed_storage_local_names()`. It is a REQUIRED
/// argument for the same reason `eliminate_dead_code`'s span set is: a caller that silently passed
/// an empty set would re-enable substitution on a local the checker boxed, and the divergence
/// surfaces as a compiler PANIC inside a checked builtin's lowering — nothing a reader would trace
/// back to this call. The test tree shadows this with a no-set wrapper for hand-built ASTs.
/// `buffer_read_sites` comes from `CheckResult::buffer_read_sites` and preserves unrelated
/// global facts across native buffer reads without suppressing operand effects or bounds failures.
#[allow(dead_code)] // public test/support API; the compiler binary uses PostTypecheckOptimizer directly.
pub fn propagate_constants(
    program: Program,
    mixed_storage_locals: HashSet<String>,
    buffer_read_sites: HashSet<Span>,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        PostTypecheckOptimizer::new(&program).propagate(program, mixed_storage_locals, buffer_read_sites)
    })
}

/// Normalizes control flow structures (ifs, switches, try/catch) for easier optimization.
///
/// `binding_decision_spans` is `CheckResult::local_binding_decision_spans()`, required for the same
/// reason `eliminate_dead_code`'s is: this phase runs the single-case switch rewrite, which CLONES
/// the default body into both branches of the synthesized `if`, and a caller that silently passed
/// an empty set would let that clone hand one span-keyed checker decision to two statements.
#[allow(dead_code)] // public test/support API; the compiler binary uses PostTypecheckOptimizer directly.
pub fn normalize_control_flow(program: Program, binding_decision_spans: HashSet<Span>) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        PostTypecheckOptimizer::new(&program).normalize(program, binding_decision_spans)
    })
}

/// Prunes branches with constant conditions that cannot be reached.
///
/// `binding_decision_spans` is required here for the same reason as in `normalize_control_flow`:
/// both phases run `control::prune_switch_stmt`, whose single-case rewrite clones statements.
#[allow(dead_code)] // public test/support API; the compiler binary uses PostTypecheckOptimizer directly.
pub fn prune_constant_control_flow(
    program: Program,
    binding_decision_spans: HashSet<Span>,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        PostTypecheckOptimizer::new(&program).prune(program, binding_decision_spans)
    })
}

/// A fact the propagation environment records for a local variable.
#[derive(Debug, Clone, PartialEq)]
enum PropagatedValue {
    /// An immutable scalar constant, substitutable at variable reads.
    Scalar(ScalarValue),
    /// A qualifying array literal (all keys and values scalar literals, size
    /// capped). Never substituted at plain variable reads — only consumed by
    /// array-access folding. Sound to copy on `$b = $a` because PHP array
    /// assignment has value semantics (COW).
    ArrayLit(Expr),
}

impl PropagatedValue {
    /// Returns the scalar payload, if this fact is a scalar constant.
    fn as_scalar(&self) -> Option<&ScalarValue> {
        match self {
            PropagatedValue::Scalar(value) => Some(value),
            PropagatedValue::ArrayLit(_) => None,
        }
    }

    /// Returns whether two facts denote the *same constant*, i.e. whether merging control-flow
    /// paths that carry them can substitute either one without changing program output.
    ///
    /// Stricter than `PartialEq` for floats: `0.0` and `-0.0` compare equal under IEEE but
    /// `echo` prints `0` and `-0`, so a merge that unified them would change the program.
    fn same_constant(&self, other: &Self) -> bool {
        match (self, other) {
            (PropagatedValue::Scalar(left), PropagatedValue::Scalar(right)) => {
                left.same_constant(right)
            }
            (PropagatedValue::ArrayLit(left), PropagatedValue::ArrayLit(right)) => {
                same_array_literal_fact(left, right)
            }
            _ => false,
        }
    }
}

/// Returns whether two array-literal facts hold identical constants.
///
/// `assigned_array_fact` only produces literals whose keys and values are scalar literals, so
/// the comparison walks them through `ScalarValue::same_constant` and keeps signed zeros apart.
/// Anything that is not one of those two literal shapes falls back to structural equality.
fn same_array_literal_fact(left: &Expr, right: &Expr) -> bool {
    /// Compares two scalar-literal expressions by constant identity.
    fn same_scalar(left: &Expr, right: &Expr) -> bool {
        match (scalar_value(left), scalar_value(right)) {
            (Some(left), Some(right)) => left.same_constant(&right),
            _ => left == right,
        }
    }

    match (&left.kind, &right.kind) {
        (ExprKind::ArrayLiteral(left), ExprKind::ArrayLiteral(right)) => {
            left.len() == right.len()
                && left.iter().zip(right).all(|(left, right)| same_scalar(left, right))
        }
        (ExprKind::ArrayLiteralAssoc(left), ExprKind::ArrayLiteralAssoc(right)) => {
            left.len() == right.len()
                && left.iter().zip(right).all(|((left_key, left_value), (right_key, right_value))| {
                    same_scalar(left_key, right_key) && same_scalar(left_value, right_value)
                })
        }
        _ => left == right,
    }
}

/// Maps local names to propagated facts during constant propagation.
type ConstantEnv = HashMap<String, PropagatedValue>;

/// Owns one conservative whole-program callable-effect analysis for all
/// post-typecheck AST passes. Reusing the summary is sound because these
/// passes only remove or simplify behavior, so the pre-pass effect summary is
/// an over-approximation for every later pass.
pub struct PostTypecheckOptimizer {
    callable_effects: CallableEffectAnalysis,
    by_ref_signatures: ByRefSignatures,
    exception_flow: Rc<ExceptionFlowAnalysis>,
    /// `CheckResult::scalar_guard_arg_sites`, installed around the analyses and every phase so a
    /// call that can reject a `mixed` argument stays `may_throw`. `None` (the AST-only
    /// constructor) keeps whatever set the caller installed.
    scalar_guard_arg_sites: Option<HashSet<Span>>,
}

impl PostTypecheckOptimizer {
    /// Builds the reusable analysis from the program entering post-typecheck optimization.
    pub fn new(program: &Program) -> Self {
        Self::new_with_optional_type_metadata(program, None, None)
    }

    /// Builds the reusable analysis from a checked program, with every call-site fact the checker
    /// recorded about calls that can raise a `TypeError` (`CheckResult::scalar_guard_arg_sites`
    /// and `CheckResult::binding_type_error_sites`).
    pub fn new_with_check_result(
        program: &Program,
        check: &crate::types::CheckResult,
    ) -> Self {
        let sites: HashSet<Span> = check
            .scalar_guard_arg_sites
            .union(&check.binding_type_error_sites)
            .copied()
            .collect();
        Self::new_with_type_metadata(
            program,
            &check.functions,
            &check.classes,
            &check.interfaces,
            &sites,
        )
    }

    /// Builds reusable analyses with checker function signatures and canonical type hierarchy.
    ///
    /// `scalar_guard_arg_sites` is `CheckResult::scalar_guard_arg_sites` (callers that hold the
    /// whole check result pass its `binding_type_error_sites` unioned in, as
    /// [`Self::new_with_check_result`] does). It is REQUIRED, like the phases' span sets: a
    /// caller that left it out would let a pure callee's guarded call (and a `catch (TypeError)`
    /// around it) be removed.
    pub fn new_with_type_metadata(
        program: &Program,
        functions: &HashMap<String, crate::types::FunctionSig>,
        classes: &crate::fast_hash::FastMap<String, crate::types::ClassInfo>,
        interfaces: &HashMap<String, crate::types::InterfaceInfo>,
        scalar_guard_arg_sites: &HashSet<Span>,
    ) -> Self {
        Self::new_with_optional_type_metadata(
            program,
            Some((functions, classes, interfaces)),
            Some(scalar_guard_arg_sites.clone()),
        )
    }

    /// Builds callable and exception analyses, optionally using authoritative checker metadata.
    ///
    /// Both public constructors funnel through here, and every analysis walks the whole program,
    /// so it runs under `crate::compiler_stack::with_compiler_stack` like the four phases below:
    /// an embedder driving the optimizer without the CLI's wrapper gets the same stack budget
    /// (issue #1149).
    fn new_with_optional_type_metadata(
        program: &Program,
        type_metadata: Option<(
            &HashMap<String, crate::types::FunctionSig>,
            &crate::fast_hash::FastMap<String, crate::types::ClassInfo>,
            &HashMap<String, crate::types::InterfaceInfo>,
        )>,
        scalar_guard_arg_sites: Option<HashSet<Span>>,
    ) -> Self {
        crate::compiler_stack::with_compiler_stack(|| {
            binding_decisions::with_scalar_guard_arg_sites(scalar_guard_arg_sites.as_ref(), || {
                let callable_effects = CallableEffectAnalysis::from_program(program);
                let exception_flow = with_callable_effect_analysis(&callable_effects, || {
                    // The sites double as the exception-flow analysis's per-call-site record of
                    // bindings php can reject with a `TypeError`, so a `catch (TypeError)` around
                    // such a call survives even where the callee itself is pure.
                    Rc::new(ExceptionFlowAnalysis::from_program_with_binding_sites(
                        program,
                        type_metadata,
                        scalar_guard_arg_sites.iter().flatten().copied().collect(),
                    ))
                });
                Self {
                    callable_effects,
                    by_ref_signatures: collect_by_ref_signatures(program),
                    exception_flow,
                    scalar_guard_arg_sites: scalar_guard_arg_sites.clone(),
                }
            })
        })
    }

    /// Runs one phase with this optimizer's scalar-guard argument sites installed.
    fn with_guard_sites<R>(&self, f: impl FnOnce() -> R) -> R {
        binding_decisions::with_scalar_guard_arg_sites(self.scalar_guard_arg_sites.as_ref(), f)
    }

    /// Propagates constants while using the shared callable-effect summary.
    ///
    /// `mixed_storage_locals` is `CheckResult::mixed_storage_local_names()`: the locals the
    /// checker's pre-scan compiled as boxed `mixed` frame storage. It is a REQUIRED argument for
    /// the same reason `eliminate_dead_code`'s span set is — a caller that silently passed an
    /// empty set would re-enable substitution on a boxed local, and the divergence surfaces as a
    /// compiler PANIC in a checked builtin's fast path rather than as anything a reader would
    /// connect back to this call.
    /// `buffer_read_sites` carries checker proofs that indexing cannot invoke a warning handler.
    ///
    /// Runs under `crate::compiler_stack::with_compiler_stack`, as do `prune`, `normalize` and
    /// `eliminate_dead_code`: the CLI pipeline calls these methods directly, so an embedder doing
    /// the same must get the budget from the method itself rather than from `main` (issue #1149).
    pub fn propagate(
        &self,
        program: Program,
        mixed_storage_locals: HashSet<String>,
        buffer_read_sites: HashSet<Span>,
    ) -> Program {
        crate::compiler_stack::with_compiler_stack(|| {
            self.with_guard_sites(|| {
                self.propagate_on_compiler_stack(program, mixed_storage_locals, buffer_read_sites)
            })
        })
    }

    /// The body of [`Self::propagate`], run on the stack `with_compiler_stack` sized.
    fn propagate_on_compiler_stack(
        &self,
        program: Program,
        mixed_storage_locals: HashSet<String>,
        buffer_read_sites: HashSet<Span>,
    ) -> Program {
        reset_reference_volatile();
        // Request superglobals are writable from any scope under `--web`, so they
        // can never carry propagated facts.
        for name in crate::superglobals::SUPERGLOBALS {
            mark_reference_volatile(name);
        }
        // `$GLOBALS['x']` and `$x` can name one slot, so neither spelling may retain a propagated
        // scalar fact across a write through the other spelling.
        for key in crate::ast_usage::collect(&program).globals_keys {
            mark_reference_volatile(&crate::globals_array::alias_name(&key));
            mark_reference_volatile(&key);
        }
        // Install the callable effect summaries and by-ref signatures so calls to
        // known-pure user callables stop clearing the environment. Substitution
        // into by-ref argument positions is masked by `propagate_args`, which
        // keeps those arguments lvalues.
        with_mixed_storage_locals(mixed_storage_locals, || {
            with_callable_effect_analysis(&self.callable_effects, || {
                with_by_ref_signatures(self.by_ref_signatures.clone(), || {
                    binding_decisions::with_buffer_read_sites(buffer_read_sites, || {
                        propagate_block(program, HashMap::default()).0
                    })
                })
            })
        })
    }

    /// Normalizes control flow using the shared callable-effect and exception-flow summaries.
    ///
    /// Takes the same `binding_decision_spans` as `eliminate_dead_code` because this phase is the
    /// SECOND cloning pass: `control::prune_switch_stmt` rewrites a single-case switch on a
    /// non-scalar subject into an `if`, and the default body is materialized into BOTH branches
    /// with its original spans. The spans let that rewrite veto itself; see
    /// `control::switch::single_case_rewrite_would_clone_a_decision`.
    pub fn normalize(&self, program: Program, binding_decision_spans: HashSet<Span>) -> Program {
        crate::compiler_stack::with_compiler_stack(|| self.with_guard_sites(|| {
            with_local_binding_decision_spans(binding_decision_spans, || {
                with_callable_effect_analysis(&self.callable_effects, || {
                    with_exception_flow_analysis(&self.exception_flow, || prune_block(program))
                })
            })
        }))
    }

    /// Prunes constant branches using the shared callable-effect and exception-flow summaries.
    ///
    /// Installs `binding_decision_spans` for the same reason `normalize` does — the two phases run
    /// the same `prune_block`, so the cloning switch rewrite is reachable from both.
    pub fn prune(&self, program: Program, binding_decision_spans: HashSet<Span>) -> Program {
        crate::compiler_stack::with_compiler_stack(|| self.with_guard_sites(|| {
            with_local_binding_decision_spans(binding_decision_spans, || {
                with_callable_effect_analysis(&self.callable_effects, || {
                    with_exception_flow_analysis(&self.exception_flow, || prune_block(program))
                })
            })
        }))
    }

    /// Eliminates dead code using the shared callable-effect summary.
    ///
    /// `binding_decision_spans` is the union of the checker's three span-keyed local-binding
    /// decision maps — `CheckResult::local_bind_kill_sites`, `local_retype_sites` and
    /// `mixed_storage_store_sites`. A clone carries the original's span, so NO post-typecheck pass
    /// may duplicate a node carrying one: it would hand a single checker decision to two syntactic
    /// sites. DCE's tail-sinking is one of the two passes that clone (the single-case switch
    /// rewrite reached from `normalize`/`prune` is the other); passing the spans in lets it keep
    /// those statements singular. See `control::binding_decisions`.
    ///
    /// `branch_boxed_store_sites` is `CheckResult::branch_boxed_store_sites`: the stores that box
    /// a local on one path of a branch only. Tail-sinking gives such a branch no tail, because
    /// the tail was checked against the joined `mixed` type and the path that skips the store
    /// still holds a concrete value. Required for the same reason as the spans: a driver that
    /// left it out would lower `strlen($m)` against a capture array and panic the compiler.
    pub fn eliminate_dead_code(
        &self,
        program: Program,
        binding_decision_spans: HashSet<Span>,
        branch_boxed_store_sites: HashSet<Span>,
    ) -> Program {
        crate::compiler_stack::with_compiler_stack(|| self.with_guard_sites(|| {
            with_local_binding_decision_spans(binding_decision_spans, || {
                binding_decisions::with_branch_boxed_store_sites(branch_boxed_store_sites, || {
                    with_callable_effect_analysis(&self.callable_effects, || {
                        with_exception_flow_analysis(&self.exception_flow, || {
                            with_by_ref_signatures(self.by_ref_signatures.clone(), || {
                                dce_block(program)
                            })
                        })
                    })
                })
            })
        }))
    }
}

/// Eliminates dead code for this module.
///
/// `binding_decision_spans` comes from `CheckResult::local_binding_decision_spans`. It is a
/// REQUIRED argument rather than a default: a caller that silently passed an empty set would
/// re-enable the tail-sinking clone of a decision-carrying statement, and the divergence would be
/// invisible until the resulting program printed the wrong answer.
#[allow(dead_code)] // public test/support API; the compiler binary uses PostTypecheckOptimizer directly.
pub fn eliminate_dead_code(
    program: Program,
    binding_decision_spans: HashSet<Span>,
    branch_boxed_store_sites: HashSet<Span>,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        PostTypecheckOptimizer::new(&program)
            .eliminate_dead_code(program, binding_decision_spans, branch_boxed_store_sites)
    })
}

/// Returns true when the named builtin can invoke user code through a callback
/// argument. Such builtins inherit the callback's powers: they can write globals
/// and mutate any argument reachable through the callback's by-ref parameters.
fn builtin_invokes_callbacks(name: &str) -> bool {
    crate::builtins::registry::lookup(name).is_some_and(|definition| {
        !crate::builtins::registry::callback_parameter_indices(definition).is_empty()
    })
}

/// Effect describes whether a callable or expression has observable runtime behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Effect {
    has_side_effects: bool,
    may_throw: bool,
    /// True when the callable/expression can write PHP global storage
    /// (`global`-bound variables). Consumed by constant propagation to decide
    /// whether a call can rewrite top-level locals; deliberately excluded from
    /// `is_observable` so DCE and pruning decisions are unchanged.
    writes_globals: bool,
}

impl Effect {
    /// Pure effect: no side effects and cannot throw.
    const PURE: Self = Self {
        has_side_effects: false,
        may_throw: false,
        writes_globals: false,
    };

    /// Converts shared EIR effect metadata into the AST optimizer's coarse safety model.
    fn from_eir(effects: crate::ir::Effects) -> Self {
        let mut effect = Self {
            has_side_effects: effects.intersects(
                crate::ir::Effects::WRITES_LOCAL
                    | crate::ir::Effects::WRITES_HEAP
                    | crate::ir::Effects::WRITES_GLOBAL
                    | crate::ir::Effects::WRITES_FS
                    | crate::ir::Effects::WRITES_PROCESS
                    | crate::ir::Effects::OUTPUT
                    | crate::ir::Effects::REFCOUNT_OP,
            ),
            may_throw: effects.intersects(crate::ir::Effects::MAY_THROW | crate::ir::Effects::MAY_WARN),
            writes_globals: effects.intersects(crate::ir::Effects::WRITES_GLOBAL | crate::ir::Effects::MAY_WARN),
        };
        if effects.intersects(
            crate::ir::Effects::READS_FS
                | crate::ir::Effects::READS_PROCESS
                | crate::ir::Effects::MAY_FATAL
                | crate::ir::Effects::MAY_WARN
                | crate::ir::Effects::MAY_DEOPT,
        ) {
            effect.has_side_effects = true;
        }
        effect
    }

    /// Marks this effect as having side effects.
    fn with_side_effects(mut self) -> Self {
        self.has_side_effects = true;
        self
    }

    /// Marks this effect as possibly throwing.
    fn with_may_throw(mut self) -> Self {
        self.may_throw = true;
        self
    }

    /// Clears the throw bit after a statically known argument proves the guard unreachable.
    fn without_may_throw(mut self) -> Self {
        self.may_throw = false;
        self
    }

    /// Marks this effect as possibly writing PHP global storage.
    fn with_writes_globals(mut self) -> Self {
        self.writes_globals = true;
        self
    }

    /// Combines two effects. The result is observable if either operand is observable.
    fn combine(self, other: Self) -> Self {
        Self {
            has_side_effects: self.has_side_effects || other.has_side_effects,
            may_throw: self.may_throw || other.may_throw,
            writes_globals: self.writes_globals || other.writes_globals,
        }
    }

    /// Returns true if this effect has side effects or may throw.
    fn is_observable(self) -> bool {
        self.has_side_effects || self.may_throw
    }
}

/// Carries lexical class resolution context for method and property effect analysis.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ClassEffectContext {
    class_name: String,
    parent_name: Option<String>,
}

/// Class-level facts needed to resolve no-interpreter instance dispatch and property reads.
#[derive(Clone, Debug, Default)]
struct InstanceClassMetadata {
    parent_name: Option<String>,
    is_abstract: bool,
    is_final: bool,
    has_trait_uses: bool,
    private_methods: HashSet<String>,
    final_methods: HashSet<String>,
    method_visibilities: HashMap<String, crate::parser::ast::Visibility>,
    properties: HashMap<String, PropertyReadMetadata>,
    has_magic_get: bool,
}

/// Declared property facts that determine whether a direct read can throw or invoke user code.
#[derive(Clone, Debug)]
struct PropertyReadMetadata {
    declaring_class: String,
    visibility: crate::parser::ast::Visibility,
    typed: bool,
    hooked: bool,
}

/// No-interpreter class hierarchy and member facts installed during effect analysis.
#[derive(Clone, Debug, Default)]
struct InstanceDispatchMetadata {
    classes: HashMap<String, InstanceClassMetadata>,
    /// Internal value classes can allocate or throw when arithmetic receives object operands.
    has_internal_object_operators: bool,
    /// True when AST-level `eval()` can add subclasses beyond the declared hierarchy.
    has_dynamic_class_barrier: bool,
}

/// Holds the body and call-boundary metadata for a function during effect analysis.
#[derive(Clone, Debug)]
struct FunctionEffectBody<'a> {
    body: &'a [Stmt],
    declared_never: bool,
    implicit_return_may_throw: bool,
    parameter_guard_may_throw: bool,
    has_typed_parameters: bool,
    reference_parameters: HashSet<String>,
    return_boundary: Rc<ReturnBoundaryFacts>,
}

/// Holds the body, class context, and call-boundary metadata for a method during effect analysis.
#[derive(Clone, Debug)]
struct StaticMethodBody<'a> {
    context: ClassEffectContext,
    body: &'a [Stmt],
    declared_never: bool,
    implicit_return_may_throw: bool,
    parameter_guard_may_throw: bool,
    has_typed_parameters: bool,
    reference_parameters: HashSet<String>,
    return_boundary: Rc<ReturnBoundaryFacts>,
}

/// Holds callable summaries and dispatch metadata shared by optimizer passes.
#[derive(Clone)]
struct CallableEffectAnalysis {
    /// User class constant names whose initializer reads a deprecated constant.
    deprecation_reading_constants: Rc<HashSet<String>>,
    /// Every user class constant and enum case name, plus a marker per declared class name.
    declared_constant_names: Rc<HashSet<String>>,
    function_effects: FunctionEffectLookup,
    static_method_effects: Rc<HashMap<String, Effect>>,
    instance_method_effects: Rc<HashMap<String, Effect>>,
    instance_dispatch_metadata: Rc<InstanceDispatchMetadata>,
}

/// Counts the keys whose value differs between two summary maps, including keys present in one.
fn differing_entries<V: PartialEq>(left: &HashMap<String, V>, right: &HashMap<String, V>) -> usize {
    let changed = left.iter().filter(|(key, value)| right.get(*key) != Some(*value)).count();
    changed + right.keys().filter(|key| !left.contains_key(*key)).count()
}

impl CallableEffectAnalysis {
    /// Counts the function, static-method and instance-method summaries that differ from `other`.
    fn differing_summaries(&self, other: &Self) -> usize {
        self.function_effects.differing_entries(&other.function_effects)
            + differing_entries(&self.static_method_effects, &other.static_method_effects)
            + differing_entries(&self.instance_method_effects, &other.instance_method_effects)
    }

    /// Computes the conservative callable summaries once for a post-typecheck program.
    fn from_program(program: &[Stmt]) -> Self {
        let (function_effects, static_method_effects, instance_method_effects) =
            compute_program_callable_effects(program);
        Self {
            deprecation_reading_constants: Rc::new(effects::deprecation_reading_class_constants(program)),
            declared_constant_names: Rc::new(effects::declared_class_constant_names(program)),
            function_effects: FunctionEffectLookup::new(function_effects, Rc::new(
                return_boundaries::collect_return_boundaries(program).into_iter()
                    .map(|(name, facts)| (name, facts.declared_result())).collect())),
            static_method_effects,
            instance_method_effects,
            instance_dispatch_metadata: Rc::new(collect_instance_dispatch_metadata(program)),
        }
    }
}

/// Installs function, static method, instance method, and class-dispatch summaries for the
/// closure's duration, then restores the previous state.
fn with_callable_effect_analysis<R>(
    analysis: &CallableEffectAnalysis,
    f: impl FnOnce() -> R,
) -> R {
    ACTIVE_FUNCTION_EFFECTS.with(|function_slot| {
        ACTIVE_STATIC_METHOD_EFFECTS.with(|static_slot| {
            ACTIVE_INSTANCE_METHOD_EFFECTS.with(|instance_slot| {
                ACTIVE_INSTANCE_DISPATCH_METADATA.with(|metadata_slot| {
                    let previous_functions =
                        function_slot.replace(Some(analysis.function_effects.clone()));
                    let previous_static_methods =
                        static_slot.replace(Some(Rc::clone(&analysis.static_method_effects)));
                    let previous_instance_methods =
                        instance_slot.replace(Some(Rc::clone(&analysis.instance_method_effects)));
                    let previous_metadata = metadata_slot
                        .replace(Some(Rc::clone(&analysis.instance_dispatch_metadata)));
                    let previous_constants = ACTIVE_DEPRECATION_READING_CONSTANTS
                        .with(|slot| slot.replace(Some(Rc::clone(&analysis.deprecation_reading_constants))));
                    let previous_declared = ACTIVE_DECLARED_CONSTANT_NAMES
                        .with(|slot| slot.replace(Some(Rc::clone(&analysis.declared_constant_names))));
                    let result = f();
                    ACTIVE_DECLARED_CONSTANT_NAMES.with(|slot| slot.replace(previous_declared));
                    ACTIVE_DEPRECATION_READING_CONSTANTS.with(|slot| slot.replace(previous_constants));
                    metadata_slot.replace(previous_metadata);
                    instance_slot.replace(previous_instance_methods);
                    static_slot.replace(previous_static_methods);
                    function_slot.replace(previous_functions);
                    result
                })
            })
        })
    })
}

/// Installs one-off callable summaries for focused optimizer tests and helpers.
#[cfg(test)]
fn with_callable_effects<R>(
    function_effects: HashMap<String, Effect>,
    static_method_effects: HashMap<String, Effect>,
    instance_method_effects: HashMap<String, Effect>,
    instance_dispatch_metadata: InstanceDispatchMetadata,
    f: impl FnOnce() -> R,
) -> R {
    let analysis = CallableEffectAnalysis {
        deprecation_reading_constants: Rc::new(HashSet::default()),
        declared_constant_names: Rc::new(HashSet::default()),
        function_effects: FunctionEffectLookup::new(Rc::new(function_effects), Rc::new(HashMap::default())),
        static_method_effects: Rc::new(static_method_effects),
        instance_method_effects: Rc::new(instance_method_effects),
        instance_dispatch_metadata: Rc::new(instance_dispatch_metadata),
    };
    with_callable_effect_analysis(&analysis, f)
}

/// Installs a class effect context for instance dispatch analysis, then restores it.
fn with_class_effect_context<R>(context: Option<ClassEffectContext>, f: impl FnOnce() -> R) -> R {
    ACTIVE_CLASS_EFFECT_CONTEXT.with(|slot| {
        let previous = slot.replace(context);
        let result = f();
        slot.replace(previous);
        result
    })
}

/// Installs callable alias effects for the closure's duration, then restores the previous map.
fn with_callable_alias_effects<R>(
    alias_effects: HashMap<String, Effect>,
    f: impl FnOnce() -> R,
) -> R {
    ACTIVE_CALLABLE_ALIAS_EFFECTS.with(|slot| {
        let previous = slot.replace(Some(alias_effects));
        let result = f();
        slot.replace(previous);
        result
    })
}

/// Returns the currently active callable alias effect map, or an empty map if none is set.
fn current_callable_alias_effects() -> HashMap<String, Effect> {
    ACTIVE_CALLABLE_ALIAS_EFFECTS.with(|slot| slot.borrow().clone().unwrap_or_default())
}
