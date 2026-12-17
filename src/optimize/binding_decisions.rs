//! Purpose:
//! Carries checker binding decisions, mixed-storage names, and native buffer read proofs
//! into post-typecheck AST passes without losing their typing or ownership invariants.
//!
//! Called from:
//! - `crate::pipeline`, which installs the sets around post-typecheck optimization.
//! - `crate::optimize::control::binding_decisions`, the walker both CLONING passes ask before
//!   duplicating a node: `crate::optimize::control::dce`'s tail-sinking and the single-case switch
//!   rewrite in `crate::optimize::control::switch`.
//! - `crate::optimize::propagate`, whose constant substitution would otherwise replace a read of
//!   a boxed local with a literal.
//!
//! Key details:
//! - The checker records `local_bind_kill_sites` / `local_retype_sites` / `mixed_storage_store_sites`
//!   BY SPAN, and EIR lowering consults them by span at every `unset` argument and every
//!   assignment. A pass that clones an AST node clones its span, so both copies then answer to the
//!   same decision — and abandoning a binding is not idempotent (it releases the old value and
//!   re-binds the name to a fresh slot), so the second copy is lowered against the FIRST copy's
//!   post-rebind state.
//! - The mixed-storage NAMES are a separate fact with a separate consumer. A marked local is bound
//!   `mixed` for its whole frame and every read of it must observe that type; substituting a
//!   literal at a read hands lowering a CONCRETE type the checker never approved, which is how
//!   `$a = 42/"hello" divergently; $a = 99; echo strlen($a);` reached the checked-builtin fast path
//!   with an `Int` operand and panicked the compiler.
//! - Installed as scoped thread-locals, matching `with_callable_effect_analysis` and
//!   `with_by_ref_signatures`. The SPAN set is installed around the prune, normalize AND dce
//!   phases, because the cloning passes live in all three. All sets are empty by default. The
//!   SPAN set has an explicit `is_empty()` fast path (`has_local_binding_decisions`) that keeps
//!   the scan off the hot path entirely; the NAME set has none — `local_has_mixed_storage` is a
//!   plain hash lookup, which on an empty set is already the cheapest thing it could do.
//! - The branch-boxed store sites are a subset of the store spans with one more consumer: DCE
//!   gives no tail to a branch statement that contains one. Such a store makes the local `mixed`
//!   on its own path only, and the tail was checked against the joined `mixed` type.
//! - Scalar-guard argument spans are installed around every post-typecheck phase: a call that can
//!   reject a `mixed` argument at run time stays `may_throw` even when the callee is pure.
//! - Buffer read proofs are installed only for propagation. They remove intrinsic warning-handler
//!   effects, never effects from evaluating a receiver or index or from a bounds failure.

use std::cell::RefCell;
use crate::fast_hash::FastSet as HashSet;

use crate::span::Span;

thread_local! {
    /// Spans carrying a checker local-binding decision, for the duration of one optimizer run.
    static ACTIVE_BINDING_DECISION_SPANS: RefCell<HashSet<Span>> = RefCell::new(HashSet::default());
    /// Local names the checker compiled as boxed `mixed` storage, for one optimizer run.
    static ACTIVE_MIXED_STORAGE_LOCALS: RefCell<HashSet<String>> = RefCell::new(HashSet::default());
    /// Store sites that box a local on one path of a branch (`CheckResult::branch_boxed_store_sites`).
    static ACTIVE_BRANCH_BOXED_STORE_SITES: RefCell<HashSet<Span>> = RefCell::new(HashSet::default());
    /// Indexed reads the checker proved cannot dispatch PHP warning handlers.
    static ACTIVE_BUFFER_READ_SITES: RefCell<HashSet<Span>> = RefCell::new(HashSet::default());
    /// Arguments whose parameter binding runs a runtime scalar-parameter `TypeError` check, and
    /// returned expressions a declared `string`/`float`/`bool` return checks the same way.
    static ACTIVE_SCALAR_GUARD_ARG_SITES: RefCell<HashSet<Span>> = RefCell::new(HashSet::default());
    /// Spans the installed guard set was asked about while a query log is active, so a caller
    /// can tell whether growing the set could change any answer it has already consumed.
    static GUARD_QUERY_LOG: RefCell<Option<HashSet<Span>>> = const { RefCell::new(None) };
}

/// What one body's walk consulted that a larger guard seed or other callee summaries could change.
///
/// The checker's answers about exceptions are functions of the installed guard spans and of the
/// callee summaries; a walk that asked neither is unaffected by either changing.
#[derive(Clone, Debug, Default)]
pub(crate) struct BodyProbes {
    /// Every span the installed guard set was asked about.
    pub(crate) spans: HashSet<Span>,
    /// How many times the exception analysis (callee summaries) was queried.
    pub(crate) analysis_queries: u32,
}

impl BodyProbes {
    /// Whether the walk's answers can differ once `added` joins the guard seed or any summary moves.
    pub(crate) fn depends_on(&self, added: &HashSet<Span>, summaries_moved: bool) -> bool {
        (summaries_moved && self.analysis_queries > 0) || self.spans.iter().any(|span| added.contains(span))
    }

    /// Folds another walk of the same body into this one.
    pub(crate) fn merge(&mut self, other: BodyProbes) {
        self.spans.extend(other.spans);
        self.analysis_queries += other.analysis_queries;
    }
}

thread_local! {
    /// The bodies being walked, innermost last; a body resolved from inside another logs its own.
    static BODY_PROBES: RefCell<Vec<BodyProbes>> = const { RefCell::new(Vec::new()) };
}

/// Starts logging the probes of one body walk.
pub(crate) fn begin_body_probes() {
    BODY_PROBES.with(|stack| stack.borrow_mut().push(BodyProbes::default()));
}

/// Ends the innermost body walk and returns what it consulted.
pub(crate) fn end_body_probes() -> BodyProbes {
    BODY_PROBES.with(|stack| stack.borrow_mut().pop()).unwrap_or_default()
}

/// Forgets every open body walk, for a pass that stopped on an error before closing its bodies.
pub(crate) fn reset_body_probes() {
    BODY_PROBES.with(|stack| stack.borrow_mut().clear());
}

/// Records that the running body queried the exception analysis.
pub(crate) fn note_analysis_query() {
    BODY_PROBES.with(|stack| {
        if let Some(top) = stack.borrow_mut().last_mut() { top.analysis_queries += 1; }
    });
}

/// Records the spans the running body asked the guard set about.
fn note_body_probes(spans: impl IntoIterator<Item = Span>) {
    BODY_PROBES.with(|stack| {
        if let Some(top) = stack.borrow_mut().last_mut() { top.spans.extend(spans); }
    });
}

/// Starts recording every span the installed guard set is asked about, discarding an older log.
pub(crate) fn start_guard_query_log() {
    GUARD_QUERY_LOG.with(|log| *log.borrow_mut() = Some(HashSet::default()));
}

/// Stops recording and returns the spans asked about since [`start_guard_query_log`].
pub(crate) fn take_guard_query_log() -> HashSet<Span> {
    GUARD_QUERY_LOG.with(|log| log.borrow_mut().take()).unwrap_or_default()
}

/// Suspends the query log around `f`, for work whose answers are compared explicitly instead.
pub(crate) fn without_guard_query_log<R>(f: impl FnOnce() -> R) -> R {
    let saved = GUARD_QUERY_LOG.with(|log| log.borrow_mut().take());
    let result = f();
    GUARD_QUERY_LOG.with(|log| *log.borrow_mut() = saved);
    result
}

/// Records one probed span when a query log is active.
fn log_guard_probe(span: Span) {
    note_body_probes([span]);
    GUARD_QUERY_LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() { log.insert(span); }
    });
}

/// Restores the previously installed scalar-guard argument spans when dropped.
pub struct ScalarGuardArgSitesScope {
    previous: Option<HashSet<Span>>,
}

impl Drop for ScalarGuardArgSitesScope {
    /// Reinstalls the spans that were active before this scope began.
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            ACTIVE_SCALAR_GUARD_ARG_SITES.with(|slot| slot.replace(previous));
        }
    }
}

/// Installs the checker's runtime-guarded argument spans (`CheckResult::scalar_guard_arg_sites`)
/// until the returned scope drops. Drivers hold it across every post-typecheck phase, including
/// the effect summaries the optimizer builds when it is constructed.
pub fn install_scalar_guard_arg_sites(sites: HashSet<Span>) -> ScalarGuardArgSitesScope {
    ScalarGuardArgSitesScope {
        previous: Some(ACTIVE_SCALAR_GUARD_ARG_SITES.with(|slot| slot.replace(sites))),
    }
}

/// Runs `f` with `sites` installed, or with whatever set is already installed when `None`.
pub(crate) fn with_scalar_guard_arg_sites<R>(sites: Option<&HashSet<Span>>, f: impl FnOnce() -> R) -> R {
    let _scope = sites.map(|sites| install_scalar_guard_arg_sites(sites.clone()));
    f()
}

/// Returns whether the checker recorded `span` as a runtime-checked site: an argument bound to
/// a declared scalar parameter, or a returned expression a declared `string`/`float`/`bool`
/// return checks.
pub(crate) fn is_scalar_guard_site(span: Span) -> bool {
    log_guard_probe(span);
    ACTIVE_SCALAR_GUARD_ARG_SITES.with(|slot| slot.borrow().contains(&span))
}

/// Returns whether a call with these arguments binds a `mixed`/union value to a declared
/// scalar parameter, so it can throw `TypeError` before the callee's body runs.
///
/// The checker records the bound argument's own span; a named argument is matched through
/// its value, and a spread through the unpacked expression and, for a static array literal,
/// through each element it expands to (`f(...['s' => $v])` binds `$v` itself).
pub(crate) fn call_has_scalar_guard_arg(args: &[crate::parser::ast::Expr]) -> bool {
    if BODY_PROBES.with(|stack| !stack.borrow().is_empty()) {
        let mut spans = HashSet::default();
        probe_spans(args, &mut spans);
        note_body_probes(spans);
    }
    GUARD_QUERY_LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() { probe_spans(args, log); }
    });
    ACTIVE_SCALAR_GUARD_ARG_SITES.with(|slot| call_args_hit_scalar_guard_sites(args, &slot.borrow()))
}

/// Collects every span `call_args_hit_scalar_guard_sites` could match for these arguments.
fn probe_spans(args: &[crate::parser::ast::Expr], out: &mut HashSet<Span>) {
    use crate::parser::ast::ExprKind;
    for arg in args {
        out.insert(arg.span);
        match &arg.kind {
            ExprKind::NamedArg { value, .. } => { out.insert(value.span); }
            ExprKind::Spread(value) => {
                out.insert(value.span);
                match &value.kind {
                    ExprKind::ArrayLiteral(items) => out.extend(items.iter().map(|item| item.span)),
                    ExprKind::ArrayLiteralAssoc(pairs) => out.extend(pairs.iter().map(|(_, item)| item.span)),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// Matches call arguments against an explicit set of runtime-guarded argument spans, as
/// `call_has_scalar_guard_arg` does against the installed one. The checker passes the spans it
/// has recorded so far: the installed set only exists after type checking.
pub(crate) fn call_args_hit_scalar_guard_sites(
    args: &[crate::parser::ast::Expr],
    sites: &HashSet<Span>,
) -> bool {
    use crate::parser::ast::ExprKind;
    !sites.is_empty()
        && args.iter().any(|arg| {
            sites.contains(&arg.span)
                || match &arg.kind {
                    ExprKind::NamedArg { value, .. } => sites.contains(&value.span),
                    ExprKind::Spread(value) => {
                        sites.contains(&value.span)
                            || match &value.kind {
                                ExprKind::ArrayLiteral(items) => {
                                    items.iter().any(|item| sites.contains(&item.span))
                                }
                                ExprKind::ArrayLiteralAssoc(pairs) => {
                                    pairs.iter().any(|(_, item)| sites.contains(&item.span))
                                }
                                _ => false,
                            }
                    }
                    _ => false,
                }
        })
}

/// Installs checker-proven buffer reads for one constant-propagation run.
pub(crate) fn with_buffer_read_sites<R>(sites: HashSet<Span>, f: impl FnOnce() -> R) -> R {
    ACTIVE_BUFFER_READ_SITES.with(|slot| {
        let previous = slot.replace(sites);
        let result = f();
        slot.replace(previous);
        result
    })
}

/// Returns whether all checker observations at this read used native buffer storage.
pub(crate) fn is_buffer_read_site(span: Span) -> bool {
    ACTIVE_BUFFER_READ_SITES.with(|slot| slot.borrow().contains(&span))
}

/// Installs `spans` as the active local-binding decision set for the duration of `f`.
pub(crate) fn with_local_binding_decision_spans<R>(spans: HashSet<Span>, f: impl FnOnce() -> R) -> R {
    ACTIVE_BINDING_DECISION_SPANS.with(|slot| {
        let previous = slot.replace(spans);
        let result = f();
        slot.replace(previous);
        result
    })
}

/// Returns whether any local-binding decision is in play at all.
///
/// Almost every program answers `false` here (a kill or retype is rare), which is what keeps the
/// scan below off the hot path entirely.
pub(crate) fn has_local_binding_decisions() -> bool {
    ACTIVE_BINDING_DECISION_SPANS.with(|slot| !slot.borrow().is_empty())
}

/// Returns whether `span` carries a checker local-binding decision.
pub(crate) fn span_carries_local_binding_decision(span: Span) -> bool {
    ACTIVE_BINDING_DECISION_SPANS.with(|slot| slot.borrow().contains(&span))
}

/// Installs `sites` as the active branch-boxed store sites for the duration of `f`.
pub(crate) fn with_branch_boxed_store_sites<R>(sites: HashSet<Span>, f: impl FnOnce() -> R) -> R {
    ACTIVE_BRANCH_BOXED_STORE_SITES.with(|slot| {
        let previous = slot.replace(sites);
        let result = f();
        slot.replace(previous);
        result
    })
}

/// Returns the active branch-boxed store sites, or `None` when there are none (almost always).
pub(crate) fn branch_boxed_store_sites() -> Option<HashSet<Span>> {
    ACTIVE_BRANCH_BOXED_STORE_SITES.with(|slot| {
        let sites = slot.borrow();
        (!sites.is_empty()).then(|| sites.clone())
    })
}

/// Installs `names` as the active mixed-storage local set for the duration of `f`.
///
/// The set is program-wide (the union over every body the checker marked), not per-body: the AST
/// passes have no body identity to key on, and over-approximating only costs the optimization on a
/// name some other function boxed. Marking is rare enough for that to be free in practice.
pub(crate) fn with_mixed_storage_locals<R>(names: HashSet<String>, f: impl FnOnce() -> R) -> R {
    ACTIVE_MIXED_STORAGE_LOCALS.with(|slot| {
        let previous = slot.replace(names);
        let result = f();
        slot.replace(previous);
        result
    })
}

/// Returns whether `name` is a local the checker compiled as boxed `mixed` storage.
///
/// A `true` answer means the local's LOGICAL type is `mixed` at every point of its frame, so no
/// post-typecheck pass may hand lowering a narrower view of it.
pub(crate) fn local_has_mixed_storage(name: &str) -> bool {
    ACTIVE_MIXED_STORAGE_LOCALS.with(|slot| slot.borrow().contains(name))
}
