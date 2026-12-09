//! Purpose:
//! Shares typed exception routing with checker control-flow snapshots.
//!
//! Called from:
//! - Checker initialization and operation-boundary exception recording.
//! - Loop-entry stabilization when selecting reachable catch bindings.
//!
//! Key details:
//! - Operand throws are recorded when the checker evaluates each operand.
//! - Opaque throwable domains retain first-match handler exclusions across nested tries.
//! - Block queries include operands and retain the current lexical return-boundary profile.

use super::*;

thread_local! {
    /// [`CheckerExceptionAnalysis`] builds on this thread, so the complexity gates can pin them to
    /// the number of checker passes instead of the program size.
    pub(crate) static BUILD_COUNT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Immutable callable summaries reused throughout a checker run.
pub(crate) struct CheckerExceptionAnalysis {
    effects: CallableEffectAnalysis,
    analysis: ExceptionFlowAnalysis,
    signatures: Rc<ByRefSignatures>,
}

/// Exact classes and constrained unknown domains crossing one control-flow edge.
#[derive(Clone)]
pub(crate) struct CheckerThrownTypes(ThrownTypes);

impl CheckerExceptionAnalysis {
    /// Counts the callable summaries (effects and thrown types) that differ from `other`.
    pub(crate) fn differing_summaries(&self, other: &Self) -> usize {
        self.effects.differing_summaries(&other.effects) + self.analysis.differing_summaries(&other.analysis)
    }

    /// Reports the comparison's own throws after a switch label has been evaluated.
    pub(crate) fn switch_comparison_throws(&self, subject: &Expr, pattern: &Expr) -> CheckerThrownTypes {
        CheckerThrownTypes(if binary_op_has_dynamic_throw(subject, &BinOp::Eq, pattern) {
            ThrownTypes::unknown()
        } else { ThrownTypes::default() })
    }

    /// Computes AST summaries with registered nominal parents before body checking.
    pub(crate) fn new(program: &Program, registered_parents: &[(String, String)]) -> Self {
        BUILD_COUNT.with(|count| count.set(count.get() + 1));
        crate::optimize::without_guard_query_log(|| Self::build(program, registered_parents))
    }

    /// Builds the summaries; the guard query log is suspended by the caller.
    fn build(program: &Program, registered_parents: &[(String, String)]) -> Self {
        let effects = CallableEffectAnalysis::from_program(program);
        let analysis = with_callable_effect_analysis(&effects, ||
            ExceptionFlowAnalysis::from_program_with_registered_parents(program, None, registered_parents));
        Self { effects, analysis, signatures: Rc::new(collect_by_ref_signatures(program)) }
    }

    /// Reports throws from this operation after its operands have already been evaluated.
    pub(crate) fn operation_throws(&self, expr: &Expr, class: Option<&str>) -> CheckerThrownTypes {
        crate::optimize::note_analysis_query();
        // Process termination skips finally. Exceptions from an exit argument are recorded
        // separately when that argument is evaluated.
        if Self::is_process_exit(expr) {
            return CheckerThrownTypes(ThrownTypes::default());
        }
        let context = class.map(|name| ExceptionClassContext {
            class_name: name.to_string(),
            parent_name: self.analysis.hierarchy.parents.get(&php_symbol_key(name)).cloned(),
        });
        CheckerThrownTypes(with_callable_effect_analysis(&self.effects, ||
            self.analysis.expr_throws_at_boundary(expr, &HashMap::default(), context.as_ref(), false)))
    }

    /// Recognizes process exits whose argument effects were recorded separately.
    fn is_process_exit(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::ErrorSuppress(inner) => Self::is_process_exit(inner),
            ExprKind::FunctionCall { name, .. } => matches!(php_symbol_key(name.as_str()).as_str(), "exit" | "die"),
            _ => false,
        }
    }

    /// Reports callbacks and cleanup owned by a statement, excluding evaluated operands.
    pub(crate) fn statement_throws(&self, stmt: &Stmt, class: Option<&str>, retired_type: Option<&PhpType>, reference_write: Option<bool>) -> CheckerThrownTypes {
        crate::optimize::note_analysis_query();
        if matches!(&stmt.kind, StmtKind::ExprStmt(expr) if Self::is_process_exit(expr)) {
            return CheckerThrownTypes(ThrownTypes::default());
        }
        let context = class.map(|name| ExceptionClassContext {
            class_name: name.to_string(),
            parent_name: self.analysis.hierarchy.parents.get(&php_symbol_key(name)).cloned(),
        });
        CheckerThrownTypes(with_callable_effect_analysis(&self.effects, ||
            self.analysis.stmt_throws_at_boundary(stmt, &HashMap::default(), context.as_ref(), false, retired_type, reference_write)))
    }

    /// Reports destruction of a binding's old value before an implicit replacement.
    pub(crate) fn retirement_throws(&self, retired_type: &PhpType) -> CheckerThrownTypes {
        crate::optimize::note_analysis_query();
        CheckerThrownTypes(self.analysis.type_destruction_throws(retired_type))
    }

    /// Creates an isolated query with loop-wide upper bounds for local retirement.
    pub(crate) fn catch_query(&self, types: crate::types::TypeEnv) -> CheckerCatchAnalysis<'_> {
        crate::optimize::note_analysis_query();
        CheckerCatchAnalysis {
            effects: &self.effects,
            analysis: &self.analysis,
            retirement_types: Rc::new(types),
        }
    }

    /// Batches caller writes under shared signatures, including named and spread references.
    pub(crate) fn caller_writes(&self, expressions: &[&Expr], function_scope: bool) -> Option<HashSet<String>> {
        crate::optimize::note_analysis_query();
        let collect = || with_callable_effect_analysis(&self.effects, ||
            with_by_ref_signatures(Rc::clone(&self.signatures), || {
                let mut written = HashSet::default();
                for expr in expressions {
                    // Deletion cannot introduce a destructible value. Nested operand calls
                    // are collected separately and retain their own invalidations.
                    if matches!(&expr.kind, ExprKind::FunctionCall { name, .. }
                        if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("unset"))
                    { continue; }
                    match expr_invalidation(expr) {
                        Invalidation::Names(names) => written.extend(names),
                        Invalidation::All => return None,
                    }
                }
                Some(written)
            }));
        if function_scope { with_function_scope(collect) } else { collect() }
    }

    /// Routes one edge through a multi-catch while retaining the uncaught domain.
    pub(crate) fn split(&self, thrown: CheckerThrownTypes, handlers: &[String])
        -> (CheckerThrownTypes, CheckerThrownTypes)
    {
        let handlers: Vec<&str> = handlers.iter().map(String::as_str).collect();
        let (caught, remaining) = self.analysis.split_for_handlers(thrown.0, &handlers);
        (CheckerThrownTypes(caught), CheckerThrownTypes(remaining))
    }
}

/// A frame-local exception query whose retirement bounds never affect shared summaries.
pub(crate) struct CheckerCatchAnalysis<'a> {
    effects: &'a CallableEffectAnalysis,
    analysis: &'a ExceptionFlowAnalysis,
    retirement_types: Rc<crate::types::TypeEnv>,
}

impl CheckerCatchAnalysis<'_> {
    /// Identifies source-order handlers reachable from operands, calls, and typed cleanup.
    pub(crate) fn catch_reachability(
        &self, body: &[Stmt], catches: &[crate::parser::ast::CatchClause], class: Option<&str>,
    ) -> Vec<bool> {
        let context = class.map(|name| ExceptionClassContext {
            class_name: name.to_string(),
            parent_name: self.analysis.hierarchy.parents.get(&php_symbol_key(name)).cloned(),
        });
        let types = Some(Rc::clone(&self.retirement_types));
        with_callable_effect_analysis(self.effects, || self.analysis.with_retirement_types(types, || {
            let thrown = self.analysis.block_throws(body, &HashMap::default(), context.as_ref());
            let (routes, _) = self.analysis.route_catches(thrown, catches, context.as_ref());
            routes.into_iter().map(|route| !route.incoming.is_empty()).collect()
        }))
    }
}

impl ExceptionFlowAnalysis {
    /// Returns the local upper bounds installed for the running query, if any.
    pub(super) fn retirement_types(&self) -> Option<Rc<crate::types::TypeEnv>> {
        self.checker_retirement_types.borrow().clone()
    }

    /// Runs `query` under `types`, restoring the bounds of the enclosing query afterwards.
    pub(super) fn with_retirement_types<R>(
        &self, types: Option<Rc<crate::types::TypeEnv>>, query: impl FnOnce() -> R,
    ) -> R {
        let previous = self.checker_retirement_types.replace(types);
        let result = query();
        self.checker_retirement_types.replace(previous);
        result
    }

    /// Uses a proven local upper bound, retaining unknown cleanup for other target shapes.
    pub(super) fn local_retirement_throws(&self, target: &Expr) -> ThrownTypes {
        let types = self.retirement_types();
        let ty = match &target.kind {
            ExprKind::Variable(name) => types.as_ref()
                .and_then(|types| types.get(name)),
            _ => None,
        };
        ty.map_or_else(|| self.overwrite_cleanup_throws(), |ty| self.type_destruction_throws(ty))
    }
}

impl CheckerThrownTypes {
    /// Keeps an explicitly thrown value conservative with respect to subclasses.
    pub(crate) fn from_value(ty: &PhpType, exact: bool) -> Self {
        Self(match ty {
            PhpType::Object(name) if exact => ThrownTypes::exact(name),
            PhpType::Object(name) => ThrownTypes::domain(name),
            _ => ThrownTypes::unknown(),
        })
    }

    /// Identifies operations with no exception edge.
    pub(crate) fn is_empty(&self) -> bool { self.0.is_empty() }

    /// Adds what a call's runtime scalar-parameter binding can throw (its `TypeError`, or any
    /// exception from an error handler or `__toString()`) when one of its arguments is among
    /// `sites`, the guarded arguments the checker has recorded so far.
    ///
    /// `operation_throws` consults the optimizer's installed set, which the pipeline only
    /// installs after type checking, so the checker has to add its own decisions here.
    pub(crate) fn with_scalar_guard_sites(
        self,
        expr: &Expr,
        sites: &crate::fast_hash::FastSet<crate::span::Span>,
    ) -> Self {
        if crate::optimize::binding_decisions::call_args_hit_scalar_guard_sites(
            super::call_args(expr), sites,
        ) {
            Self(self.0.combined(ThrownTypes::unknown()))
        } else if matches!(&expr.kind, ExprKind::Assignment { value, .. } if sites.contains(&value.span))
            || matches!(&expr.kind, ExprKind::PreIncrement(_) | ExprKind::PostIncrement(_)
                | ExprKind::PreDecrement(_) | ExprKind::PostDecrement(_))
                && sites.contains(&expr.span)
        {
            // An assignment expression whose value a declared scalar local checks, or an `int`
            // local's overflowing step (`Checker::bind_declared_scalar_local`).
            Self(self.0.combined(ThrownTypes::exact("TypeError")))
        } else { self }
    }

    /// Adds the `TypeError` a declared scalar local raises when `stmt` stores a value it checks
    /// and the checker has recorded that value among `sites` (`Checker::bind_declared_scalar_local`).
    ///
    /// Like `with_scalar_guard_sites`, this reads the checker's own decisions: the optimizer's
    /// installed set only exists after type checking.
    pub(crate) fn with_typed_local_store_site(
        self,
        stmt: &Stmt,
        sites: &crate::fast_hash::FastSet<crate::span::Span>,
    ) -> Self {
        match &stmt.kind {
            StmtKind::Assign { value, .. } | StmtKind::TypedAssign { value, .. }
                if sites.contains(&value.span) =>
            {
                Self(self.0.combined(ThrownTypes::exact("TypeError")))
            }
            _ => self,
        }
    }
}
