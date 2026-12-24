//! Purpose:
//! Computes exception-type flow for AST dead-code elimination and catch routing.
//! Tracks exact thrown classes, constrained unknown throwable domains, and caught-variable rethrows.
//!
//! Called from:
//! - `crate::optimize::PostTypecheckOptimizer`
//! - `crate::optimize::control::dce::tries`
//!
//! Key details:
//! - Handler routing follows PHP first-match semantics and the checker-provided class hierarchy.
//! - Unknown call/runtime throws stay conservative while exact explicit throws remain precise.
//! - Implicit destructor execution is a throw source too, modeled in `destruction`. It feeds the
//!   same typed routing rather than bypassing it, and contributes nothing at all to a program
//!   whose destructors cannot throw.

use super::*;
use crate::types::{ClassInfo, FunctionSig, InterfaceInfo, PhpType};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

mod callables;
mod checker;
mod destruction;
mod hierarchy;
mod method_defaults;
mod property_defaults;
mod string_conversion;
mod types;

use callables::{
    attach_class_contexts, collect_exception_bodies, ExceptionBody, ExceptionClassContext,
};
use hierarchy::ExceptionHierarchy;
use types::{
    domain_can_match, domain_is_empty, domains_overlap, exact_in_domain, intersect_domain,
};
pub(super) use types::{CatchReachability, ThrownTypes};
pub(crate) use checker::{CheckerExceptionAnalysis, CheckerThrownTypes};

/// Which calls can fail a callee's entry binding check with a `TypeError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EntryCheck {
    /// Only a call passing some argument that is not a fresh `new` object: the
    /// `Class|false` / `Class|null` and by-reference guards accept a fresh object.
    NonFreshArguments,
    /// Every call: a declared `callable` parameter checks `is_callable`, which a fresh object
    /// does not prove (a class without `__invoke`).
    Always,
}

/// Returns the `TypeError` a declared scalar local raises when a stored value fails its
/// binding, for a value (or `int` step) the checker recorded (`Checker::bind_declared_scalar_local`).
fn typed_local_store_throws(value: &Expr) -> ThrownTypes {
    if super::binding_decisions::is_scalar_guard_site(value.span) {
        ThrownTypes::exact("TypeError")
    } else { ThrownTypes::default() }
}

/// Returns whether a call with `args` can fail the callee's entry check.
fn entry_check_throws(check: Option<EntryCheck>, args: &[Expr]) -> bool {
    match check {
        Some(EntryCheck::Always) => true,
        Some(EntryCheck::NonFreshArguments) => !all_arguments_are_fresh_objects(args),
        None => false,
    }
}

/// Returns whether every argument is a freshly constructed object.
///
/// A call whose object-typed arguments are all `new Class()` values cannot fail the
/// `Class|false`/`Class|null` binding guard: the expression already has the exact object
/// representation. Variables and call results keep the conservative guard throw.
fn all_arguments_are_fresh_objects(args: &[Expr]) -> bool {
    !args.is_empty()
        && args.iter().all(|arg| {
            matches!(
                arg.kind,
                ExprKind::NewObject { .. } | ExprKind::NewScopedObject { .. }
            )
        })
}

/// Maximum callable-summary rounds before analysis falls back to fully unknown throws.
const MAX_EXCEPTION_SUMMARY_ITERATIONS: usize = 128;

thread_local! {
    /// Exception-flow analysis installed while post-typecheck DCE walks the AST.
    static ACTIVE_EXCEPTION_FLOW: RefCell<Option<Rc<ExceptionFlowAnalysis>>> = const { RefCell::new(None) };
    /// Exact/constrained throwable domains bound to catch variables in the current DCE region.
    static ACTIVE_CAUGHT_THROW_BINDINGS: RefCell<HashMap<String, ThrownTypes>> = RefCell::new(HashMap::new());
}

/// Fixed-point exception summaries and hierarchy shared by post-typecheck DCE.
#[derive(Clone, Debug)]
pub(super) struct ExceptionFlowAnalysis {
    /// Object arithmetic can throw independently of its operand expressions or divisor.
    has_internal_object_operators: bool,
    hierarchy: ExceptionHierarchy,
    function_throws: HashMap<String, ThrownTypes>,
    /// Canonical function/method names declared `never`, consulted for implicit-end analysis.
    never_callables: HashSet<String>,
    /// Declaration spelling for each case-folded function name, fixed before summary iteration.
    function_names: HashMap<String, String>,
    /// Aliased property constraints can reject writes or invoke PHP during coercion.
    reference_parameters: HashMap<String, HashSet<String>>,
    return_boundaries: HashMap<String, Rc<ReturnBoundaryFacts>>,
    static_method_throws: HashMap<String, ThrownTypes>,
    instance_method_throws: HashMap<String, ThrownTypes>,
    /// Declared visibility of every class method, keyed like the summaries: a call that breaks
    /// it throws `Error` before the body its summary describes runs.
    method_visibilities: HashMap<String, crate::parser::ast::Visibility>,
    /// Declared object references can reject a cell retyped by an earlier call at entry.
    function_object_ref_checks: HashMap<String, EntryCheck>,
    static_method_object_ref_checks: HashMap<String, EntryCheck>,
    instance_method_object_ref_checks: HashMap<String, EntryCheck>,
    /// Class property initialization can raise Error independently of constructor argument omission.
    constructor_default_errors: HashSet<String>,
    /// Classes whose first `new` may raise a deprecation from their initialization, which a
    /// throwing error handler turns into any exception.
    initialization_reports: HashSet<String>,
    function_error_defaults: HashMap<String, FunctionSig>,
    function_unresolved_defaults: HashSet<String>,
    static_method_error_defaults: HashMap<String, FunctionSig>,
    instance_method_error_defaults: HashMap<String, FunctionSig>,
    /// Leading required-parameter count of every declared constructor: a `new` that passes
    /// fewer positional arguments raises `ArgumentCountError` at run time, so it is a throw
    /// source. Read from the AST so the AST-only and the checked analyses agree.
    constructor_required: HashMap<String, usize>,
    static_method_unresolved_defaults: HashMap<String, bool>,
    instance_method_unresolved_defaults: HashMap<String, bool>,
    function_returns: HashMap<String, PhpType>,
    static_method_returns: HashMap<String, PhpType>,
    instance_method_returns: HashMap<String, PhpType>,
    /// Throws any destructor reachable in this program may raise, for the current round.
    ///
    /// Derived from `instance_method_throws` plus the hierarchy's destructor-enumeration
    /// verdict, so it converges with the maps it is derived from. Empty for a program whose
    /// destructors cannot throw, which is what keeps destructor-free programs unchanged.
    destructor_throws: ThrownTypes,
    /// Callables whose frame teardown provably retires nothing with a destructor.
    ///
    /// Keyed exactly like the summary maps above, and computed once from the AST because the
    /// proof is purely syntactic. Membership is what lets a scalar helper stay clean in a
    /// program that also contains an unrelated throwing destructor; absence is the
    /// conservative answer and reproduces the previous behavior.
    scalar_frame_callables: HashSet<String>,
    /// Checker-proven upper bounds for local retirement within one lexical frame.
    checker_retirement_types: Option<Rc<crate::types::TypeEnv>>,
}

/// Classifies the entry checks argument binding runs before entering an otherwise clean body.
///
/// A declared `callable` return is not an entry check: `ReturnBoundaryFacts` reports its
/// `TypeError` from the body's return statements.
fn declared_entry_check(signature: &FunctionSig) -> Option<EntryCheck> {
    // A by-value `callable` parameter keeps the PHP value it received and checks it on entry
    // (`must be of type callable, T given`); a fresh object can fail that check too.
    // A by-reference `callable &...$xs` is stored as `array<mixed>` and keeps its element
    // contract only in the source hint, which its entry check reads.
    if signature.params.iter().any(|(_, ty)| {
        ty.declares_callable() || matches!(ty, PhpType::Array(element) if element.declares_callable())
    }) || crate::types::signatures::variadic_source_element_type_expr(signature)
        .is_some_and(crate::types::checker::type_expr_declares_callable)
    {
        return Some(EntryCheck::Always);
    }
    // Literal false arguments are checked before ABI truthiness coercion, even for pure bodies.
    if signature.params.iter().any(|(_, ty)| ty == &PhpType::False) {
        return Some(EntryCheck::NonFreshArguments);
    }
    // A by-value object parameter also runs the runtime union guard for a
    // `Class|false` / `Class|null` argument before entering the body. Treat every
    // object parameter conservatively so try/catch DCE keeps its handler reachable.
    //
    // A by-reference parameter of a class (`?A &$v`), of an array (`array &$v`,
    // `?array &$v`) or of a union of them checks a boxed (`mixed`) argument at the call
    // boundary and raises `TypeError` there (the EIR reference-argument guards), so it can
    // throw too.
    //
    // A by-value nullable class or class union (`?A`, `A|B|null`) keeps boxed storage, and a
    // `mixed` argument bound to it runs the runtime class check before the body. A by-value
    // `array`, `?array` or `array|A` runs the same check for a `mixed` argument, but a typed
    // array always passes it: the checker records those arguments one by one instead
    // (`binding_decisions::call_has_scalar_guard_arg`), so an `array` parameter alone does not
    // make every call a throwing one.
    signature.params.iter().enumerate().any(|(index, (_, ty))| {
        matches!(ty.codegen_repr(), PhpType::Object(_))
            || crate::types::object_boundary::declared_object_boundary(ty).is_some()
            || (signature.ref_params.get(index).copied().unwrap_or(false)
                && by_ref_param_checks_boxed_argument(signature, index, ty))
    }).then_some(EntryCheck::NonFreshArguments)
}

/// Whether the EIR call lowering guards a boxed argument bound to by-reference parameter
/// `index` of type `ty`: a php array, a union of `null`, arrays and objects, or a `mixed`
/// slot declared with a class name.
fn by_ref_param_checks_boxed_argument(signature: &FunctionSig, index: usize, ty: &PhpType) -> bool {
    if ty.is_php_array() {
        return true;
    }
    match ty {
        PhpType::Union(members) => members.iter().all(|member| {
            member.is_php_array()
                || matches!(
                    member,
                    PhpType::Void | PhpType::Object(_) | PhpType::Array(_) | PhpType::AssocArray { .. }
                )
        }),
        PhpType::Mixed => matches!(
            signature.param_type_exprs.get(index).and_then(Option::as_ref),
            Some(crate::parser::ast::TypeExpr::Named(name))
                if !name.as_str().eq_ignore_ascii_case("mixed")
        ),
        _ => false,
    }
}

/// Installs exception summaries for one optimizer pass and restores the previous analysis.
pub(super) fn with_exception_flow_analysis<R>(
    analysis: &Rc<ExceptionFlowAnalysis>,
    f: impl FnOnce() -> R,
) -> R {
    ACTIVE_EXCEPTION_FLOW.with(|slot| {
        let previous = slot.replace(Some(Rc::clone(analysis)));
        let result = f();
        slot.replace(previous);
        result
    })
}

/// Installs one catch-variable throwable domain while recursively optimizing its body.
pub(super) fn with_caught_throw_binding<R>(
    variable: Option<&str>,
    incoming: &ThrownTypes,
    f: impl FnOnce() -> R,
) -> R {
    let Some(variable) = variable else {
        return f();
    };
    ACTIVE_CAUGHT_THROW_BINDINGS.with(|slot| {
        let mut next = slot.borrow().clone();
        next.insert(variable.to_string(), incoming.clone());
        let previous = slot.replace(next);
        let result = f();
        slot.replace(previous);
        result
    })
}

/// Clones the currently active caught-variable domains for a local analysis query.
fn active_caught_throw_bindings() -> HashMap<String, ThrownTypes> {
    ACTIVE_CAUGHT_THROW_BINDINGS.with(|slot| slot.borrow().clone())
}

/// Mirrors the effect analysis's lexical class context for local DCE exception queries.
fn active_exception_class_context() -> Option<ExceptionClassContext> {
    ACTIVE_CLASS_EFFECT_CONTEXT.with(|slot| {
        slot.borrow().as_ref().map(|context| ExceptionClassContext {
            class_name: context.class_name.clone(),
            parent_name: context.parent_name.clone(),
        })
    })
}

/// Computes catch reachability through the active post-typecheck exception analysis.
pub(super) fn active_catch_reachability(
    try_body: &[Stmt],
    catches: &[crate::parser::ast::CatchClause],
) -> Vec<CatchReachability> {
    ACTIVE_EXCEPTION_FLOW.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|analysis| {
                let class_context = active_exception_class_context();
                analysis.catch_reachability(
                    try_body,
                    catches,
                    &active_caught_throw_bindings(),
                    class_context.as_ref(),
                )
            })
            .unwrap_or_else(|| {
                catches
                    .iter()
                    .map(|_| CatchReachability {
                        incoming: ThrownTypes::unknown(),
                    })
                    .collect()
            })
    })
}

/// Computes escaping types for one statement with no enclosing caught-variable binding.
pub(super) fn active_stmt_thrown_types(stmt: &Stmt) -> ThrownTypes {
    ACTIVE_EXCEPTION_FLOW.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|analysis| {
                let class_context = active_exception_class_context();
                analysis.stmt_throws(
                    stmt,
                    &active_caught_throw_bindings(),
                    class_context.as_ref(),
                )
            })
            .unwrap_or_else(|| {
                if stmt_effect(stmt).may_throw {
                    ThrownTypes::unknown()
                } else {
                    ThrownTypes::default()
                }
            })
    })
}

/// Computes escaping types for one expression with no enclosing caught-variable binding.
pub(super) fn active_expr_thrown_types(expr: &Expr) -> ThrownTypes {
    ACTIVE_EXCEPTION_FLOW.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|analysis| {
                let class_context = active_exception_class_context();
                analysis.expr_throws(
                    expr,
                    &active_caught_throw_bindings(),
                    class_context.as_ref(),
                )
            })
            .unwrap_or_else(|| {
                if expr_effect(expr).may_throw {
                    ThrownTypes::unknown()
                } else {
                    ThrownTypes::default()
                }
            })
    })
}

/// Returns whether two active throwable summaries can describe a common runtime value.
pub(super) fn active_thrown_types_overlap(left: &ThrownTypes, right: &ThrownTypes) -> bool {
    ACTIVE_EXCEPTION_FLOW.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|analysis| analysis.summaries_overlap(left, right))
            .unwrap_or_else(|| !left.is_empty() && !right.is_empty())
    })
}

/// Invalidates active catch-variable domains after DCE keeps a statement that may rewrite them.
pub(super) fn invalidate_active_caught_throw_bindings_for_stmt(stmt: &Stmt) {
    ACTIVE_CAUGHT_THROW_BINDINGS.with(|slot| match stmt_invalidation(stmt) {
        Invalidation::Names(names) => {
            let mut bindings = slot.borrow_mut();
            for name in names {
                bindings.remove(&name);
            }
        }
        Invalidation::All => slot.borrow_mut().clear(),
    });
}

impl ExceptionFlowAnalysis {
    /// Computes exception summaries using checker metadata when available.
    pub(super) fn from_program(
        program: &[Stmt],
        type_metadata: Option<(
            &HashMap<String, FunctionSig>,
            &HashMap<String, ClassInfo>,
            &HashMap<String, InterfaceInfo>,
        )>,
    ) -> Self {
        Self::from_program_with_registered_parents(program, type_metadata, &[])
    }

    /// Adds registered nominal parents without replacing AST callable and default discovery.
    pub(super) fn from_program_with_registered_parents(
        program: &[Stmt],
        type_metadata: Option<(
            &HashMap<String, FunctionSig>,
            &HashMap<String, ClassInfo>,
            &HashMap<String, InterfaceInfo>,
        )>,
        registered_parents: &[(String, String)],
    ) -> Self {
        let mut function_bodies = HashMap::new();
        let mut static_method_bodies = HashMap::new();
        let mut instance_method_bodies = HashMap::new();
        let mut class_contexts = HashMap::new();
        collect_exception_bodies(
            program,
            &mut function_bodies,
            &mut static_method_bodies,
            &mut instance_method_bodies,
            &mut class_contexts,
        );
        let mut reference_parameters = HashMap::new();
        callables::collect_reference_parameter_scopes(program, &mut reference_parameters);
        let function_returns = type_metadata
            .map(|(functions, _, _)| {
                functions
                    .iter()
                    .map(|(name, signature)| (name.clone(), signature.return_type.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let mut function_object_ref_checks = type_metadata
            .map(|(functions, _, _)| {
                functions.iter()
                    .filter_map(|(name, signature)| Some((name.clone(), declared_entry_check(signature)?)))
                    .collect()
            })
            .unwrap_or_default();
        let mut static_method_object_ref_checks = type_metadata
            .map(|(_, classes, _)| {
                classes.iter()
                    .flat_map(|(class_name, class)| {
                        class.static_methods.iter()
                            .filter_map(move |(method, signature)| {
                                Some((method_effect_key(class_name, method), declared_entry_check(signature)?))
                            })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut instance_method_object_ref_checks = type_metadata
            .map(|(_, classes, interfaces)| {
                classes.iter()
                    .flat_map(|(class_name, class)| {
                        class.methods.iter()
                            .filter_map(move |(method, signature)| {
                                Some((method_effect_key(class_name, method), declared_entry_check(signature)?))
                            })
                    })
                    .chain(interfaces.iter().flat_map(|(interface_name, interface)| {
                        interface.methods.iter()
                            .filter_map(move |(method, signature)| {
                                Some((method_effect_key(interface_name, method), declared_entry_check(signature)?))
                            })
                    }))
                    .collect()
            })
            .unwrap_or_default();
        if type_metadata.is_none() {
            callables::collect_object_reference_entry_checks(
                program,
                &mut function_object_ref_checks,
                &mut static_method_object_ref_checks,
                &mut instance_method_object_ref_checks,
            );
        }
        let static_method_returns = type_metadata
            .map(|(_, classes, _)| {
                classes
                    .iter()
                    .flat_map(|(class_name, class)| {
                        class.static_methods.iter().map(move |(method, signature)| {
                            (
                                method_effect_key(class_name, method),
                                signature.return_type.clone(),
                            )
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let instance_method_returns = type_metadata
            .map(|(_, classes, _)| {
                classes
                    .iter()
                    .flat_map(|(class_name, class)| {
                        class.methods.iter().map(move |(method, signature)| {
                            (
                                method_effect_key(class_name, method),
                                signature.return_type.clone(),
                            )
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let declared_classes = class_contexts.keys().cloned().collect();
        let mut hierarchy = if let Some((_, classes, interfaces)) = type_metadata {
            ExceptionHierarchy::from_type_metadata(classes, interfaces, declared_classes)
        } else {
            ExceptionHierarchy::from_program(program, declared_classes)
        };
        hierarchy.collect_program_declarations(program);
        hierarchy.add_registered_parents(registered_parents);
        let function_bodies = attach_class_contexts(function_bodies, &class_contexts);
        let static_method_bodies = attach_class_contexts(static_method_bodies, &class_contexts);
        let instance_method_bodies = attach_class_contexts(instance_method_bodies, &class_contexts);
        let mut static_method_unresolved_defaults = HashMap::new();
        let mut instance_method_unresolved_defaults = HashMap::new();
        let mut function_unresolved_defaults = HashSet::new();
        if type_metadata.is_none() {
            method_defaults::collect_unresolved_functions(program, &mut function_unresolved_defaults);
            method_defaults::collect_unresolved(program,
                &mut static_method_unresolved_defaults, &mut instance_method_unresolved_defaults);
        }
        let mut analysis = Self {
            checker_retirement_types: None,
            reference_parameters,
            has_internal_object_operators: class_contexts.keys().any(|name|
                elephc_builtin_contract::lookup_class(name).is_some_and(|class| class.operators.is_some())),
            hierarchy,
            function_throws: empty_summaries(function_bodies.keys()),
            never_callables: {
                let mut names = HashSet::new();
                callables::collect_never_callables(program, &mut names);
                names
            },
            return_boundaries: super::return_boundaries::collect_return_boundaries(program),
            function_names: function_bodies.keys().map(|name|
                (php_symbol_key(name), name.clone())).collect(),
            static_method_throws: empty_summaries(static_method_bodies.keys()),
            instance_method_throws: empty_summaries(instance_method_bodies.keys()),
            method_visibilities: {
                let mut visibilities = HashMap::new();
                callables::collect_method_visibilities(program, &mut visibilities);
                visibilities
            },
            function_object_ref_checks,
            static_method_object_ref_checks,
            instance_method_object_ref_checks,
            function_error_defaults: type_metadata.map(|(functions, _, _)| functions.iter()
                .filter(|(_, signature)| signature.defaults.iter().flatten()
                    .any(method_defaults::default_requires_metadata))
                .map(|(name, signature)| (name.clone(), signature.clone()))
                .collect()).unwrap_or_default(),
            function_unresolved_defaults,
            static_method_error_defaults: type_metadata
                .map(|(_, classes, _)| method_defaults::collect(classes, true)).unwrap_or_default(),
            instance_method_error_defaults: type_metadata
                .map(|(_, classes, _)| method_defaults::collect(classes, false)).unwrap_or_default(),
            constructor_required: method_defaults::collect_constructor_required(program),
            static_method_unresolved_defaults,
            instance_method_unresolved_defaults,
            constructor_default_errors: type_metadata.map(|(_, classes, _)| {
                classes.iter().filter(|(_, class)| {
                    class.deferred_property_default_error.is_some()
                        || class.defaults.iter().flatten()
                            .any(crate::types::deferred_defaults::contains_deferred_error)
                }).map(|(name, _)| php_symbol_key(name)).collect()
            }).unwrap_or_else(|| property_defaults::imported_default_errors(program)),
            initialization_reports: type_metadata.map(|(_, classes, interfaces)| {
                classes.keys().filter(|name| initialization_may_report(classes, interfaces, name)).map(|name| php_symbol_key(name)).collect()
            }).unwrap_or_else(|| property_defaults::imported_initialization_reports(program)),
            function_returns,
            static_method_returns,
            instance_method_returns,
            destructor_throws: ThrownTypes::default(),
            scalar_frame_callables: HashSet::new(),
        };
        // Purely syntactic, so it is computed once rather than per round.
        destruction::collect_scalar_frame_callables(program, &mut analysis.scalar_frame_callables);
        // A `__destruct` the fixed point never summarizes has to keep the program-wide
        // destructor summary conservative, or the destructor gate would claim an empty throw set
        // for a destructor it simply never looked at. The key set is complete before the first
        // round, so this verdict is taken once.
        let destructor_sources_open = destruction::destructor_sources_are_open(
            program,
            &analysis.instance_method_throws,
        );
        analysis
            .hierarchy
            .mark_destructor_sources_open(destructor_sources_open);

        for _ in 0..MAX_EXCEPTION_SUMMARY_ITERATIONS {
            // Derived purely from the preceding round's instance-method summaries, and compared
            // for convergence alongside them, so the loop can never return on a stale (and
            // therefore prematurely empty) destructor summary.
            let next_destructor_throws = analysis.compute_destructor_throws();
            let destructor_throws_changed = next_destructor_throws != analysis.destructor_throws;
            analysis.destructor_throws = next_destructor_throws;
            let next_functions = analysis.summarize_bodies(&function_bodies);
            let next_static_methods = analysis.summarize_bodies(&static_method_bodies);
            let next_instance_methods = analysis.summarize_bodies(&instance_method_bodies);
            if !destructor_throws_changed
                && next_functions == analysis.function_throws
                && next_static_methods == analysis.static_method_throws
                && next_instance_methods == analysis.instance_method_throws
            {
                return analysis;
            }
            analysis.function_throws = next_functions;
            analysis.static_method_throws = next_static_methods;
            analysis.instance_method_throws = next_instance_methods;
        }

        for summary in analysis
            .function_throws
            .values_mut()
            .chain(analysis.static_method_throws.values_mut())
            .chain(analysis.instance_method_throws.values_mut())
        {
            *summary = ThrownTypes::unknown();
        }
        analysis.destructor_throws = ThrownTypes::unknown();
        analysis
    }

    /// Returns whether `expr` is a call to a function or method declared `never`.
    fn expr_is_declared_never_call(
        &self,
        expr: &Expr,
        class_context: Option<&ExceptionClassContext>,
    ) -> bool {
        match &expr.kind {
            ExprKind::ErrorSuppress(inner) => {
                self.expr_is_declared_never_call(inner, class_context)
            }
            ExprKind::FunctionCall { name, .. } => {
                self.never_callables.contains(&php_symbol_key(name.as_str()))
            }
            ExprKind::StaticMethodCall {
                receiver,
                method,
                ..
            } => resolve_exception_receiver(receiver, class_context).is_some_and(|class_name| {
                self.never_callables
                    .contains(&method_effect_key(&class_name, method))
            }),
            ExprKind::MethodCall {
                object,
                method,
                ..
            } if matches!(object.kind, ExprKind::This) => class_context.is_some_and(|context| {
                self.never_callables
                    .contains(&method_effect_key(&context.class_name, method))
            }),
            _ => false,
        }
    }

    /// Recomputes all summaries for one callable category from the preceding fixed-point state.
    fn summarize_bodies(&self, bodies: &HashMap<String, ExceptionBody<'_>>) -> HashMap<String, ThrownTypes> {
        bodies
            .iter()
            .map(|(name, body)| {
                let mut thrown = with_reference_parameter_scope(false,
                    self.reference_parameters.get(name).cloned().unwrap_or_default(), ||
                    with_return_boundary_facts(self.return_boundaries.get(name), ||
                        self.block_throws(body.body, &HashMap::new(), body.class_context)))
                    .combined(self.scope_cleanup_throws(name));
                if body.returns_non_void
                    && !crate::termination::block_guarantees_function_exit_with_divergence(
                        body.body,
                        &|expr| self.expr_is_declared_never_call(expr, body.class_context),
                    )
                {
                    thrown = thrown.combined(ThrownTypes::exact("TypeError"));
                }
                (name.clone(), thrown)
            })
            .collect()
    }

    /// Computes escaping throwables for a statement block under catch-variable bindings.
    fn block_throws(
        &self,
        stmts: &[Stmt],
        bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>,
    ) -> ThrownTypes {
        let mut current_bindings = bindings.clone();
        let mut thrown = ThrownTypes::default();
        for stmt in stmts {
            thrown = thrown.combined(self.stmt_throws(stmt, &current_bindings, class_context));
            self.advance_throw_bindings_after_stmt(
                stmt,
                &mut current_bindings,
                class_context,
            );
            if !matches!(stmt_terminal_effect(stmt), TerminalEffect::FallsThrough) {
                break;
            }
        }
        thrown
    }

    /// Invalidates caught-value domains after writes and records simple throwable aliases/rebinds.
    fn advance_throw_bindings_after_stmt(
        &self,
        stmt: &Stmt,
        bindings: &mut HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>,
    ) {
        let replacement = match &stmt.kind {
            StmtKind::Assign { name, value }
            | StmtKind::TypedAssign { name, value, .. }
            | StmtKind::StaticVar {
                name,
                init: value,
            } => Some((
                name.clone(),
                self.thrown_value_types(value, bindings, class_context),
            )),
            StmtKind::ExprStmt(Expr {
                kind:
                    ExprKind::Assignment {
                        target,
                        value,
                        ..
                    },
                ..
            }) => match &target.kind {
                ExprKind::Variable(name) => Some((
                    name.clone(),
                    self.thrown_value_types(value, bindings, class_context),
                )),
                _ => None,
            },
            _ => None,
        };
        invalidate_throw_bindings(bindings, stmt_invalidation(stmt));
        if let Some((name, thrown)) = replacement {
            bindings.insert(name, thrown);
        }
    }

    /// Computes escaping throwables for one statement, recursively routing nested handlers.
    fn stmt_throws(
        &self,
        stmt: &Stmt,
        bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>,
    ) -> ThrownTypes {
        let retired = match &stmt.kind {
            StmtKind::Assign { name, .. } | StmtKind::TypedAssign { name, .. } =>
                self.checker_retirement_types.as_ref().and_then(|types| types.get(name)),
            _ => None,
        };
        self.stmt_throws_at_boundary(stmt, bindings, class_context, true, retired, None)
    }

    /// Separates a statement's callbacks and cleanup from operands already visited by the checker.
    fn stmt_throws_at_boundary(
        &self, stmt: &Stmt, bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>, include_operands: bool,
        retired_type: Option<&PhpType>, reference_write: Option<bool>,
    ) -> ThrownTypes {
        // The checker publishes switch comparison throws at each evaluated label prefix.
        if !include_operands && !matches!(stmt.kind,
            StmtKind::Echo(_) | StmtKind::ExprStmt(_) | StmtKind::StaticVar { .. }
            | StmtKind::ListUnpack { .. } | StmtKind::Assign { .. } | StmtKind::TypedAssign { .. }
            | StmtKind::RefAssign { .. } | StmtKind::Global { .. }
            | StmtKind::StaticPropertyAssign { .. } | StmtKind::ArrayPush { .. }
            | StmtKind::StaticPropertyArrayPush { .. } | StmtKind::ArrayAssign { .. }
            | StmtKind::PropertyArrayAssign { .. } | StmtKind::StaticPropertyArrayAssign { .. }
            | StmtKind::NestedArrayAssign { .. } | StmtKind::PropertyAssign { .. }
            | StmtKind::PropertyArrayPush { .. } | StmtKind::Foreach { .. }) {
            return ThrownTypes::default();
        }
        let mut effective_bindings = bindings.clone();
        if include_operands { invalidate_throw_bindings(&mut effective_bindings, stmt_invalidation(stmt)); }
        let bindings = &effective_bindings;
        let operand = |expr: &Expr| if include_operands {
            self.expr_throws(expr, bindings, class_context)
        } else { ThrownTypes::default() };
        let block = |body: &[Stmt]| if include_operands {
            self.block_throws(body, bindings, class_context)
        } else { ThrownTypes::default() };
        let overwrite = || retired_type.map_or_else(|| self.overwrite_cleanup_throws(),
            |ty| self.type_destruction_throws(ty));
        match &stmt.kind {
            StmtKind::Synthetic(body)
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. } => {
                block(body)
            }
            // `echo` and a discarded expression statement both retire the value the expression
            // materialized; a `return` hands its value to the caller instead.
            StmtKind::Echo(expr) => operand(expr)
                .combined(self.string_conversion_throws(expr, class_context))
                .combined(self.temporary_destruction_throws(expr, class_context))
                .combined(host_output_throws()),
            StmtKind::ExprStmt(expr) => operand(expr)
                .combined(self.temporary_destruction_throws(expr, class_context)),
            // A static-variable initializer and a list unpack both rebind storage that may have
            // held the last owner of an object, which retires it here.
            StmtKind::StaticVar { init: expr, .. }
            | StmtKind::ListUnpack { value: expr, .. } => operand(expr)
                .combined(overwrite()),
            StmtKind::Global { vars } => vars.iter().fold(ThrownTypes::default(), |thrown, name|
                thrown.combined(self.local_retirement_throws(&Expr::var(name)))),
            StmtKind::ConstDecl { value: expr, .. } => operand(expr),
            // A value a declared scalar return refuses is released while the
            // `TypeError` unwinds, so a destructor it runs can throw too.
            StmtKind::Return(Some(expr)) => operand(expr).combined(
                if super::return_boundaries::active_return_boundary_may_throw(expr) {
                    let thrown = ThrownTypes::exact("TypeError");
                    if !super::return_boundaries::active_return_boundary_releases_refused_value() {
                        thrown
                    } else if super::return_boundaries::active_return_boundary_is_int() {
                        thrown.combined(self.int_return_refusal_throws(expr, class_context))
                    } else {
                        thrown.combined(self.temporary_destruction_throws(expr, class_context))
                    }
                } else { ThrownTypes::default() }),
            StmtKind::Throw(expr) => operand(expr)
                .combined(self.thrown_value_types(expr, bindings, class_context)),
            // Rebinding retires the target's previous value, and that value's destructor runs
            // in THIS frame, so a same-frame catch can still see it.
            StmtKind::Assign { name, value }
            | StmtKind::TypedAssign { name, value, .. } => operand(value)
                .combined(typed_local_store_throws(value))
                .combined(overwrite())
                .combined(if reference_write.unwrap_or_else(|| is_reference_volatile(name)) { ThrownTypes::unknown() }
                    else { ThrownTypes::default() }),
            // The untyped optimizer cannot prove reference rebinding harmless. The
            // checker boundary has already validated its source and supplies target storage.
            StmtKind::RefAssign { source, .. } => operand(source).combined(overwrite())
                .combined(if include_operands { ThrownTypes::unknown() }
                    else { ThrownTypes::default() }),
            StmtKind::StaticPropertyAssign { receiver, value, .. } => {
                let initialization = resolve_exception_receiver(receiver, class_context)
                    .filter(|name| self.constructor_default_errors.contains(&php_symbol_key(name)))
                    .map(|_| ThrownTypes::exact("Error"))
                    .unwrap_or_default();
                operand(value)
                    .combined(overwrite())
                    .combined(initialization)
                    .combined(ThrownTypes::unknown())
            }
            StmtKind::ArrayPush { value, .. }
            | StmtKind::StaticPropertyArrayPush { value, .. } => operand(value)
                .combined(ThrownTypes::unknown()),
            StmtKind::ArrayAssign { index, value, .. }
            | StmtKind::PropertyArrayAssign { index, value, .. }
            | StmtKind::StaticPropertyArrayAssign { index, value, .. } => operand(index)
                .combined(operand(value))
                .combined(ThrownTypes::unknown()),
            StmtKind::NestedArrayAssign { target, value } => operand(target)
                .combined(operand(value))
                .combined(ThrownTypes::unknown()),
            StmtKind::PropertyAssign {
                object: target,
                value,
                ..
            }
            | StmtKind::PropertyArrayPush {
                object: target,
                value,
                ..
            } => operand(target)
                .combined(operand(value))
                .combined(ThrownTypes::unknown()),
            StmtKind::If {
                condition,
                then_body,
                elseif_clauses,
                else_body,
            } => {
                let mut thrown = operand(condition).combined(self.internal_conversion_throws(condition));
                thrown = thrown.combined(block(then_body));
                for (condition, body) in elseif_clauses {
                    thrown = thrown
                        .combined(operand(condition))
                        .combined(self.internal_conversion_throws(condition))
                        .combined(block(body));
                }
                if let Some(body) = else_body {
                    thrown = thrown.combined(block(body));
                }
                thrown
            }
            StmtKind::IfDef {
                then_body,
                else_body,
                ..
            } => {
                let mut thrown = block(then_body);
                if let Some(body) = else_body {
                    thrown = thrown.combined(block(body));
                }
                thrown
            }
            StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => operand(condition)
                .combined(self.internal_conversion_throws(condition))
                .combined(block(body)),
            StmtKind::For {
                init,
                condition,
                update,
                body,
            } => init
                .as_deref()
                .map(|stmt| self.stmt_throws(stmt, bindings, class_context))
                .unwrap_or_default()
                .combined(
                    condition
                        .as_ref()
                        .map(|expr| operand(expr).combined(self.internal_conversion_throws(expr)))
                        .unwrap_or_default(),
                )
                .combined(
                    update
                        .as_deref()
                        .map(|stmt| self.stmt_throws(stmt, bindings, class_context))
                        .unwrap_or_default(),
                )
                .combined(block(body)),
            StmtKind::Foreach { array, body, .. } => operand(array)
                .combined(block(body))
                // Iteration can invoke IteratorAggregate::getIterator and the
                // Iterator protocol, warn through a user handler, and retire
                // values whose destructors throw. Those callbacks are hidden
                // below the foreach AST node, so keep catch routing conservative.
                .combined(ThrownTypes::unknown()),
            StmtKind::Switch {
                subject,
                cases,
                default,
            } => {
                let mut thrown = operand(subject);
                for (patterns, body) in cases {
                    for pattern in patterns {
                        thrown = thrown.combined(operand(pattern));
                        if binary_op_has_dynamic_throw(subject, &BinOp::Eq, pattern) {
                            thrown = thrown.combined(ThrownTypes::unknown());
                        }
                    }
                    thrown = thrown.combined(block(body));
                }
                if let Some(body) = default {
                    thrown = thrown.combined(block(body));
                }
                thrown
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => self.try_throws(try_body, catches, finally_body, bindings, class_context),
            StmtKind::Include { .. } => ThrownTypes::unknown(),
            _ if stmt_effect(stmt).may_throw => ThrownTypes::unknown(),
            _ => ThrownTypes::default(),
        }
    }

    /// Routes nested try exceptions through first-match catches and applies finally override rules.
    fn try_throws(
        &self,
        try_body: &[Stmt],
        catches: &[crate::parser::ast::CatchClause],
        finally_body: &Option<Vec<Stmt>>,
        bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>,
    ) -> ThrownTypes {
        let try_throws = self.block_throws(try_body, bindings, class_context);
        let (routes, mut escaping) = self.route_catches(try_throws, catches, class_context);
        for (catch, route) in catches.iter().zip(routes) {
            if !route.is_reachable() {
                continue;
            }
            let mut catch_bindings = bindings.clone();
            if let Some(variable) = &catch.variable {
                // Binding runs outside the protected try; its cleanup escapes to outer handlers.
                escaping = escaping.combined(self.local_retirement_throws(&Expr::var(variable)));
                catch_bindings.insert(variable.clone(), route.incoming);
            }
            escaping = escaping.combined(self.block_throws(
                &catch.body,
                &catch_bindings,
                class_context,
            ));
        }
        let Some(finally_body) = finally_body else {
            return escaping;
        };
        let finally_throws = self.block_throws(finally_body, bindings, class_context);
        if matches!(
            block_terminal_effect(finally_body),
            TerminalEffect::FallsThrough
        ) {
            escaping.combined(finally_throws)
        } else {
            finally_throws
        }
    }

    /// Includes native conversion errors while literal scalars retain their exact throw domain.
    fn internal_conversion_throws(&self, expr: &Expr) -> ThrownTypes {
        if self.has_internal_object_operators && !effects::literal_scalar_operand(expr) {
            ThrownTypes::unknown()
        } else { ThrownTypes::default() }
    }

    /// Computes throwable flow for an expression, preserving exact explicit and callable throws.
    fn expr_throws(
        &self,
        expr: &Expr,
        bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>,
    ) -> ThrownTypes {
        self.expr_throws_at_boundary(expr, bindings, class_context, true)
    }

    /// Queries an operation separately from operand evaluation for source-order checker edges.
    ///
    /// A call the checker recorded as binding a `mixed`/union argument to a declared scalar
    /// parameter can throw anything: the runtime check raises `TypeError`, but binding to
    /// `int` can raise a deprecation a user error handler turns into any exception, and
    /// binding to `string` can call a `__toString()` that throws.
    fn expr_throws_at_boundary(
        &self, expr: &Expr, bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>, include_operands: bool,
    ) -> ThrownTypes {
        let thrown = self.operation_throws_at_boundary(expr, bindings, class_context, include_operands);
        if super::binding_decisions::call_has_scalar_guard_arg(call_args(expr)) {
            thrown.combined(ThrownTypes::unknown())
        } else {
            thrown
        }
    }

    /// Computes one operation's throws, plus its operands' when `include_operands` is set.
    fn operation_throws_at_boundary(
        &self, expr: &Expr, bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>, include_operands: bool,
    ) -> ThrownTypes {
        let mut effective_bindings = bindings.clone();
        if include_operands {
            invalidate_throw_bindings(&mut effective_bindings, expr_invalidation(expr));
        }
        let bindings = &effective_bindings;
        let operand = |value: &Expr| if include_operands {
            self.expr_throws(value, bindings, class_context)
        } else { ThrownTypes::default() };
        let operands = |values: &[Expr]| if include_operands {
            self.expr_list_throws(values, bindings, class_context)
        } else { ThrownTypes::default() };
        match &expr.kind {
            ExprKind::Throw(inner) => operand(inner)
                .combined(self.thrown_value_types(inner, bindings, class_context)),
            ExprKind::Negate(inner) | ExprKind::BitNot(inner) => {
                let thrown = operand(inner);
                if self.has_internal_object_operators && !effects::literal_scalar_operand(inner) {
                    thrown.combined(ThrownTypes::unknown())
                } else { thrown }
            }
            ExprKind::Not(inner) => operand(inner).combined(self.internal_conversion_throws(inner)),
            ExprKind::ErrorSuppress(inner)
            | ExprKind::PtrCast { expr: inner, .. } => operand(inner),
            ExprKind::Spread(inner) => {
                let evaluated = operand(inner);
                if matches!(inner.kind, ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_)) {
                    evaluated
                } else {
                    evaluated.combined(ThrownTypes::unknown())
                }
            }
            ExprKind::Print(inner) => operand(inner)
                .combined(self.string_conversion_throws(inner, class_context))
                .combined(host_output_throws()),
            ExprKind::Cast { target, expr: inner } => {
                let mut thrown = operand(inner);
                if matches!(target, CastType::String) {
                    thrown = thrown.combined(self.string_conversion_throws(inner, class_context));
                } else if matches!(target, CastType::Bool | CastType::Array) {
                    thrown = thrown.combined(self.internal_conversion_throws(inner));
                }
                thrown
            }
            ExprKind::Clone(inner) | ExprKind::YieldFrom(inner) => operand(inner)
                .combined(ThrownTypes::unknown()),
            ExprKind::BinaryOp { left, op, right } => {
                let mut thrown = operand(left)
                    .combined(operand(right));
                if self.has_internal_object_operators && effects::internal_arithmetic_candidate(left, op, right) {
                    thrown = thrown.combined(ThrownTypes::unknown());
                } else if matches!(op, BinOp::And | BinOp::Or | BinOp::Xor) {
                    thrown = thrown.combined(self.internal_conversion_throws(left))
                        .combined(self.internal_conversion_throws(right));
                } else if let Some(class_name) = binary_op_exact_throw_type(left, op, right) {
                    thrown = thrown.combined(ThrownTypes::exact(class_name));
                } else if binary_op_has_dynamic_throw(left, op, right) {
                    thrown = thrown.combined(ThrownTypes::unknown());
                }
                if effects::array_arithmetic_candidate(left, op, right) {
                    thrown = thrown.combined(ThrownTypes::exact("TypeError"));
                }
                if matches!(op, BinOp::Concat) {
                    thrown = thrown
                        .combined(self.string_conversion_throws(left, class_context))
                        .combined(self.string_conversion_throws(right, class_context));
                }
                thrown
            }
            ExprKind::FunctionCall { name, args } => {
                let name = self.canonical_exception_function_name(name.as_str());
                let mut thrown = operands(args);
                // `unset` is a PHP language CONSTRUCT the parser models as a call node, not a
                // callee this analysis dispatches on: it retires the storage it names.
                if name.eq_ignore_ascii_case("unset") {
                    return args.iter().fold(thrown, |thrown, target|
                        thrown.combined(self.local_retirement_throws(target)));
                }
                thrown = thrown.combined(self.operand_cleanup_throws(args, class_context));
                if entry_check_throws(self.function_object_ref_checks.get(name).copied(), args) {
                    thrown = thrown.combined(ThrownTypes::exact("TypeError"));
                }
                if self.function_unresolved_defaults.contains(name)
                    || self.function_error_defaults.get(name).is_some_and(|signature|
                        method_defaults::can_throw(signature, args, expr.span))
                {
                    thrown = thrown.combined(ThrownTypes::unknown());
                }
                if let Some(summary) = self.function_throws.get(name) {
                    return thrown.combined(summary.clone());
                }
                // A builtin the compile target lacks compiles to PHP's
                // `Error: Call to undefined function name()`. Other unknown names stay on the
                // conservative path below: this analysis may not see every declaration.
                if crate::builtins::registry::lookup(name).is_some()
                    && !self.function_target_exists(name)
                {
                    return thrown.combined(ThrownTypes::exact("Error"));
                }
                if function_call_effect(name, args).may_throw {
                    thrown = thrown.combined(ThrownTypes::unknown());
                }
                thrown
            }
            ExprKind::NewObject { class_name, args } => operands(args)
                .combined(self.operand_cleanup_throws(args, class_context))
                .combined(self.constructor_throws(class_name.as_str(), args, expr.span)),
            ExprKind::NewScopedObject { receiver, args } => {
                let mut thrown = operands(args)
                    .combined(self.operand_cleanup_throws(args, class_context));
                if let Some(class_name) = resolve_exception_receiver(receiver, class_context) {
                    thrown = thrown.combined(self.constructor_throws(&class_name, args, expr.span));
                } else {
                    thrown = thrown.combined(ThrownTypes::unknown());
                }
                thrown
            }
            ExprKind::StaticMethodCall {
                receiver,
                method,
                args,
            } => {
                let mut thrown = operands(args)
                    .combined(self.operand_cleanup_throws(args, class_context));
                if let Some(class_name) = resolve_exception_receiver(receiver, class_context) {
                    if self.resolve_method_value(&class_name, method, &self.static_method_unresolved_defaults) == Some(true) {
                        thrown = thrown.combined(ThrownTypes::unknown());
                    }
                    if let Some(signature) = self.resolve_method_value(
                        &class_name, method, &self.static_method_error_defaults,
                    ) {
                        thrown = thrown.combined(method_defaults::selected_default_throws(&signature, args, expr.span));
                    }
                    if entry_check_throws(
                        self.resolve_method_value(&class_name, method, &self.static_method_object_ref_checks),
                        args,
                    ) {
                        thrown = thrown.combined(ThrownTypes::exact("TypeError"));
                    }
                    if let Some(summary) = self.resolve_method_value(
                        &class_name,
                        method,
                        &self.static_method_throws,
                    ) {
                        return thrown.combined(summary);
                    }
                }
                if expr_effect(expr).may_throw {
                    thrown = thrown.combined(ThrownTypes::unknown());
                }
                thrown
            }
            ExprKind::MethodCall {
                object,
                method,
                args,
            }
            | ExprKind::NullsafeMethodCall {
                object,
                method,
                args,
            } => {
                let mut thrown = operand(object)
                    .combined(operands(args))
                    .combined(self.operand_cleanup_throws(args, class_context))
                    // A `(new C())->m()` receiver temporary is retired by this call site.
                    .combined(self.temporary_destruction_throws(object, class_context));
                if let Some(class_name) = exact_receiver_class(object, class_context) {
                    if self.method_call_is_inaccessible(&class_name, method, class_context) {
                        thrown = thrown.combined(ThrownTypes::exact("Error"));
                    }
                    if self.resolve_method_value(&class_name, method, &self.instance_method_unresolved_defaults) == Some(true) {
                        thrown = thrown.combined(ThrownTypes::unknown());
                    }
                    if let Some(signature) = self.resolve_method_value(
                        &class_name, method, &self.instance_method_error_defaults,
                    ) {
                        thrown = thrown.combined(method_defaults::selected_default_throws(&signature, args, expr.span));
                    }
                    if entry_check_throws(
                        self.resolve_method_value(&class_name, method, &self.instance_method_object_ref_checks),
                        args,
                    ) {
                        thrown = thrown.combined(ThrownTypes::exact("TypeError"));
                    }
                    if let Some(summary) = self.resolve_method_value(
                        &class_name,
                        method,
                        &self.instance_method_throws,
                    ) {
                        return thrown.combined(summary);
                    }
                }
                if expr_effect(expr).may_throw {
                    thrown = thrown.combined(ThrownTypes::unknown());
                }
                thrown
            }
            ExprKind::ExprCall { callee, args } => operand(callee)
                .combined(operands(args))
                .combined(self.operand_cleanup_throws(args, class_context))
                .combined(self.callable_value_retirement_throws(callee, class_context))
                .combined(self.callable_expr_throws(callee, bindings, class_context)),
            ExprKind::Pipe { value, callable } => operand(value)
                .combined(operand(callable))
                .combined(self.temporary_destruction_throws(value, class_context))
                .combined(self.callable_value_retirement_throws(callable, class_context))
                .combined(self.callable_expr_throws(callable, bindings, class_context))
                // Binding the piped value runs the scalar-parameter check: a `TypeError`, or
                // whatever an error handler or `__toString()` it reaches throws.
                .combined(if callable_value_binding_effect(callable, std::slice::from_ref(value.as_ref())).may_throw {
                    ThrownTypes::unknown()
                } else { ThrownTypes::default() }),
            // `nope(...)` over a function that does not exist raises PHP's `Error` when evaluated.
            ExprKind::FirstClassCallable(CallableTarget::Function(name))
                if !self.function_target_exists(name.as_str()) =>
            {
                ThrownTypes::exact("Error")
            }
            ExprKind::Closure { .. } | ExprKind::FirstClassCallable(_) => ThrownTypes::default(),
            ExprKind::ArrayLiteral(items) => operands(items),
            ExprKind::ArrayLiteralAssoc(items) => items.iter().fold(
                ThrownTypes::default(),
                |thrown, (key, value)| {
                    thrown
                        .combined(operand(key))
                        .combined(operand(value))
                },
            ),
            ExprKind::Ternary {
                condition,
                then_expr,
                else_expr,
            } => operand(condition)
                .combined(self.internal_conversion_throws(condition))
                .combined(operand(then_expr))
                .combined(operand(else_expr)),
            ExprKind::ShortTernary { value, default } => operand(value)
                .combined(self.internal_conversion_throws(value))
                .combined(operand(default)),
            ExprKind::NullCoalesce { value, default } => operand(value)
                .combined(operand(default)),
            ExprKind::Match {
                subject,
                arms,
                default,
            } => {
                let mut thrown = operand(subject);
                for (patterns, value) in arms {
                    thrown = thrown
                        .combined(operands(patterns))
                        .combined(operand(value));
                }
                if let Some(default) = default {
                    thrown = thrown.combined(operand(default));
                }
                thrown
            }
            ExprKind::Assignment {
                target,
                value,
                result_target,
                prelude,
                ..
            } => if include_operands { self.block_throws(prelude, bindings, class_context) } else { ThrownTypes::default() }
                .combined(operand(target))
                .combined(operand(value))
                .combined(typed_local_store_throws(value))
                // The assignment retires whatever the target held before this write.
                .combined(if let ExprKind::Variable(name) = &target.kind {
                    self.local_retirement_throws(target).combined(if is_reference_volatile(name) {
                        ThrownTypes::unknown()
                    } else { ThrownTypes::default() })
                } else { ThrownTypes::unknown() })
                .combined(
                    result_target
                        .as_deref()
                        .map(|expr| operand(expr))
                        .unwrap_or_default(),
                ),
            // A declared `int` local's `++`/`--` refuses an overflowed step.
            ExprKind::PreIncrement(name)
            | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name)
            | ExprKind::PostDecrement(name) => typed_local_store_throws(expr)
                .combined(if is_reference_volatile(name) {
                    ThrownTypes::unknown()
                } else { ThrownTypes::default() }),
            _ if !include_operands && matches!(expr.kind,
                ExprKind::NamedArg { .. }) => ThrownTypes::default(),
            _ if expr_effect(expr).may_throw => ThrownTypes::unknown(),
            _ => ThrownTypes::default(),
        }
    }

    /// Whether `name` is a user function of the program or a builtin available for the target.
    fn function_target_exists(&self, name: &str) -> bool {
        let builtin = crate::builtins::registry::lookup(name).is_some();
        self.function_throws.contains_key(name)
            || self.function_names.contains_key(&php_symbol_key(name))
            || (builtin
                && crate::optimize::active_compile_target().is_none_or(|target| {
                    crate::types::checker::builtins::builtin_is_available_for_target(name, target)
                }))
            || (!builtin && crate::name_resolver::is_builtin_function(name))
    }

    /// Reuses a declaration's canonical spelling for PHP's case-insensitive function lookup.
    fn canonical_exception_function_name<'a>(&'a self, name: &'a str) -> &'a str {
        self.function_throws.get_key_value(name).map(|(key, _)| key.as_str())
            .or_else(|| self.function_names.get(&php_symbol_key(name)).map(String::as_str))
            .unwrap_or(name)
    }

    /// Computes throws from a source-order expression list.
    fn expr_list_throws(
        &self,
        exprs: &[Expr],
        bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>,
    ) -> ThrownTypes {
        exprs.iter().fold(ThrownTypes::default(), |thrown, expr| {
            thrown.combined(self.expr_throws(expr, bindings, class_context))
        })
    }

    /// Infers the throwable value supplied to `throw`, including caught-variable domains.
    fn thrown_value_types(
        &self,
        expr: &Expr,
        bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>,
    ) -> ThrownTypes {
        match &expr.kind {
            ExprKind::NewObject { class_name, .. } => ThrownTypes::exact(class_name.as_str()),
            ExprKind::NewScopedObject { receiver, .. } => resolve_exception_receiver(receiver, class_context)
                .map(|class_name| ThrownTypes::exact(&class_name))
                .unwrap_or_else(ThrownTypes::unknown),
            ExprKind::Variable(name) => bindings
                .get(name)
                .cloned()
                .unwrap_or_else(ThrownTypes::unknown),
            ExprKind::ErrorSuppress(inner) => {
                self.thrown_value_types(inner, bindings, class_context)
            }
            ExprKind::Assignment { value, .. } => {
                self.thrown_value_types(value, bindings, class_context)
            }
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => self
                .thrown_value_types(then_expr, bindings, class_context)
                .combined(self.thrown_value_types(else_expr, bindings, class_context)),
            ExprKind::ShortTernary { value, default }
            | ExprKind::NullCoalesce { value, default } => self
                .thrown_value_types(value, bindings, class_context)
                .combined(self.thrown_value_types(default, bindings, class_context)),
            ExprKind::Match { arms, default, .. } => {
                let mut thrown = arms.iter().fold(ThrownTypes::default(), |thrown, (_, value)| {
                    thrown.combined(self.thrown_value_types(value, bindings, class_context))
                });
                if let Some(default) = default {
                    thrown = thrown.combined(self.thrown_value_types(default, bindings, class_context));
                }
                thrown
            }
            _ => ThrownTypes::unknown(),
        }
    }

    /// Resolves direct closure/FCC callable throws, retaining unknown aliases conservatively.
    fn callable_expr_throws(
        &self,
        callee: &Expr,
        bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>,
    ) -> ThrownTypes {
        match &callee.kind {
            ExprKind::Closure { params, return_type, body, variadic, variadic_by_ref,
                captures, capture_refs, by_ref_return, .. } => {
                let mut references = reference_parameter_names(params, variadic.as_deref(), *variadic_by_ref);
                references.extend(capture_refs.iter().cloned());
                let values = closure_value_binding_names(params, captures, capture_refs,
                    variadic.as_deref(), *variadic_by_ref);
                let facts = ReturnBoundaryFacts::new(return_type.as_ref(),
                    params.iter().map(|(name, hint, ..)| (name.as_str(), hint.as_ref())), body);
                // The callee owns different locals even when their spellings match the caller.
                let mut callee_analysis;
                let analysis = if self.checker_retirement_types.is_some() {
                    callee_analysis = self.clone();
                    callee_analysis.checker_retirement_types = None;
                    &callee_analysis
                } else { self };
                with_return_boundary_facts(Some(&facts), || with_reference_value_scope(values, ||
                    with_reference_parameter_scope(*by_ref_return, references, ||
                        analysis.block_throws(body, bindings, class_context))))
            }
            ExprKind::FirstClassCallable(CallableTarget::Function(name)) => self
                .function_throws
                .get(self.canonical_exception_function_name(name.as_str()))
                .cloned()
                .unwrap_or_else(ThrownTypes::unknown),
            _ => ThrownTypes::unknown(),
        }
    }

    /// Resolves constructor-body throws or conservatively classifies external builtin constructors.
    fn constructor_throws(&self, class_name: &str, args: &[Expr], span: crate::span::Span) -> ThrownTypes {
        let entry_check = if self.resolve_method_value(
            class_name,
            "__construct",
            &self.instance_method_object_ref_checks,
        ).is_some() {
            ThrownTypes::exact("TypeError")
        } else {
            ThrownTypes::default()
        };
        let mut entry_check = if self.constructor_default_errors.contains(&php_symbol_key(class_name)) {
            entry_check.combined(ThrownTypes::exact("Error"))
        } else {
            entry_check
        };
        if self.resolve_method_value(class_name, "__construct", &self.instance_method_unresolved_defaults) == Some(true)
            || self.initialization_reports.contains(&php_symbol_key(class_name))
        {
            entry_check = entry_check.combined(ThrownTypes::unknown());
        }
        if let Some(signature) = self.resolve_method_value(
            class_name, "__construct", &self.instance_method_error_defaults,
        ) {
            entry_check = entry_check.combined(method_defaults::selected_default_throws(&signature, args, span));
        }
        if let Some(required) = self.resolve_method_value(
            class_name, "__construct", &self.constructor_required,
        ) {
            let plain_positional = args.iter().all(|arg| !matches!(
                arg.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. }));
            if plain_positional && args.len() < required {
                entry_check = entry_check.combined(ThrownTypes::exact("ArgumentCountError"));
            }
        }
        if let Some(summary) = self.resolve_method_value(
            class_name,
            "__construct",
            &self.instance_method_throws,
        ) {
            return entry_check.combined(summary);
        }
        if self
            .hierarchy
            .method_lookup_is_closed(class_name)
            && (self.hierarchy.is_declared_class(class_name)
                || self.hierarchy.is_subtype(class_name, "Throwable"))
        {
            entry_check
        } else {
            entry_check.combined(ThrownTypes::unknown())
        }
    }

    /// Whether calling `method` on an instance of `class_name` from `class_context` breaks PHP
    /// visibility, which throws `Error` before the method runs. (The checker already rejects a
    /// static call by name that breaks it, so only instance calls need this.)
    ///
    /// Walks the parent chain to the declaring class. A method it cannot find, or a trait
    /// barrier on the way, answers `false`: the caller then keeps its other evidence.
    fn method_call_is_inaccessible(
        &self,
        class_name: &str,
        method: &str,
        class_context: Option<&ExceptionClassContext>,
    ) -> bool {
        use crate::parser::ast::Visibility;
        let mut current = Some(class_name.to_string());
        let mut seen = HashSet::new();
        while let Some(class_name) = current {
            let class_key = php_symbol_key(&class_name);
            if !seen.insert(class_key.clone()) {
                return false;
            }
            if let Some(visibility) = self.method_visibilities.get(&method_effect_key(&class_name, method)) {
                let scope = class_context.map(|context| context.class_name.as_str());
                return match visibility {
                    Visibility::Public => false,
                    Visibility::Private => {
                        scope.is_none_or(|scope| php_symbol_key(scope) != class_key)
                    }
                    // PHP accepts a protected call when the calling class and the declaring
                    // class share the declaring class's hierarchy, in either direction.
                    Visibility::Protected => scope.is_none_or(|scope| {
                        !self.hierarchy.is_subtype(scope, &class_name)
                            && !self.hierarchy.is_subtype(&class_name, scope)
                    }),
                };
            }
            if self.hierarchy.class_has_trait_method_barrier(&class_name) {
                return false;
            }
            current = self.hierarchy.parents.get(&class_key).cloned();
        }
        false
    }

    /// Resolves inherited exact-class method metadata through the parent chain.
    fn resolve_method_value<T: Clone>(
        &self,
        class_name: &str,
        method: &str,
        values: &HashMap<String, T>,
    ) -> Option<T> {
        let mut current = Some(class_name.to_string());
        let mut seen = HashSet::new();
        while let Some(class_name) = current {
            let class_key = php_symbol_key(&class_name);
            if !seen.insert(class_key.clone()) {
                return None;
            }
            let method_key = method_effect_key(&class_name, method);
            if let Some(value) = values.get(&method_key) {
                return Some(value.clone());
            }
            if self
                .hierarchy
                .class_has_trait_method_barrier(&class_name)
            {
                return None;
            }
            current = self.hierarchy.parents.get(&class_key).cloned();
        }
        None
    }

    /// Routes a throwable summary through source-order catch clauses and returns uncaught flow.
    fn route_catches(
        &self,
        mut remaining: ThrownTypes,
        catches: &[crate::parser::ast::CatchClause],
        class_context: Option<&ExceptionClassContext>,
    ) -> (Vec<CatchReachability>, ThrownTypes) {
        let mut routes = Vec::with_capacity(catches.len());
        for catch in catches {
            let handler_types: Vec<String> = catch
                .exception_types
                .iter()
                .map(|name| resolve_catch_handler_type(name.as_str(), class_context))
                .collect();
            let handler_refs: Vec<&str> = handler_types.iter().map(String::as_str).collect();
            let (incoming, next_remaining) =
                self.split_for_handlers(remaining, &handler_refs);
            routes.push(CatchReachability { incoming });
            remaining = next_remaining;
        }
        (routes, remaining)
    }

    /// Splits one throwable summary into values matched and not matched by a multi-catch.
    fn split_for_handlers(
        &self,
        thrown: ThrownTypes,
        handlers: &[&str],
    ) -> (ThrownTypes, ThrownTypes) {
        let mut matched = ThrownTypes::default();
        let mut remaining = ThrownTypes::default();
        for exact in thrown.exact {
            if handlers
                .iter()
                .any(|handler| self.hierarchy.is_subtype(&exact, handler))
            {
                matched.exact.insert(exact);
            } else {
                remaining.exact.insert(exact);
            }
        }
        for domain in thrown.domains {
            for handler in handlers {
                if domain_can_match(&self.hierarchy, &domain, handler) {
                    matched.domains.insert(intersect_domain(&self.hierarchy, &domain, handler));
                }
            }
            if !handlers
                .iter()
                .any(|handler| self.hierarchy.is_subtype(&domain.upper, handler))
            {
                let mut unmatched = domain;
                unmatched
                    .excluded
                    .extend(handlers.iter().map(|handler| (*handler).to_string()));
                if !domain_is_empty(&self.hierarchy, &unmatched) {
                    remaining.domains.insert(unmatched);
                }
            }
        }
        (matched, remaining)
    }

    /// Returns catch reachability for an already-optimized try body.
    fn catch_reachability(
        &self,
        try_body: &[Stmt],
        catches: &[crate::parser::ast::CatchClause],
        bindings: &HashMap<String, ThrownTypes>,
        class_context: Option<&ExceptionClassContext>,
    ) -> Vec<CatchReachability> {
        self.route_catches(
            self.block_throws(try_body, bindings, class_context),
            catches,
            class_context,
        )
        .0
    }

    /// Returns whether two throwable summaries have at least one possible common value.
    pub(super) fn summaries_overlap(&self, left: &ThrownTypes, right: &ThrownTypes) -> bool {
        left.exact.iter().any(|left_type| {
            right.exact.contains(left_type)
                || right
                    .domains
                    .iter()
                    .any(|domain| exact_in_domain(&self.hierarchy, left_type, domain))
        }) || right.exact.iter().any(|right_type| {
            left.domains
                .iter()
                .any(|domain| exact_in_domain(&self.hierarchy, right_type, domain))
        }) || left.domains.iter().any(|left_domain| {
            right.domains.iter().any(|right_domain| {
                domains_overlap(&self.hierarchy, left_domain, right_domain)
            })
        })
    }
}

/// Removes caught-variable domains that a statement or expression may rewrite.
fn invalidate_throw_bindings(
    bindings: &mut HashMap<String, ThrownTypes>,
    invalidation: Invalidation,
) {
    match invalidation {
        Invalidation::Names(names) => {
            for name in names {
                bindings.remove(&name);
            }
        }
        Invalidation::All => bindings.clear(),
    }
}

/// Creates empty fixed-point summaries for a collection of callable names.
fn empty_summaries<'a>(names: impl Iterator<Item = &'a String>) -> HashMap<String, ThrownTypes> {
    names
        .map(|name| (name.clone(), ThrownTypes::default()))
        .collect()
}

/// Returns a guaranteed operator failure class when the right operand proves the failure.
fn binary_op_exact_throw_type(
    left: &Expr,
    op: &BinOp,
    right: &Expr,
) -> Option<&'static str> {
    let left_is_numeric_literal = matches!(
        &left.kind,
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
    );
    match op {
        BinOp::Div | BinOp::Mod
            if left_is_numeric_literal
                && (matches!(&right.kind, ExprKind::IntLiteral(0))
                    || matches!(&right.kind, ExprKind::FloatLiteral(value) if *value == 0.0)) =>
        {
            Some("DivisionByZeroError")
        }
        BinOp::ShiftLeft | BinOp::ShiftRight
            if matches!(&left.kind, ExprKind::IntLiteral(_))
                && matches!(&right.kind, ExprKind::IntLiteral(value) if *value < 0) =>
        {
            Some("ArithmeticError")
        }
        _ => None,
    }
}

/// Returns whether an operator may fail but runtime operand types prevent an exact class claim.
fn binary_op_has_dynamic_throw(left: &Expr, op: &BinOp, right: &Expr) -> bool {
    match op {
        BinOp::Eq | BinOp::NotEq => {
            !effects::literal_scalar_operand(left) || !effects::literal_scalar_operand(right)
        }
        BinOp::Div | BinOp::Mod => !matches!(
            &right.kind,
            ExprKind::IntLiteral(value) if *value != 0
        ) && !matches!(
            &right.kind,
            ExprKind::FloatLiteral(value) if *value != 0.0
        ) && binary_op_exact_throw_type(left, op, right).is_none(),
        BinOp::ShiftLeft | BinOp::ShiftRight => !matches!(
            &right.kind,
            ExprKind::IntLiteral(value) if *value >= 0
        ) && binary_op_exact_throw_type(left, op, right).is_none(),
        _ => false,
    }
}

/// Resolves named/self/parent receivers; late-bound static remains non-exact.
fn resolve_exception_receiver(
    receiver: &crate::parser::ast::StaticReceiver,
    class_context: Option<&ExceptionClassContext>,
) -> Option<String> {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        crate::parser::ast::StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        crate::parser::ast::StaticReceiver::Named(name) => Some(name.as_str().to_string()),
        crate::parser::ast::StaticReceiver::Self_ => {
            class_context.map(|context| context.class_name.clone())
        }
        crate::parser::ast::StaticReceiver::Parent => {
            class_context.and_then(|context| context.parent_name.clone())
        }
        crate::parser::ast::StaticReceiver::Static => None,
        crate::parser::ast::StaticReceiver::Dynamic(_) => None,
    }
}

/// Resolves `self` and `parent` catch types through the current lexical class context.
fn resolve_catch_handler_type(
    handler: &str,
    class_context: Option<&ExceptionClassContext>,
) -> String {
    match handler {
        "self" => class_context
            .map(|context| context.class_name.clone())
            .unwrap_or_else(|| handler.to_string()),
        "parent" => class_context
            .and_then(|context| context.parent_name.clone())
            .unwrap_or_else(|| handler.to_string()),
        _ => handler.to_string(),
    }
}

/// Resolves expression receiver forms whose runtime class is statically exact.
fn exact_receiver_class(
    object: &Expr,
    class_context: Option<&ExceptionClassContext>,
) -> Option<String> {
    match &object.kind {
        ExprKind::NewObject { class_name, .. } => Some(class_name.as_str().to_string()),
        ExprKind::NewScopedObject { receiver, .. } => {
            resolve_exception_receiver(receiver, class_context)
        }
        // `$this` can name a subclass instance whose override has a different
        // throw summary. Keep it unknown until dispatch metadata proves the
        // receiver or method is closed.
        ExprKind::This => None,
        _ => None,
    }
}

/// Adds external host callback throws to the existing native approximation.
/// Chunked native ob_start callbacks still need callback-aware exception analysis.
fn host_output_throws() -> ThrownTypes {
    if output::output_may_throw() { ThrownTypes::unknown() } else { ThrownTypes::default() }
}

/// Reports whether the first `new` of `class_name` may raise a deprecation from its class
/// initialization: its own or an ancestor's defaults or constants, or the constants of an
/// interface it implements, read a deprecated global constant or any class constant (which
/// may itself read one). An error handler can throw from that notice, so the `new` may throw.
/// Conservative: it only keeps a `catch` alive.
fn initialization_may_report(
    classes: &HashMap<String, crate::types::ClassInfo>,
    interfaces: &HashMap<String, InterfaceInfo>,
    class_name: &str,
) -> bool {
    let reads = reads_reporting_constant;
    let interface_reports = |name: &str| {
        let mut queue = vec![name.to_string()];
        let mut seen = HashSet::new();
        while let Some(name) = queue.pop() {
            if !seen.insert(php_symbol_key(&name)) {
                continue;
            }
            let Some(interface) = interfaces.get(name.trim_start_matches('\\')) else { continue };
            if interface.constants.values().any(|expr| reads(expr)) {
                return true;
            }
            queue.extend(interface.parents.iter().cloned());
        }
        false
    };
    let mut current = Some(class_name.to_string());
    let mut depth = 0;
    while let Some(name) = current {
        let Some(class) = classes.get(&name) else { return false };
        if class.defaults.iter().chain(class.static_defaults.iter()).flatten().any(|expr| reads(expr))
            || class.constants.values().any(|expr| reads(expr))
            || class.interfaces.iter().any(|interface| interface_reports(interface))
        {
            return true;
        }
        depth += 1;
        if depth > classes.len() {
            return false;
        }
        current = class.parent.clone();
    }
    false
}

/// Reports whether `expr` reads a deprecated global constant or any class constant.
fn reads_reporting_constant(expr: &Expr) -> bool {
    let mut found = false;
    crate::ir_lower::visit_constant_reads(expr, &mut |read| {
        found = found
            || match &read.kind {
                ExprKind::ConstRef(name) => elephc_builtin_contract::global_constant_deprecation(name.as_str()).is_some(),
                _ => true,
            };
    });
    found
}

/// The argument list of a call expression, empty for any other expression.
pub(super) fn call_args(expr: &Expr) -> &[Expr] {
    match &expr.kind {
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::ExprCall { args, .. }
        | ExprKind::MethodCall { args, .. }
        | ExprKind::NullsafeMethodCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewScopedObject { args, .. } => args.as_slice(),
        _ => &[],
    }
}
