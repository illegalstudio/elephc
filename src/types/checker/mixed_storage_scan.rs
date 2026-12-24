//! Purpose:
//! Syntactic per-body pre-scan that marks branch-divergently assigned locals as whole-frame
//! boxed `Mixed` storage, so `if (…) { $a = 0; } else { $a = "ciao"; }` compiles instead of
//! being rejected.
//!
//! Called from:
//! - `crate::types::checker::Checker::with_local_storage_context` (function/method/closure bodies)
//! - `crate::types::checker::Checker::check_top_level_program` (the top-level body)
//!
//! Key details:
//! - Runs BEFORE the body is statement-checked, because the decision has to be in place at the
//!   local's FIRST store — that is where the slot's type is fixed. The mark is not merely an
//!   initial type, though: `merge_local_assignment_type` re-asserts `PhpType::Mixed` for a marked
//!   name on EVERY assignment path, so neither the retype hook nor the "cannot reassign" error can
//!   fire for it even where flow narrowing has just re-typed the name for a guarded branch.
//! - Purely syntactic. It never consults the type environment, so it produces the same answer on
//!   every one of the checker's repeated walks over the same body (top level twice, method bodies
//!   to stability, function bodies once per call-site specialization).
//! - Guard visibility follows each statement's physical source mode, not the caller's mode.
//! - Disabled under `--strict-locals`: the scan returns without marking anything and a divergent
//!   assignment errors exactly as it does today.
//! - The same walk also answers a question that has nothing to do with marking: does this body
//!   call `eval()` at all? It is recorded in `Checker::body_contains_eval` and consulted by
//!   `Checker::local_binding_is_killable`. The walk is the natural place for it because it is
//!   the only per-body pass that runs BEFORE the first statement is checked (a point-in-time
//!   "have we crossed an eval yet" flag cannot see an eval BELOW the `unset` it has to veto),
//!   and because it runs in BOTH modes — the collect above is not gated on `--strict-locals`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::errors::CompileWarning;
use crate::names::Name;
use crate::parser::ast::{
    is_compound_assignment_self_read, CallableTarget, CatchClause, Expr, ExprKind,
    InstanceOfTarget, Stmt, StmtKind,
};
use crate::span::Span;
use crate::types::PhpType;

use super::{infer_expr_type_syntactic, is_unset_call, Checker};

/// One statement-form assignment to a candidate local.
struct AssignSite {
    /// The value's syntactic type. Only recorded for values this scan can type EXACTLY
    /// (see [`has_exact_syntactic_type`]).
    ty: PhpType,
    /// Syntactic conditional nesting depth, mirroring `Checker::local_conditional_depth`.
    depth: u32,
    /// The assignment STATEMENT's span, which is what EIR lowering looks the decision up by.
    span: Span,
    /// Walk-order ordinal of the statement within this body's scan. Included files are spliced
    /// into the flat program in execution order (autoload/mod.rs splices at the use site), so
    /// this orders sites across files the way `(source_id, line, col)` cannot: a main-file
    /// store after a `require` sorts AFTER the included rebind, not before it (review R7 P1:
    /// the span ordering authorized a post-departure store through an abandoned cell and
    /// printed silent wrong output where clean main refuses the program).
    ordinal: u64,
    /// The [`GuardRegion`] that GOVERNS this assignment: the INNERMOST still-open guard whose
    /// subject is this same name (`if (is_string($a)) { $a = "x"; }`), or `None` outside any.
    ///
    /// Innermost, because the checker's narrowings COMPOSE — `narrow_to` narrows from whatever the
    /// environment holds at that moment, so an inner `is_float($a)` re-narrows the `string` an
    /// outer `is_string($a)` had just installed, and it is the INNER target the assignment is
    /// merged against.
    ///
    /// Whether the site is actually skipped as evidence is a property of the whole region rather
    /// than of this one assignment — see [`GuardRegion`] and
    /// [`Checker::first_rejected_assignment`].
    guard_region: Option<usize>,
}

/// One entered guard: `if (is_string($a)) { … }` opens a region over its body, governing every
/// assignment to `$a` inside it for which no NESTED guard on `$a` is open.
///
/// The checker narrows the name to `target` on entry, carries each in-branch assignment forward to
/// the next statement of the same branch, and restores the pre-branch binding when the branch ends.
/// A region is therefore TRANSPARENT — invisible to the marking, because the checker accepts all of
/// it and leaves the outer binding untouched — exactly when replaying its own assignments in order,
/// starting from `target`, merges every time. If any merge fails the checker rejects inside the
/// region, and every assignment the region governs goes back to being ordinary evidence.
struct GuardRegion {
    /// The guard's subject. Regions live in one per-BODY list while `sites` indexes one per-NAME
    /// assignment list, so transparency must only ever be computed for the name that owns them.
    name: String,
    /// The type the guard narrows its subject to for the guarded branch.
    target: PhpType,
    /// Indices into the subject's [`NameFacts::assigns`], in source order, of the assignments this
    /// region governs. Not necessarily contiguous: a nested region on the same name takes the
    /// assignments written between them.
    sites: Vec<usize>,
}

/// One plain-local `$target =& $source` statement and its syntactic conditional depth.
#[derive(Clone)]
struct RefAliasSite {
    /// The rebound target local.
    target: String,
    /// The plain variable source local.
    source: String,
    /// Conditional depth of the alias statement itself.
    depth: u32,
    /// Statement span shared by the checker and EIR lowering.
    span: Span,
    /// Walk-order ordinal of the alias statement within this body's scan; see [`AssignSite`].
    ordinal: u64,
}

/// Everything the scan learned about one name in one body.
#[derive(Default)]
struct NameFacts {
    /// Statement-form assignments, in source order.
    assigns: Vec<AssignSite>,
    /// Set by any write or aliasing shape that is not a plain statement-form assignment.
    disqualified: bool,
    /// Set when the bare local is an argument of a call that may bind it BY REFERENCE. Such a
    /// name is never marked for branch divergence, but a local that only ever holds `null` gets
    /// boxed storage so the callee can write any value through the reference (see
    /// [`Checker::mark_null_reference_outputs`]).
    passed_by_ref: bool,
    /// Set when the bare local sits in a by-reference position whose declared type REJECTS
    /// null (`int &$n`): the checker types the local concretely and the callee reads raw
    /// payload, so the whole alias component must keep the legacy lowering — force-boxing it
    /// would make the callee read the box pointer as the payload, and publishing would stamp
    /// whole-frame Mixed metadata on names whose cell stays raw on the by-ref path (review
    /// R10/R10b GLM F-1: measured misread and segfault where PHP and clean main print the
    /// PHP output). Distinct from `passed_by_ref`, which also covers null-admitting
    /// positions whose callee legitimately takes boxed storage.
    passed_by_ref_rejects_null: bool,
    /// Set by a `static` declaration in this body. The static's slot outlives the call and
    /// keeps its declared representation, so the whole alias component must keep the legacy
    /// lowering — force-boxing would widen the slot to Mixed while `init_static_local`
    /// still stores the raw payload, and publishing would stamp Mixed metadata on names
    /// whose cell is the static's raw slot on the shared path (measured segfault where PHP
    /// and clean main exit 0 — review R12 GLM F-1). Recorded syntactically by the scan
    /// because the scan runs BEFORE the body's statements are checked, so the checker's
    /// `static_local_names` set is not yet populated for this body. Distinct from
    /// `alias_storage_external`, which by-value call arguments also carry and which must
    /// NOT gate the component (the by-value publication fixtures pin that class).
    static_local: bool,
    /// Set by a write or reference shape whose storage this scan cannot safely re-box.
    alias_storage_external: bool,
    /// Set when this name is the target of a reference assignment whose source is NOT a
    /// plain variable (property, static property, call return): the name is bound to a
    /// cell this body does not own. Exported to lowering so the conditional-rebind mark
    /// set excludes components holding such a name (review R13 GLM F-1: the boxed store
    /// wrote a box pointer into the foreign raw cell — measured segfault exit 139 where
    /// PHP and clean main exit 0).
    foreign_cell_bound: bool,
    /// Set when an ordinary assignment's value is not exactly typed by the syntactic pre-scan.
    /// This limits conditional boxing, but does not make the frame's storage external: straight-line
    /// publication still lowers the checker's actual value type (for example `new AliasObject()`).
    inexact_assignment: bool,
    /// Set by a disqualifying write at conditional depth greater than zero.
    conditional_write: bool,
}

/// Everything one scan of one body collects.
#[derive(Default)]
struct Facts {
    /// Per-name evidence for the body being scanned, ordered so warnings are deterministic.
    names: BTreeMap<String, NameFacts>,
    /// Whether an `eval()` call appears ANYWHERE in this body, above or below any other
    /// statement. Body-scoped rather than point-in-time on purpose: see
    /// [`Checker::local_binding_is_killable`], which has to veto an `unset` that sits ABOVE the
    /// only `eval` in the body.
    ///
    /// A closure written inside this body does NOT contribute: [`collect_expr`] never descends
    /// into a closure body, which gets its own scan (and its own flag) at its own entry point.
    /// That is the same per-body rule every other field of the scan follows, and it is sound for
    /// the same reason: an `eval` inside the closure addresses the CLOSURE's scope by name, and
    /// the one shape that lets it reach an enclosing local — a `use (&$x)` capture — already
    /// makes `$x` reference-aliased and therefore neither killable nor re-bindable out here.
    contains_eval: bool,
    /// Every local that receives `$local[$key] = &$source` in this body, recorded into
    /// [`Checker::reference_entry_locals`]. A closure body gets its own scan, like `contains_eval`.
    reference_entry_receivers: HashSet<String>,
    /// Every guard region opened while walking this body, indexed by the id stored in
    /// [`AssignSite::guard_region`]. Kept after the region closes: transparency is decided later,
    /// once all of the region's assignments are known.
    guard_regions: Vec<GuardRegion>,
    /// Stack of `(guarded name, region id)` for the guards currently OPEN, innermost last. One name
    /// may appear more than once — nested guards on it — which is why this is a stack rather than a
    /// map, and why the lookup takes the last matching entry.
    open_guards: Vec<(String, usize)>,
    /// Every plain-local alias statement, used to decide publication per rebinding generation.
    ref_alias_sites: Vec<RefAliasSite>,
    /// Every reference-assignment statement of ANY source shape, as (span, target, depth).
    /// A non-variable source forms no publication decision, but lowering still needs its
    /// conditional depth to skip whole-frame payload-metadata retypes; see
    /// [`Checker::run_mixed_storage_scan`].
    ref_assign_sites: Vec<(Span, String, u32)>,
    /// Depth of the statement or expression currently being walked, inherited by write helpers.
    current_depth: u32,
    /// Walk-order ordinal of the statement currently being walked, incremented per statement in
    /// `collect_stmt`. Included files are spliced into the flat program in execution order, so
    /// this is the execution order the membership-window comparisons need (review R7 P1).
    ordinal: u64,
}

impl Checker {
    /// Marks the locals of `body` that are assigned incompatible types across a branch, so their
    /// frame storage becomes boxed `Mixed` for the whole body.
    ///
    /// Fills `mixed_storage_locals` for this body (consumed by `merge_local_assignment_type`),
    /// records every marked name's assignment spans in `mixed_storage_store_sites` (consumed by
    /// EIR lowering), and files ONE warning per marked name. Under `--strict-locals` nothing is
    /// marked and nothing is recorded.
    ///
    /// `pre_bound_own_storage` maps each name the body's OWN frame already holds on entry to the
    /// type it arrives with: a closure's by-VALUE captures, and this body's parameters. It is NOT
    /// the body's incoming environment — a closure body starts from a clone of the whole enclosing
    /// scope, so keying on that silenced a FRESH closure local merely because some enclosing scope
    /// bound the same name (measured: the body then compiled with no diagnostic at all while
    /// `--strict-locals` rejected it).
    ///
    /// A name from that map is replayed from the type it arrives with, and that ONE replay answers
    /// both questions. If it rejects, the name is marked AND warned about: `--strict-locals` really
    /// would report `cannot reassign`, so the advice is true. If it merges clean, strict compiles
    /// the body clean and the advice would be false — so anything the ordinary unseeded replay
    /// still finds is marked SILENTLY. Marking is never withheld either way, because the boxed
    /// store type is what releases the value a capture slot arrived holding.
    ///
    /// PARAMETERS are excluded from marking altogether — typed or not, by reference or by value —
    /// through `local_binding_depth`; see [`Checker::first_rejected_assignment`] for why. They are
    /// still listed here so the contract reads as "the frame's own pre-bound storage" rather than
    /// "captures", which is what it means.
    pub(crate) fn run_mixed_storage_scan(
        &mut self,
        body: &[Stmt],
        pre_bound_own_storage: &HashMap<String, PhpType>,
    ) {
        // The marking describes ONE frame. The caller saves and restores the enclosing body's
        // set, but clear it here too so the scan owns the whole decision for this body.
        self.mixed_storage_locals.clear();
        self.ref_alias_boxed_locals.clear();

        let mut facts = Facts::default();
        collect_block(self, body, 0, &mut facts);

        // Recorded for EVERY body and in BOTH modes, because it does not gate marking: it gates
        // `Checker::local_binding_is_killable`, which the `unset` kill and the straight-line
        // retype both consult and which `--strict-locals` does not switch off (the kill is
        // mode-independent). Installed before the early return below for exactly that reason.
        self.body_contains_eval = facts.contains_eval;
        self.program_contains_eval |= facts.contains_eval;
        self.reference_entry_locals = std::mem::take(&mut facts.reference_entry_receivers);

        // This visit RE-DECIDES every assignment site in this body, so a decision a SUPERSEDED
        // walk recorded for one of them is dropped first. The checker walks a body more than
        // once and only the LAST walk's decisions may reach EIR lowering; a store site left
        // behind by an earlier walk that marked a name this walk does not would give lowering a
        // boxed slot the checker no longer types as `Mixed`. Mirrors the same re-decision in
        // `merge_local_assignment_type` and in the `unset` kill sites.
        //
        // Qualified by NAME as well as span because parser-synthesized nodes and generic clones
        // can give different locals one span within a parsed source. Removing this body's name
        // leaves any other local's decision at that span untouched; span source identity already
        // separates distinct physical files.
        //
        // The name is not enough on its own, though: a generic clone or synthetic node can carry
        // the same NAME and SPAN in another body, so this loop can drop a decision another body
        // recorded and leave `reject_ambiguous_local_binding_decisions` with nothing to reject.
        // Every removed key is therefore retired into `retired_mixed_storage_store_sites`, which
        // that pass checks against the node tally exactly as it checks a live one — see the
        // field's own documentation for why the kill and retype maps do not need the same treatment.
        for (name, name_facts) in &facts.names {
            for site in &name_facts.assigns {
                let Some(recorded) = self.mixed_storage_store_sites.get_mut(&site.span) else {
                    continue;
                };
                if !recorded.remove(name) {
                    continue;
                }
                // A span whose last decision just left carries none at all: keep it out of the
                // map so `local_binding_decision_spans` and lowering's consult never see an
                // empty entry.
                if recorded.is_empty() {
                    self.mixed_storage_store_sites.remove(&site.span);
                }
                self.retired_mixed_storage_store_sites
                    .insert((site.span, name.clone()));
                // The mark's WARNING is filed against one of these very site keys, so retiring
                // them retracts it. A walk that re-marks the name re-files it below; a walk that
                // does not leaves no warning for a decision that is no longer there. See
                // `Checker::binding_decision_warnings`.
                self.binding_decision_warnings
                    .remove(&(site.span, name.clone()));
            }
        }
        // Rebuild ALL derived stores for this body, including keys whose generation disappeared
        // on this walk. Restricting retirement to the current Facts would leave stale authorizations
        // behind; restricting it by span/name without the scope would retire a generic sibling.
        let scoped_derived_keys: Vec<(String, Span, String)> = self
            .ref_alias_mixed_storage_store_sites
            .iter()
            .filter(|(scope, _, _)| scope == &self.current_loop_storage_scope)
            .cloned()
            .collect();
        for key in scoped_derived_keys {
            self.ref_alias_mixed_storage_store_sites.remove(&key);
            self.retired_ref_alias_mixed_storage_store_sites.insert(key);
        }
        for site in &facts.ref_alias_sites {
            self.ref_alias_group_decisions.decisions.remove(&(
                self.current_loop_storage_scope.clone(),
                site.span,
                site.target.clone(),
                site.source.clone(),
            ));
        }
        // Re-decide this body's conditional-site inventory like the publication decisions above:
        // drop what a superseded walk filed for these very sites, then file the sites this walk
        // saw at a conditional depth. Keyed without the source name so non-variable sources
        // (array element, property, call), staged through a synthetic local at lowering time,
        // are covered too.
        for (span, target, _) in &facts.ref_assign_sites {
            self.ref_alias_group_decisions.conditional_sites.remove(&(
                self.current_loop_storage_scope.clone(),
                *span,
                target.clone(),
            ));
        }
        for (span, target, depth) in &facts.ref_assign_sites {
            if *depth > 0 && span.identifies_a_node() {
                self.ref_alias_group_decisions.conditional_sites.insert((
                    self.current_loop_storage_scope.clone(),
                    *span,
                    target.clone(),
                ));
            }
        }
        // Re-file this body's passed-by-reference names like the decisions above:
        // lowering derives its force-box set from these decisions and must not box
        // a name the checker refuses to box (review R10 GLM F-1: a typed by-ref
        // callee on a force-boxed local read the box pointer as the payload).
        let scoped_passed_by_ref: Vec<(String, String)> = self
            .ref_alias_group_decisions
            .passed_by_ref_locals
            .iter()
            .filter(|(scope, _)| scope == &self.current_loop_storage_scope)
            .cloned()
            .collect();
        for key in scoped_passed_by_ref {
            self.ref_alias_group_decisions.passed_by_ref_locals.remove(&key);
        }
        for (name, name_facts) in &facts.names {
            // Export only REJECTS-NULL by-ref positions, matching the planner's
            // component_passed_by_ref predicate. The old broader export (every
            // passed_by_ref) made the lowering filter exclude components the planner
            // still published, so a builtin in-place by-ref argument (sort($a), which
            // sets passed_by_ref without rejects_null) left the conditional alias source
            // raw while the post-merge store kept Mixed metadata — a box pointer written
            // into the raw array cell (measured array(4){0,0,0,0} where PHP prints
            // array(1){9}; review R16 deepseek P1). Null-admitting and builtin by-ref
            // positions are compiler-managed and boxable: their callee takes boxed
            // storage, so they stay in the force-box set and keep publishing, exactly
            // like the planner decides.
            if name_facts.passed_by_ref_rejects_null {
                self.ref_alias_group_decisions.passed_by_ref_locals.insert((
                    self.current_loop_storage_scope.clone(),
                    name.clone(),
                ));
            }
        }
        // Re-file this body's static locals like the passed-by-ref names above: lowering
        // must not force-box an alias component holding a static — the static's slot
        // outlives the call and keeps its declared representation (review R12 GLM F-1).
        let scoped_statics: Vec<(String, String)> = self
            .ref_alias_group_decisions
            .static_locals
            .iter()
            .filter(|(scope, _)| scope == &self.current_loop_storage_scope)
            .cloned()
            .collect();
        for key in scoped_statics {
            self.ref_alias_group_decisions.static_locals.remove(&key);
        }
        for (name, name_facts) in &facts.names {
            if name_facts.static_local {
                self.ref_alias_group_decisions.static_locals.insert((
                    self.current_loop_storage_scope.clone(),
                    name.clone(),
                ));
            }
            // Foreign-cell-bound names (non-variable rebind source) and by-ref closure
            // captures must also reach lowering: the conditional-rebind mark set excludes
            // components holding them (review R13 GLM F-1 / deepseek F-1 — measured
            // segfaults where clean main exits 0).
            if name_facts.foreign_cell_bound {
                self.ref_alias_group_decisions.foreign_cell_locals.insert((
                    self.current_loop_storage_scope.clone(),
                    name.clone(),
                ));
            }
        }
        // `active_ref_params` is installed by `with_local_storage_context` BEFORE this
        // scan runs and, for a closure body, includes the by-ref captures
        // (`closure_ref_params` extends `capture_refs`). `by_ref_captured_locals` is
        // NOT usable here: `enter_local_binding_scope` takes it before the scan runs,
        // so it is always empty at scan time (review R13 deepseek F-1 follow-up).
        for name in &self.active_ref_params {
            self.ref_alias_group_decisions.by_ref_capture_locals.insert((
                self.current_loop_storage_scope.clone(),
                name.clone(),
            ));
        }
        self.plan_conditional_ref_alias_groups(&facts, pre_bound_own_storage);

        if self.strict_locals {
            return;
        }

        // Collected before pushing so the warnings come out in source order regardless of the
        // name ordering the evidence map imposes. The flag is "say it out loud".
        let mut marks: Vec<(Span, String, String, bool)> = Vec::new();
        for (name, name_facts) in &facts.names {
            // Eligibility first, so the transparency vector below — O(regions x sites) — is only
            // built for names that can still be marked.
            if !self.name_is_markable(name, name_facts) {
                continue;
            }
            let incoming = pre_bound_own_storage.get(name);
            // A guard region holding the name's FIRST in-body assignment is transparent for a
            // PRE-BOUND name and not for a fresh one, so the vector depends on which this is.
            let transparent_regions = self.transparent_guard_regions(
                name,
                name_facts,
                &facts.guard_regions,
                incoming.is_some(),
            );
            let (rejection, warns) = match incoming {
                // A name the frame already holds on entry is replayed from the type it ARRIVES
                // with, and never through the depth-0 retype arm: it has no binding depth this
                // body recorded, so `local_binding_is_killable` refuses it and every store has to
                // merge. That replay is exactly what `--strict-locals` does to such a name, which
                // makes it both the evidence AND the truth about the warning's advice.
                Some(incoming) => match self.first_rejected_assignment(
                    name,
                    name_facts,
                    &transparent_regions,
                    Some(incoming),
                ) {
                    Some(rejection) => (Some(rejection), true),
                    // Strict accepts the body, so anything marked here must be marked SILENTLY —
                    // the advice would be false. The unseeded replay still gets to ask whether the
                    // local needs boxed storage at all: a capture arriving as a union absorbs
                    // every store the body makes, yet its slot must still release the value it
                    // arrived holding.
                    None => (
                        self.first_rejected_assignment(name, name_facts, &transparent_regions, None),
                        false,
                    ),
                },
                None => (
                    self.first_rejected_assignment(name, name_facts, &transparent_regions, None),
                    true,
                ),
            };
            let Some((existing, site)) = rejection else {
                continue;
            };
            marks.push((
                site.span,
                name.clone(),
                format!(
                    "${} is assigned incompatible types ({} and {}); it is compiled as boxed \
                     mixed storage (compile with --strict-locals to make this an error)",
                    name, existing, site.ty
                ),
                warns,
            ));
        }
        self.mark_null_reference_outputs(&facts);
        // `sort_by` rather than `sort_by_key`: a key closure would have to CLONE the name to own
        // the tuple it returns, once per comparison.
        marks.sort_by(|(left_span, left_name, ..), (right_span, right_name, ..)| {
            (left_span.line, left_span.col, left_name).cmp(&(
                right_span.line,
                right_span.col,
                right_name,
            ))
        });
        for (span, name, message, warns) in marks {
            // A pre-bound name whose incoming type absorbs everything the body stores is marked
            // SILENTLY: the mark and the store sites are recorded exactly as for any other name,
            // but the warning — whose advice clause would claim a `--strict-locals` rejection that
            // will not happen — is withheld. See this method's own documentation.
            if warns {
                // Keyed by the DECISION, so a later walk that stops marking this name retracts the
                // warning with the store sites. `span` is one of the name's own store-site spans
                // (the first rejected assignment), which is what makes the retire loop above find
                // it.
                self.binding_decision_warnings
                    .insert((span, name.clone()), CompileWarning::new(span, &message));
            }
            for site in &facts.names[&name].assigns {
                self.mixed_storage_store_sites
                    .entry(site.span)
                    .or_default()
                    .insert(name.clone());
            }
            self.mixed_storage_locals.insert(name);
        }
    }

    /// Records whether each plain-local alias generation may publish stores through its explicit
    /// groups. Every scanned site receives an explicit decision; an absent site defaults to Legacy.
    /// A conditional ordinary write through an UNCONDITIONALLY formed alias needs one physical
    /// layout on every path: eligible frame-owned locals are boxed from their first ordinary
    /// assignment. Straight-line eligible generations publish without that extra boxing.
    /// Conditional alias FORMATION stays Legacy because it lacks merge-edge conversion. Each
    /// rebinding generation is decided independently: an external member makes its own generation
    /// Legacy, while a fully frame-owned generation keeps a readable boxed layout even when the
    /// same local name also belonged to an earlier cell.
    ///
    /// Generations model rebinding instead of unioning every historical use of a name. In
    /// `$r =& $p; $r =& $c`, only `r` leaves `p`'s generation and joins `c`'s; `p` must not make
    /// the new `r`/`c` cell ineligible for publication. Members retained by a historical generation
    /// keep its decision conservative, but derived boxing is authorized only for that generation's
    /// own eligible members; the target detach prevents publication into the abandoned cell.
    fn plan_conditional_ref_alias_groups(
        &mut self,
        facts: &Facts,
        pre_bound_own_storage: &HashMap<String, PhpType>,
    ) {
        if facts.ref_alias_sites.is_empty() {
            return;
        }
        let mut generation_of: HashMap<String, usize> = HashMap::new();
        let mut generation_members: Vec<BTreeSet<String>> = Vec::new();
        // Membership windows, (generation, name) -> intervals of (joined at, left at). A
        // founder's first interval opens at the BODY START: its slot is boxed from its first
        // ordinary assignment, before the alias formation that will share it. A name that
        // JOINS a generation later only authorizes stores from its join site on, and a store
        // at or after the site where the name LEAVES belongs to the next cell: authorizing it
        // here would force a boxed store through the abandoned generation into a cell the next
        // generation never boxed (measured: segfault writing a box pointer into a typed
        // parameter's raw int cell). Retained members keep their old intervals closed at the
        // departure site, so a historical generation never authorizes post-departure stores.
        // Windows are compared by walk-order ordinal, not by span: included files are spliced
        // into the flat program in execution order, so the ordinal is the execution order a
        // `(source_id, line, col)` comparison cannot reproduce across files (review R7 P1).
        let mut membership_windows: HashMap<(usize, String), Vec<(Option<u64>, Option<u64>)>> =
            HashMap::new();
        let mut site_generations = Vec::with_capacity(facts.ref_alias_sites.len());
        for site in &facts.ref_alias_sites {
            let target_is_new = !generation_of.contains_key(&site.target);
            let target_generation = alias_generation(
                &mut generation_of,
                &mut generation_members,
                &site.target,
            );
            if target_is_new {
                membership_windows
                    .entry((target_generation, site.target.clone()))
                    .or_default()
                    .push((None, None));
            }
            let source_is_new = !generation_of.contains_key(&site.source);
            let source_generation = alias_generation(
                &mut generation_of,
                &mut generation_members,
                &site.source,
            );
            if source_is_new {
                membership_windows
                    .entry((source_generation, site.source.clone()))
                    .or_default()
                    .push((None, None));
            }
            let generation = if target_generation == source_generation {
                source_generation
            } else {
                // Reference assignment rebinds ONLY the target. The other members of its old
                // generation keep that cell; the target now shares the source's current cell.
                if let Some(windows) =
                    membership_windows.get_mut(&(target_generation, site.target.clone()))
                {
                    if let Some(open) = windows.last_mut() {
                        open.1 = Some(site.ordinal);
                    }
                }
                generation_of.insert(site.target.clone(), source_generation);
                generation_members[source_generation].insert(site.target.clone());
                membership_windows
                    .entry((source_generation, site.target.clone()))
                    .or_default()
                    .push((Some(site.ordinal), None));
                source_generation
            };
            generation_members[generation].insert(site.source.clone());
            site_generations.push(generation);
        }
        let mut generations: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (index, generation) in site_generations.into_iter().enumerate() {
            generations.entry(generation).or_default().push(index);
        }
        // Alias sites chain names into components: two names sharing any site share a cell at
        // some point, so the boxing decision must cover the whole component, not one
        // generation at a time.
        let mut component_parent: HashMap<String, String> = HashMap::new();
        for site in &facts.ref_alias_sites {
            component_parent
                .entry(site.target.clone())
                .or_insert_with(|| site.target.clone());
            component_parent
                .entry(site.source.clone())
                .or_insert_with(|| site.source.clone());
        }
        /// Returns the representative root of `name`'s alias component, following `parent`
        /// links until the name maps to itself.
        fn component_root(parent: &HashMap<String, String>, name: &str) -> String {
            let mut root = name.to_string();
            while let Some(next) = parent.get(&root) {
                if next == &root {
                    break;
                }
                root = next.clone();
            }
            root
        }
        for site in &facts.ref_alias_sites {
            let target_root = component_root(&component_parent, &site.target);
            let source_root = component_root(&component_parent, &site.source);
            if target_root != source_root {
                component_parent.insert(target_root, source_root);
            }
        }
        let mut component_members: HashMap<String, Vec<String>> = HashMap::new();
        for name in component_parent.keys() {
            let root = component_root(&component_parent, name);
            component_members.entry(root).or_default().push(name.clone());
        }
        let boxable_component_roots: std::collections::HashSet<String> = component_members
            .iter()
            .filter(|(_, members)| {
                members
                    .iter()
                    .all(|name| !self.ref_alias_name_is_caller_owned(name, facts))
            })
            .map(|(root, _)| root.clone())
            .collect();
        // Component-level type visibility, computed ACROSS generations.
        // The syntactic scan only records EXACT scalar assigns (int/string/float/bool/
        // null literals) — array literals and call results are invisible. When a
        // component has NO visible assigns at all, every member's stores are arrays or
        // calls the scan cannot type; PHP keeps these as ordinary values on every path
        // (`$a = [30, 10]; $r = &$a; try { $r = &$b; }` keeps both arrays), and elephc's
        // force-boxing would widen them to Mixed for no reason, breaking PHP-compliant
        // consumers like `asort` (issue #3093). In that case only, decide Legacy (no
        // boxing) instead of LegacyConditional. When ANY assign is visible, fall back
        // to the existing per-generation `needs_boxing` logic — a visible Void beside
        // an invisible array is genuinely incompatible and must stay boxed.
        //
        // Function parameters also count as visible type evidence: they carry a
        // declared type (or the caller's specialization) even though they have no
        // `assigns` entries. `local_binding_depth` is seeded with every parameter at
        // depth 0 before this scan runs, so it is the authoritative parameter set.
        // Without this check, `function f(int $a, float $b, bool $flag) { $r =& $a;
        // if ($flag) { $r =& $b; } }` would skip boxing and read raw int/float bits
        // through a Mixed-typed alias (Greptile P1, SHA e65c20c370).
        let mut component_has_visible_assigns: HashMap<String, bool> = HashMap::new();
        for (root, members) in &component_members {
            let mut has_visible = false;
            for name in members {
                if self.local_binding_depth.contains_key(name) {
                    has_visible = true;
                    break;
                }
                if let Some(name_facts) = facts.names.get(name) {
                    if !name_facts.assigns.is_empty() {
                        has_visible = true;
                        break;
                    }
                }
            }
            component_has_visible_assigns.insert(root.clone(), has_visible);
        }
        for (generation, indices) in generations {
            let members: Vec<String> = generation_members[generation].iter().cloned().collect();
            // A component holding a name passed to a TYPED by-reference position that
            // rejects null keeps the legacy lowering for every generation of the component
            // (see the decision below): publication would stamp whole-frame Mixed metadata
            // on names whose cell stays raw on the path where the by-ref member's cell is
            // shared. Null-admitting by-ref positions are deliberately NOT included: their
            // callee takes boxed storage, so publication plus the call-site promotion stays
            // sound (the by_ref_call publication fixtures pin that class).
            let component_passed_by_ref = members.iter().any(|name| {
                let root = component_root(&component_parent, name);
                component_members.get(&root).is_some_and(|component| {
                    component.iter().any(|member| {
                        facts
                            .names
                            .get(member)
                            .is_some_and(|name_facts| name_facts.passed_by_ref_rejects_null)
                    })
                })
            });
            // A component holding a STATIC local keeps the legacy lowering for every
            // generation too: the static's slot outlives the call and keeps its declared
            // representation, so publishing would stamp whole-frame Mixed metadata on names
            // whose cell is the static's raw slot on the path where the shared name points
            // there (measured segfault: init_static_local still stores a raw I64 while the
            // arm load is typed Heap(Mixed) — review R12 GLM F-1, verified against PHP and
            // a clean main build that exits 0). The scan records the class syntactically
            // (`static_local`) because it runs before the body's statements are checked.
            let component_has_static = members.iter().any(|name| {
                let root = component_root(&component_parent, name);
                component_members.get(&root).is_some_and(|component| {
                    component.iter().any(|member| {
                        facts
                            .names
                            .get(member)
                            .is_some_and(|name_facts| name_facts.static_local)
                    })
                })
            });
            // A NULL-INITIALIZED member that rebinds away at a later STRAIGHT-LINE site
            // keeps the whole component on the legacy lowering: publication would promote
            // the null-init member into a Mixed box, and the straight-line rebind site
            // releases that cell's owner while the remaining members still point at it
            // (measured use-after-free — segfault exit 139 and the tagged-null sentinel
            // leaked as int where PHP and clean main exit 0; review R13 GLM F-1). Conditional
            // rebind-away sites are deliberately excluded: they take the LegacyConditional
            // path, which keeps the old cell alive (the conditional source-rebind shapes are
            // PHP-exact today and must stay so).
            let site_depth: std::collections::HashMap<u64, u32> = facts
                .ref_alias_sites
                .iter()
                .map(|site| (site.ordinal, site.depth))
                .collect();
            // The first alias site involving each name: a window that closes AT that
            // ordinal is the pre-formation singleton (the name had no alias before), not
            // a rebind-away from a shared group — only a LATER depth-0 closing site is a
            // genuine rebind-away (review R13 follow-up: the unguarded check falsely
            // fired on a single-formation component such as localReturn's `$alias =& $x`,
            // routing it Legacy and dropping the published null store that the return
            // guard relies on).
            let mut first_site_ordinal: std::collections::HashMap<&str, u64> =
                std::collections::HashMap::new();
            for site in &facts.ref_alias_sites {
                for name in [&site.target, &site.source] {
                    first_site_ordinal
                        .entry(name.as_str())
                        .and_modify(|ord| *ord = (*ord).min(site.ordinal))
                        .or_insert(site.ordinal);
                }
            }
            let component_null_init_rebind = members.iter().any(|name| {
                let root = component_root(&component_parent, name);
                component_members.get(&root).is_some_and(|component| {
                    component.iter().any(|member| {
                        let Some(name_facts) = facts.names.get(member) else {
                            return false;
                        };
                        let null_init = !name_facts.assigns.is_empty()
                            && name_facts
                                .assigns
                                .iter()
                                .all(|site| site.ty == PhpType::Void);
                        if !null_init {
                            return false;
                        }
                        let first_ordinal = first_site_ordinal.get(member.as_str()).copied();
                        membership_windows.iter().any(|((_, window_member), windows)| {
                            window_member == member
                                && windows.iter().any(|(_, left)| {
                                    left.is_some_and(|ordinal| {
                                        // Strictly after the member's first alias site:
                                        // a closing AT the first site is the pre-formation
                                        // singleton, not a rebind-away.
                                        first_ordinal.is_some_and(|first| ordinal > first)
                                            && site_depth
                                                .get(&ordinal)
                                                .is_some_and(|depth| *depth == 0)
                                    })
                                })
                        })
                    })
                })
            });
            // A component holding a name bound to a FOREIGN cell (non-variable rebind
            // source: property, static property, by-ref call return) keeps every
            // generation Legacy: publication would stamp whole-frame metadata on names
            // whose cell is the foreign raw cell on the path where the shared name points
            // there, and a later store through a shared name would compile a boxed store
            // into that raw cell (measured segfault exit 139 where PHP and clean main
            // exit 0 — review R13 GLM F-1). The lowering's force-box filter keeps the
            // same components out of the boxed set (context.rs).
            let component_foreign_cell = members.iter().any(|name| {
                let root = component_root(&component_parent, name);
                component_members.get(&root).is_some_and(|component| {
                    component.iter().any(|member| {
                        facts
                            .names
                            .get(member)
                            .is_some_and(|name_facts| name_facts.foreign_cell_bound)
                    })
                })
            });
            // A component holding a name this body does not own (a by-reference parameter
            // or closure capture, installed in active_ref_params by
            // with_local_storage_context before this scan runs) keeps every generation
            // Legacy for the same reason: the cell belongs to the caller and keeps its
            // representation (measured segfault on the multi-call conditional-rebind-onto-
            // capture shape where clean main exits 0 — review R13 deepseek F-1).
            let component_caller_owned = members.iter().any(|name| {
                let root = component_root(&component_parent, name);
                component_members.get(&root).is_some_and(|component| {
                    component.iter().any(|member| self.active_ref_params.contains(member))
                })
            });
            // Conditional FORMATION is handled by `supported` below (every alias site must be at
            // depth zero). Here `conditional` describes writes through an already-formed group.
            let conditional = members.iter().any(|name| {
                facts.names.get(name).is_some_and(|name_facts| {
                    name_facts.conditional_write
                        || name_facts.assigns.iter().any(|site| site.depth > 0)
                })
            });
            // Boxing is a COMPONENT-wide decision, not a per-generation one: a name shared
            // between generations carries whole-frame slot metadata while its cell identity
            // is path-dependent, so boxing only the generations whose own members are
            // markable compiles one representation against a sibling generation's cell. A
            // component holding storage this body does not own (a by-reference parameter or
            // capture, an external cell) cannot be boxed at all — that cell belongs to the
            // caller and keeps its representation (measured segfault: the frame-owned
            // members boxed while the by-ref parameter's raw cell stayed raw, and the
            // boxed store prologue dereferenced the raw payload word as a pointer).
            let component_boxable = members.iter().all(|name| {
                boxable_component_roots.contains(&component_root(&component_parent, name))
            });
            // A generation whose members collectively store values of more than one
            // representation class needs one boxed layout as well, even when every site is
            // straight-line: the runtime cell keeps its established representation while a
            // store through the alias publishes the value's type, so the next read
            // reinterprets the old payload bits — measured float(1.0E-323) where PHP prints
            // float(2.5) on an int cell, int(4611686018427387904) on the mirror float cell,
            // and pointer garbage where PHP prints integers on an int cell later stored a
            // string (review R6 F-1: clean main prints the PHP output on that very program,
            // so an unboxed Publish there is a publication regression, not a tracked
            // stale-view family). Boxing the generation whole-frame lets each store carry
            // its own representation, which is PHP's semantics for a reference write.
            // Null-literal stores (Void) establish no representation of their own — the
            // null-initialized promotion re-boxes those cells — so they do not count towards
            // the mix by themselves. A Void store on a generation that ALSO established a
            // concrete representation and has no null-initialized member does need the
            // boxed-layout decision: publishing Void retypes the slot and owner payload
            // metadata, so the next store writes no payload and the reads reinterpret the
            // old bits — measured `string(1) "` plus exit 255 where PHP and clean main print
            // `string(1) "b"` on a string cell, and float(5.0E-324) where both print
            // float(2.5) on a float cell (review R7 F-1, verified against a clean main
            // build; the int/bool/array word-payload cells are unaffected because their
            // payload is the word itself). Such a generation is boxed — each store then
            // carries its own representation — or keeps the legacy lowering when the
            // markable predicate refuses it. A member with an inexact store likewise needs
            // the boxed-layout decision whenever the generation also established a concrete
            // representation: its runtime class is unmodeled, and the markable predicate
            // refuses inexact members, so such a generation keeps the legacy lowering
            // instead of publishing a type the cell cannot hold (review R6 F-1/F-2). A
            // generation whose only concrete evidence is a null-initialized member keeps
            // publishing: its cell is re-boxed to Mixed at the alias site, which already
            // carries every store's own representation.
            let mut repr_classes: std::collections::HashSet<std::mem::Discriminant<PhpType>> =
                std::collections::HashSet::new();
            let mut any_inexact = false;
            let mut any_concrete_exact = false;
            let mut any_void_store = false;
            for name in &members {
                if let Some(name_facts) = facts.names.get(name) {
                    any_inexact |= name_facts.inexact_assignment;
                    for site in &name_facts.assigns {
                        if site.ty == PhpType::Void {
                            any_void_store = true;
                            continue;
                        }
                        any_concrete_exact = true;
                        repr_classes.insert(std::mem::discriminant(&site.ty.codegen_repr()));
                    }
                }
            }
            // The null-initialized carve-out applies only when the CELL this generation
            // formed on — the source of its first formation site — is itself null-
            // initialized: that cell is re-boxed to Mixed at the alias site and already
            // carries every store's own representation. A null-initialized local JOINING
            // a concrete cell ( `$r = null; $a = 1; $r =& $a` ) abandons its own null cell
            // and shares the concrete one, which is NOT re-boxed — the old any-member
            // check falsely suppressed the inexact/void routing there and decided Publish,
            // causing an EIR backend error on the next inexact store (measured
            // "local load from PHP type Str as Int" where clean main prints int(1) int(1)
            // and exits 0; review R15 GLM F-1).
            let formation_source_null_init = indices.first().is_some_and(|&index| {
                let source = &facts.ref_alias_sites[index].source;
                facts.names.get(source).is_some_and(|name_facts| {
                    !name_facts.assigns.is_empty()
                        && name_facts
                            .assigns
                            .iter()
                            .all(|site| site.ty == PhpType::Void)
                })
            });
            let class_mix = repr_classes.len() > 1;
            let inexact_on_concrete =
                any_inexact && any_concrete_exact && !formation_source_null_init;
            // A Void store beside a concrete exact store on a generation whose formation
            // cell is not null-initialized publishes Void into the payload metadata of a
            // cell that still holds its old representation (review R7 F-1): route it
            // through the boxed-layout decision like the class mix and inexact cases.
            let void_on_concrete =
                any_void_store && any_concrete_exact && !formation_source_null_init;
            let needs_boxing =
                conditional || class_mix || inexact_on_concrete || void_on_concrete;
            let supported = !self.strict_locals
                && !facts.contains_eval
                && indices.iter().all(|index| facts.ref_alias_sites[*index].depth == 0)
                && indices.iter().all(|index| {
                    facts.ref_alias_sites[*index].span.identifies_a_node()
                })
                && members.iter().all(|name| {
                    if needs_boxing {
                        self.conditional_ref_alias_name_is_markable(
                            name,
                            facts,
                            pre_bound_own_storage,
                        )
                    } else {
                        self.ref_alias_name_has_frame_owned_storage(
                            name,
                            facts,
                            pre_bound_own_storage,
                        )
                    }
                });
            let conditional_formation = indices
                .iter()
                .any(|index| facts.ref_alias_sites[*index].depth > 0);
            // PHP compliance: when the scan has NO visible assigns for any member of
            // the alias component (all stores are arrays or calls the scan cannot
            // type), a conditional formation makes the cell identity path-dependent
            // but there is no evidence of incompatible representations. PHP keeps the
            // concrete values on every path; force-boxing would widen them to Mixed
            // for no reason and break consumers like `asort` (issue #3093). Decide
            // Legacy (no boxing, no retype skip) in that case only. When ANY assign
            // is visible, keep the existing LegacyConditional behavior — a visible
            // Void beside an invisible array is genuinely incompatible.
            let component_root = members.first()
                .map(|name| component_root(&component_parent, name));
            let has_visible_assigns = component_root
                .as_ref()
                .and_then(|root| component_has_visible_assigns.get(root))
                .copied()
                .unwrap_or(true);
            let decision = if conditional_formation && has_visible_assigns {
                // The binding may not execute on every path AND the scan has type
                // evidence: keep the legacy lowering and mark the site so lowering
                // skips whole-frame payload-metadata retypes, which would be unsound
                // while the aliased cell's identity is path-dependent.
                crate::types::RefAliasGroupDecision::LegacyConditional
            } else if conditional_formation {
                // Conditional formation with no visible type evidence: PHP keeps the
                // concrete values on every path. No boxing, no retype skip.
                crate::types::RefAliasGroupDecision::Legacy
            } else if component_passed_by_ref || component_has_static || component_null_init_rebind || component_foreign_cell || component_caller_owned {
                // A component holding a name the checker types concretely at a typed
                // by-reference position that rejects null, a static local, a
                // null-initialized member that rebinds away at a later straight-line site,
                // a foreign-cell-bound name, or a caller-owned name (by-ref parameter or
                // capture) keeps the legacy lowering for EVERY generation: publication would promote
                // a null-initialized member into a Mixed cell and stamp whole-frame Mixed
                // metadata on the shared names while that member's cell stays raw (or is
                // released at the rebind while remaining members still point at it), so a
                // later store through a shared name would compile a boxed store into that
                // raw cell (measured segfaults where PHP and clean main exit 0; review R10b
                // GLM F-1, R12 GLM F-1 and R13 GLM F-1). The lowering's force-box filter
                // keeps the same components out of the boxed set (context.rs).
                crate::types::RefAliasGroupDecision::Legacy
            } else if !supported {
                crate::types::RefAliasGroupDecision::Legacy
            } else if needs_boxing {
                if component_boxable {
                    crate::types::RefAliasGroupDecision::PublishConditional
                } else {
                    // The component holds storage this body does not own: boxing its
                    // frame-owned members would compile one representation against the
                    // caller's cell on the paths where the shared name points there.
                    crate::types::RefAliasGroupDecision::Legacy
                }
            } else {
                crate::types::RefAliasGroupDecision::Publish
            };
            for index in &indices {
                let site = &facts.ref_alias_sites[*index];
                self.ref_alias_group_decisions.decisions.insert(
                    (
                        self.current_loop_storage_scope.clone(),
                        site.span,
                        site.target.clone(),
                        site.source.clone(),
                    ),
                    decision,
                );
            }
            // Straight-line generations keep their original representation: only a conditional
            // write needs every path to share one boxed layout. Every generation nevertheless
            // records its explicit decision so parameters, captures and other unsupported storage
            // cannot fall through to the default and form a group accidentally.
            if decision != crate::types::RefAliasGroupDecision::PublishConditional {
                continue;
            }
            for name in members {
                self.ref_alias_boxed_locals.insert(name.clone());
                if let Some(name_facts) = facts.names.get(&name) {
                    let windows = membership_windows.get(&(generation, name.clone()));
                    for site in &name_facts.assigns {
                        // Only stores inside one of the name's membership windows in THIS
                        // generation are authorized: a store after the name left belongs to
                        // the next cell and must not be boxed through this generation.
                        let authorized = windows.is_some_and(|windows| {
                            windows.iter().any(|(joined, left)| {
                                joined.is_none_or(|joined| site.ordinal >= joined)
                                    && left.is_none_or(|left| site.ordinal < left)
                            })
                        });
                        if !authorized {
                            continue;
                        }
                        self.ref_alias_mixed_storage_store_sites.insert((
                            self.current_loop_storage_scope.clone(),
                            site.span,
                            name.clone(),
                        ));
                    }
                }
            }
        }
    }

    /// Retires one scoped derived store before its site is decided again.
    pub(crate) fn retire_ref_alias_mixed_storage_store(&mut self, span: Span, name: &str) {
        let key = (
            self.current_loop_storage_scope.clone(),
            span,
            name.to_string(),
        );
        if self.ref_alias_mixed_storage_store_sites.remove(&key) {
            self.retired_ref_alias_mixed_storage_store_sites.insert(key);
        }
    }

    /// Returns whether `name`'s cell belongs to the caller rather than this body: a
    /// by-reference parameter or capture. A component holding such a member cannot be boxed
    /// at all — that cell keeps the representation the caller compiled, and boxing the
    /// frame-owned siblings would compile one representation against it on the paths where
    /// the shared name points there (measured segfault). By-value parameters, even typed
    /// ones, are frame-owned: the entry hoist boxes them like any other marked local, so
    /// they do not gate the component.
    fn ref_alias_name_is_caller_owned(&self, name: &str, facts: &Facts) -> bool {
        let Some(_) = facts.names.get(name) else {
            return false;
        };
        self.active_ref_params.contains(name) || self.by_ref_captured_locals.contains(name)
    }

    /// Returns whether the body owns `name`'s storage. This is the straight-line eligibility
    /// predicate: the checker's actual value type and the existing reference-output lowering are
    /// sufficient even when the syntactic pre-scan could not spell the type exactly or a call writes
    /// through the alias. A bare by-ref call intentionally keeps this existing publication path;
    /// the conditional predicate below rejects it only when another write makes the generation
    /// conditional. Static object publication after such a call remains tracked in #2954.
    fn ref_alias_name_has_frame_owned_storage(
        &self,
        name: &str,
        facts: &Facts,
        pre_bound_own_storage: &HashMap<String, PhpType>,
    ) -> bool {
        let Some(name_facts) = facts.names.get(name) else {
            return false;
        };
        !name_facts.alias_storage_external
            && !pre_bound_own_storage.contains_key(name)
            && !self.active_ref_params.contains(name)
            && !self.local_binding_depth.contains_key(name)
            && !self.active_globals.contains(name)
            && !self.static_local_names.contains(name)
            && !self.typed_local_names.contains_key(name)
            && !self.by_ref_captured_locals.contains(name)
            && !self.name_is_seeded_program_storage(name)
            && !self.top_level_binding_is_program_global(name)
    }

    /// Returns whether the body owns `name`'s storage and the scan modeled every write needed to
    /// box it safely across every path of a conditional alias generation.
    fn conditional_ref_alias_name_is_markable(
        &self,
        name: &str,
        facts: &Facts,
        pre_bound_own_storage: &HashMap<String, PhpType>,
    ) -> bool {
        let Some(name_facts) = facts.names.get(name) else {
            return false;
        };
        self.ref_alias_name_has_frame_owned_storage(name, facts, pre_bound_own_storage)
            && !name_facts.passed_by_ref
            && !name_facts.inexact_assignment
            && name_facts.assigns.iter().all(|site| site.span.identifies_a_node())
    }

    /// Gives boxed `Mixed` storage to every local that only ever holds `null` (each of its
    /// assignments is the `null` literal) and is passed bare to a call that may bind it by
    /// reference: `$read = null; mysqli_poll($read, …)`. Its natural storage is `void`, which no
    /// value written through the reference fits; the boxed slot is the callee's own cell, so the
    /// write needs no conversion. Marked silently — nothing about the program is incompatible.
    fn mark_null_reference_outputs(&mut self, facts: &Facts) {
        for (name, name_facts) in &facts.names {
            if !name_facts.passed_by_ref
                || name_facts.disqualified
                || name_facts.assigns.is_empty()
                || !name_facts.assigns.iter().all(|site| matches!(site.ty, PhpType::Void))
                || !name_facts.assigns.iter().all(|site| site.span.identifies_a_node())
                || self.active_ref_params.contains(name)
                || self.local_binding_depth.contains_key(name)
                || self.name_is_seeded_program_storage(name)
            {
                continue;
            }
            for site in &name_facts.assigns {
                self.mixed_storage_store_sites
                    .entry(site.span)
                    .or_default()
                    .insert(name.clone());
            }
            self.mixed_storage_locals.insert(name.clone());
        }
    }

    /// Returns the first assignment to `name` that the checker will REJECT, paired with the type
    /// the binding holds when it is reached — or `None` when the name is not markable at all.
    ///
    /// The assignments are replayed in source order through `merged_assignment_type`, exactly as
    /// `merge_local_assignment_type` will, instead of being compared pairwise. Pairwise comparison
    /// looks at conflicts the running binding has already resolved: in `$a = "s"; $a = 0; if (…) {
    /// $a = 1; }` the pair (`string`, `int` at depth 1) fails, but by the time the branch is
    /// reached `$a` has been re-bound to `int` by the depth-0 retype path and the program compiles
    /// today. Marking it would box a local for a conflict that no longer exists.
    ///
    /// The plan's "at least one member of the failing pair at depth > 0" rule falls out of the
    /// replay rather than being tested separately: a conflict where BOTH the binding and the new
    /// assignment sit at depth 0 is exactly the one `Checker::local_binding_is_killable` accepts,
    /// so it is left to the fresh-binding retype path — two unboxed slots, strictly better codegen.
    fn first_rejected_assignment<'a>(
        &self,
        name: &str,
        facts: &'a NameFacts,
        transparent_regions: &[bool],
        incoming: Option<&PhpType>,
    ) -> Option<(PhpType, &'a AssignSite)> {
        debug_assert!(
            self.name_is_markable(name, facts),
            "first_rejected_assignment must run behind name_is_markable",
        );
        self.replay_assignments(facts, transparent_regions, incoming)
    }

    /// Returns whether `name` is eligible for marking at all, before any evidence is weighed.
    ///
    /// Separated from the replay so the caller can answer it BEFORE building the per-name
    /// transparency vector, which walks every guard region in the body.
    fn name_is_markable(&self, name: &str, facts: &NameFacts) -> bool {
        if facts.disqualified || facts.passed_by_ref || facts.assigns.len() < 2 {
            return false;
        }
        // A reference-aliased name is NEVER markable: the mark gives the local one boxed `Mixed`
        // slot, and for a `use (&$m)` capture that slot IS the caller's storage, so the boxed
        // pointer would be written straight through the alias into the enclosing frame. Measured
        // before this check: the caller's `var_dump($m)` printed a raw pointer (`int(4378264920)`)
        // where PHP prints `string(1) "s"`.
        //
        // `active_ref_params` is the set to consult rather than `ref_aliased_locals`, which
        // `enter_local_binding_scope` has just emptied (a name aliased in the CALLER says nothing
        // about this body). `with_local_storage_context` installs `active_ref_params` — by-ref
        // parameters AND the closure's by-ref captures — before running this scan, and it is the
        // same set `local_binding_is_killable` consults, so the two cannot drift. By-ref captures
        // of closures written INSIDE this body are handled separately, by `disqualify_root`.
        if self.active_ref_params.contains(name) {
            return false;
        }
        // EVERY parameter is excluded, typed or not, by reference or by value.
        //
        // The exclusion is load-bearing, not merely tidy. `merge_local_assignment_type` honours
        // the mark on EVERY assignment path (it used to consult it only on the fresh-insert
        // branch, which a parameter — bound before the first statement — could never take), so a
        // marked parameter would really be re-typed `Mixed` for the whole body and really have its
        // stores boxed. That is storage the parameter already has by another route: an untyped
        // by-value parameter called with two incompatible argument types is `mixed` on the
        // pre-existing specialization path, and a typed one is a contract. Marking it would take
        // the credit for storage this feature did not create, box a slot on the strength of
        // SYNTACTIC evidence where the specialization already has the real types, and file store
        // sites that block DCE tail-sinking and enter the binding-decision ambiguity tally for
        // nothing.
        //
        // `local_binding_depth` is exactly the parameter set here: `enter_local_binding_scope`
        // seeds it with every parameter at depth 0 and this scan runs before the first statement
        // is checked, so nothing else has been bound into it yet. It is also the only one of the
        // per-body sets that is authoritative at top level, where it is empty. By-reference and
        // type-hinted parameters were already excluded via `active_ref_params` /
        // `typed_local_names`; this subsumes both.
        if self.local_binding_depth.contains_key(name) {
            return false;
        }
        // Names the body's INCOMING environment already binds and whose storage the body does NOT
        // own: a superglobal (seeded into every scope, living in shared `_eir_global_*` storage),
        // and `$argc`/`$argv` plus every extern C global (seeded into the TOP-LEVEL environment by
        // `seed_global_env`). Marking one is wrong twice over — the warning credits this feature
        // for storage it never created, and a marked name is bound `PhpType::Mixed` at every
        // assignment, so the mark would BOX program-wide storage the rest of the compiler reaches
        // at its declared type. Measured before this exclusion: `$argv = 1; if (…) { $argv = "s"; }`
        // and the same shape on `$_SESSION` both warned and type-checked, where they are the
        // pre-existing hard error.
        //
        // By-VALUE closure captures are deliberately NOT excluded, even though they too are bound
        // on entry. A capture arrives as a hidden parameter and lives in a slot the CLOSURE's frame
        // owns, so the mark is load-bearing there rather than spurious: the boxed store type is
        // what releases the previous occupant of the capture slot
        // (`test_marked_local_captured_by_value_and_overwritten_in_a_closure`, measured leaking 48
        // bytes without it).
        if self.name_is_seeded_program_storage(name) {
            return false;
        }
        // A decision is only usable if EVERY one of the name's store sites can be named. A
        // `Span::dummy()` identifies no node — it is what every compiler-generated AST node
        // carries — so lowering would either miss the first store (leaving the slot unboxed
        // while the checker types the local `Mixed`) or box unrelated dummy-span assignments
        // across the whole program. Refusing to mark keeps the checker and lowering in
        // lock-step: the body simply reports today's error instead.
        facts
            .assigns
            .iter()
            .all(|site| site.span.identifies_a_node())
    }

    /// Replays a markable name's assignments in source order and returns the first one the checker
    /// will REJECT, paired with the type the binding holds when it is reached.
    ///
    /// `incoming` is `Some` for a name the frame already holds on entry (a by-value capture, a
    /// parameter). Such a name starts from that type instead of from its first store, and never
    /// takes the depth-0 retype arm below: `local_binding_is_killable` needs a binding depth THIS
    /// body recorded, which a capture has not got, so the checker rejects where an unseeded replay
    /// would have re-bound. Both shapes that exposed this hard-errored in permissive mode on code
    /// PHP runs — `use ($m)` then `$m = 1; $m = "s";` at depth 0, and `$m = null;` first (an
    /// unseeded replay starts at `Void`, which absorbs the later `string`, while the checker starts
    /// at the capture's `int`).
    fn replay_assignments<'a>(
        &self,
        facts: &'a NameFacts,
        transparent_regions: &[bool],
        incoming: Option<&PhpType>,
    ) -> Option<(PhpType, &'a AssignSite)> {
        // `(type the binding currently holds, conditional depth the binding was created at)`,
        // mirroring `Checker::local_binding_depth` for this one name. A pre-bound name is seeded
        // at depth 0 — it is bound before the body's first statement — which is also what stops
        // the depth-0 retype arm from applying, since that arm is guarded on eligibility this name
        // does not have.
        let mut binding: Option<(PhpType, u32)> = incoming.map(|ty| (ty.clone(), 0));
        for site in &facts.assigns {
            // An assignment governed by a TRANSPARENT guard region is not a conflict the checker
            // will ever report, and it does not move the binding either. Flow narrowing replaced
            // the name's type with the guard's TARGET for the guarded body (`control_flow` inserts
            // `guard.then_ty` before checking it) and restores the pre-branch binding when the
            // branch ends, so a region the checker accepts in full leaves nothing behind.
            //
            // Skipping those is what stops the scan predicting a rejection the checker never
            // makes: `$a = 1; if (is_string($a)) { $a = "x"; }` used to warn "compile with
            // --strict-locals to make this an error" while `--strict-locals` compiled it CLEAN,
            // and boxed the frame slot (plus blocked constant propagation for the name
            // program-wide) for nothing.
            //
            // Transparency is a property of the WHOLE region, decided by replaying its own
            // assignments from the guard target (see `guard_region_is_transparent`), because the
            // checker carries an in-branch assignment forward to the next statement of the same
            // branch. Judging each assignment against the target on its own was measured wrong
            // three ways, all of them hard errors in permissive mode on code PHP runs:
            // `if (is_string($a)) { $a = "x"; $a = 2; }`, the same across two arms of a nested
            // non-guard `if`, and `if (is_string($a)) { if (is_float($a)) { $a = "x"; } }` — the
            // last one because the acceptance test consulted an outer frame instead of the
            // innermost one, which `record_assign` now selects.
            //
            // The skip is deliberately conditioned on the name ALREADY having a binding: a guard
            // does not narrow a name that has none yet (`guard_narrowing` bails on an unbound
            // plain variable), so the FIRST assignment to a name still counts even when it sits
            // inside a guard naming it.
            //
            // Interplay with the mark's authority in `merge_local_assignment_type`: a name marked
            // on OTHER evidence stays marked, keeps every store site (this loop only decides
            // whether to mark, never which sites to record), and the mark then dominates the
            // narrowing at the guarded assignment too. So the two rules compose: marks win over
            // guards, and a name whose only conflicts are transparently guarded is never marked.
            if binding.is_some()
                && site
                    .guard_region
                    .is_some_and(|region| transparent_regions[region])
            {
                continue;
            }
            let Some((existing, binding_depth)) = binding else {
                binding = Some((site.ty.clone(), site.depth));
                continue;
            };
            if let Some(merged) = self.merged_assignment_type(&existing, &site.ty) {
                binding = Some((merged, binding_depth));
                continue;
            }
            // The plan asks for the merge to fail in BOTH directions before a conflict counts.
            // The checker only tries `existing -> new`, so a one-way failure is left alone: the
            // body keeps today's diagnostic instead of being quietly boxed.
            //
            // Over the types this scan can actually see, no pair reaches here: `record_assign`
            // admits only the EXACT syntactic types (`Int`, `Float`, `Str`, `Bool`, `Void`, the
            // scalar casts, and `Str` from a concatenation), and `merged_assignment_type` is
            // symmetric on every one of those. Kept as a defensive net rather than deleted,
            // because widening `has_exact_syntactic_type` is the natural next change and an
            // asymmetric pair would otherwise be marked on one direction's answer alone.
            if let Some(merged) = self.merged_assignment_type(&site.ty, &existing) {
                binding = Some((merged, binding_depth));
                continue;
            }
            if incoming.is_none() && site.depth == 0 && binding_depth == 0 {
                // `local_binding_is_killable` accepts this: the depth-0 retype path re-binds the
                // name to a fresh slot of the new type, and the replay follows it. Only for a name
                // this body CREATED — a pre-bound one has no binding depth recorded here, so the
                // predicate refuses it and the checker reports the conflict instead.
                binding = Some((site.ty.clone(), 0));
                continue;
            }
            return Some((existing, site));
        }
        None
    }

    /// Decides, for one name, which guard regions are transparent to it.
    ///
    /// Computed once per name and handed to both replays, because a region's verdict depends on
    /// assignments a sequential replay has not reached yet.
    fn transparent_guard_regions(
        &self,
        name: &str,
        facts: &NameFacts,
        guard_regions: &[GuardRegion],
        name_is_pre_bound: bool,
    ) -> Vec<bool> {
        guard_regions
            .iter()
            .map(|region| {
                self.guard_region_is_transparent(name, region, &facts.assigns, name_is_pre_bound)
            })
            .collect()
    }

    /// Returns whether a guard region is INVISIBLE to the marking: the checker accepts every
    /// assignment the region governs, and restores the pre-branch binding when the branch ends, so
    /// nothing inside it is evidence and nothing inside it moves the outer binding.
    ///
    /// The region's own assignments are replayed in source order starting from the guard's TARGET,
    /// which is what `control_flow` installs before checking the guarded body, and each merge
    /// carries forward — the checker does not undo an in-branch assignment until the branch is
    /// over. One failed merge is a rejection the checker really makes, and it disqualifies the
    /// WHOLE region: with the region opaque, its assignments are judged against the outer binding
    /// like any others, which is what produces the mark that makes such a body compile.
    ///
    /// A region containing the name's FIRST assignment is never transparent. The guard could not
    /// have narrowed a name that had no binding yet (`guard_narrowing` bails on an unbound plain
    /// variable), so `target` is not what the branch actually saw and the model does not apply.
    fn guard_region_is_transparent(
        &self,
        name: &str,
        region: &GuardRegion,
        assigns: &[AssignSite],
        name_is_pre_bound: bool,
    ) -> bool {
        // `guard_regions` is per-BODY while `sites` indexes one per-NAME assignment list, and
        // `transparent_guard_regions` maps the whole body list for each name in turn — so this is
        // reached on any body that guards one name and marks another, which is ordinary rather than
        // exotic (`$x` guarded by `is_string`, `$a` divergently assigned, in the same body). It is
        // load-bearing, not a belt-and-braces assertion: without it the replay below would index
        // `assigns` with another name's site numbers and panic out of range. Answering `false`
        // leans the safe way — no site of THIS name can point at a foreign region, so the answer is
        // never consulted, and "not transparent" only ever means "keep the evidence".
        if region.name != name {
            return false;
        }
        // A region holding the name's FIRST in-body assignment is transparent only for a name the
        // frame already holds. For one the body CREATES, the guard had nothing to narrow —
        // `guard_narrowing` bails on an unbound plain variable — so `target` is not what the branch
        // actually saw. A capture is bound on entry, the guard really does fire at its first
        // in-body store, and treating that region as opaque made the body WARN while
        // `--strict-locals` compiled it clean: the same false advice, arrived at from the other
        // direction.
        if !name_is_pre_bound && region.sites.contains(&0) {
            return false;
        }
        let mut current = region.target.clone();
        for &site in &region.sites {
            match self.merged_assignment_type(&current, &assigns[site].ty) {
                Some(merged) => current = merged,
                None => return false,
            }
        }
        true
    }
}


/// Returns `name`'s current alias generation, creating a singleton generation on first use.
fn alias_generation(
    generation_of: &mut HashMap<String, usize>,
    generation_members: &mut Vec<BTreeSet<String>>,
    name: &str,
) -> usize {
    if let Some(generation) = generation_of.get(name) {
        return *generation;
    }
    let generation = generation_members.len();
    generation_members.push(BTreeSet::from([name.to_string()]));
    generation_of.insert(name.to_string(), generation);
    generation
}

/// Records one statement-form assignment to `name`.
fn record_assign(
    checker: &Checker,
    facts: &mut Facts,
    name: &str,
    value: &Expr,
    depth: u32,
    span: Span,
) {
    // The INNERMOST open guard on this name governs the assignment, because the checker's
    // narrowings compose: an inner `is_float($a)` re-narrows what an outer `is_string($a)` just
    // installed. `rev().find` takes that one; an `any` over the whole stack let an outer frame
    // answer for a branch an inner one owns.
    let guard_region = facts
        .open_guards
        .iter()
        .rev()
        .find(|(guarded, _)| guarded == name)
        .map(|(_, region)| *region);
    let entry = facts.names.entry(name.to_string()).or_default();
    // A value this scan cannot type EXACTLY is not evidence, it is a guess.
    // `infer_expr_type_syntactic` answers `Int` for everything it does not recognise — a plain
    // `$a = $b`, a user function call, a property read — so trusting it here would mark locals in
    // programs that type-check perfectly well today, and a marked local's storage is boxed. Any
    // inexact value therefore disqualifies the name outright, which keeps the marking confined to
    // programs the checker rejects without it.
    let Some(ty) = exact_assignment_type(checker, value) else {
        entry.disqualified = true;
        entry.inexact_assignment = true;
        if depth > 0 {
            entry.conditional_write = true;
        }
        return;
    };
    let site = entry.assigns.len();
    entry.assigns.push(AssignSite {
        ty,
        depth,
        span,
        ordinal: facts.ordinal,
        guard_region,
    });
    // The region has to know which of the name's assignments it governs, because transparency is
    // decided over the whole region once the walk has seen all of them.
    if let Some(region) = guard_region {
        facts.guard_regions[region].sites.push(site);
    }
}

/// Returns the assignment type when it is a property of the expression itself.
///
/// Literals, scalar casts and concatenations are typed syntactically. A direct call contributes
/// its DECLARED return type when that type is concrete: `grapheme_substr()` answers
/// `string|false`, which is enough to detect a branch-divergent store against
/// `grapheme_strlen()`'s `int|false` without consulting the flow environment. Calls whose return
/// type is `mixed`, `void` or `never` stay guesses and disqualify the name.
fn exact_assignment_type(checker: &Checker, value: &Expr) -> Option<PhpType> {
    if has_exact_syntactic_type(value) {
        return Some(infer_expr_type_syntactic(value));
    }
    let ExprKind::FunctionCall { name, .. } = &value.kind else {
        return None;
    };
    let raw = name.as_str();
    let trimmed = raw.trim_start_matches('\\');
    let ty = if let Some(signature) = checker
        .functions
        .get(raw)
        .or_else(|| checker.functions.get(trimmed))
        .cloned()
        .or_else(|| crate::types::builtin_call_sig(trimmed))
    {
        signature.return_type
    } else {
        // Synthetic Intl declarations are intentionally untyped at the bridge surface; their
        // shared contract owns the PHP-visible return type.
        let contract = elephc_builtin_contract::lookup(trimmed)?;
        crate::builtins::convert::type_spec_to_php(&contract.returns)
    };
    if matches!(ty, PhpType::Mixed | PhpType::Void | PhpType::Never) {
        return None;
    }
    Some(ty)
}

/// Marks `name` as never eligible for mixed storage in this body.
#[track_caller]
fn disqualify(facts: &mut Facts, name: &str) {
    let name_facts = facts.names.entry(name.to_string()).or_default();
    name_facts.disqualified = true;
    name_facts.alias_storage_external = true;
    if facts.current_depth > 0 {
        name_facts.conditional_write = true;
    }
}

/// Disqualifies the local at the root of an lvalue/reference access chain.
///
/// Mirrors `Checker::record_reference_alias_root`: a write to (or reference into) `$a[0]` or
/// `$o->p` reaches `$a` / `$o` too.
fn disqualify_root(facts: &mut Facts, expr: &Expr) {
    let mut current = expr;
    loop {
        match &current.kind {
            ExprKind::Variable(name) => {
                disqualify(facts, name);
                return;
            }
            ExprKind::ArrayAccess { array: base, .. }
            | ExprKind::PropertyAccess { object: base, .. }
            | ExprKind::NullsafePropertyAccess { object: base, .. }
            | ExprKind::DynamicPropertyAccess { object: base, .. }
            | ExprKind::NullsafeDynamicPropertyAccess { object: base, .. }
            | ExprKind::Spread(base)
            | ExprKind::ErrorSuppress(base)
            | ExprKind::NamedArg { value: base, .. } => current = base,
            _ => return,
        }
    }
}

/// Returns whether `expr`'s syntactic type is EXACT rather than a fallback guess.
///
/// Only shapes whose type is fixed by the SHAPE ITSELF qualify: literals, scalar casts and
/// string concatenation. For those the checker's own inference agrees by construction, so a pair
/// this scan judges incompatible is a pair the checker would reject. Everything else —
/// variables, calls, array literals, arithmetic — is either an approximation or depends on facts
/// only the typed walk has, and is treated as unknown.
fn has_exact_syntactic_type(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null => true,
        // An `(array)` cast's ELEMENT type is not knowable syntactically, so it is excluded.
        ExprKind::Cast { target, .. } => !matches!(target, crate::parser::ast::CastType::Array),
        // `.` casts BOTH operands to string and yields a string for every operand pair, so its
        // result type is a property of the operator rather than of what it is applied to: the
        // operands need no exactness of their own, and neither layer ever answers anything else
        // (`infer_expr_type_syntactic` and `Checker::binary_op_type` both return `Str`
        // unconditionally). Without this arm the commonest heterogeneous shape there is —
        // `$a = 0; … $a = "s" . $i;` — stayed a hard "cannot reassign" error.
        ExprKind::BinaryOp {
            op: crate::parser::ast::BinOp::Concat,
            ..
        } => true,
        _ => false,
    }
}

/// Walks a straight-line block of statements at `depth`.
fn collect_block(checker: &Checker, stmts: &[Stmt], depth: u32, facts: &mut Facts) {
    for stmt in stmts {
        collect_stmt(checker, stmt, depth, facts);
    }
}

/// Walks the body a `condition` GUARDS, remembering the local that condition narrows (if any) for
/// the whole of it.
///
/// An assignment to that local inside the body is merged by the checker against the guard's TARGET
/// type rather than against the running binding, and is undone when the construct restores the
/// pre-branch narrowing — so it is neither conflict evidence nor a change to the binding. See
/// [`Checker::first_rejected_assignment`], which acts on the flag this records.
fn collect_type_guarded_block(
    checker: &Checker,
    condition: &Expr,
    body: &[Stmt],
    depth: u32,
    facts: &mut Facts,
) {
    // `instanceof <Template>` does not narrow to the template's member-less marker (see
    // `Checker::guard_narrowing`), and what it narrows to depends on the local's current type,
    // which this syntactic scan does not know. Not recognising it costs at most a spurious
    // warning, never a missing mark.
    let guarded = type_guard_subject(condition).filter(|(_, target)| {
        !matches!(target, PhpType::Object(class) if checker.names_generic_template(class))
    });
    if let Some((name, target)) = &guarded {
        let region = facts.guard_regions.len();
        facts.guard_regions.push(GuardRegion {
            name: (*name).to_string(),
            target: target.clone(),
            sites: Vec::new(),
        });
        facts.open_guards.push(((*name).to_string(), region));
    }
    collect_block(checker, body, depth, facts);
    if guarded.is_some() {
        // Only the OPEN-guard stack is popped. The region itself outlives the walk of its body:
        // `first_rejected_assignment` replays it to decide transparency.
        facts.open_guards.pop();
    }
}

/// Returns the LOCAL a condition narrows in the branch it guards, and the type it narrows it TO.
///
/// Mirrors `checker::stmt_check::narrowing::guard_receiver_and_target` — the checker's own guard
/// recogniser — narrowed to the cases where the guarded branch really sees the guard's TARGET:
/// - the receiver must be a plain `Variable`, the only receiver shape `guard_env_key` keys as a
///   local (property places live under a `\x01` sigil and are not locals at all);
/// - the guard must not be negated. A leading `!`, a `!==` comparison and `isset(…)` all give the
///   guarded branch the guard's COMPLEMENT, which for a concrete type is that type unchanged — so
///   the checker really does reject an incompatible assignment there and the marking is right;
/// - the target must be stateable as one `PhpType`. `is_array($x)` narrows to the element-agnostic
///   array FAMILY (`GuardTarget::AnyArray`), and is modelled by that target's own fallback,
///   `Mixed` — see the arm itself for why that is exact for every name this scan can mark.
///
/// `isset($x)`, `!==` and a leading `!` are the checker's SELF-NEGATING guards: their branch sees
/// the COMPLEMENT, which for a concrete type is that type unchanged, so the checker really does
/// reject an incompatible store there and the mark is right. `is_object` is not a narrowing
/// predicate the checker supports at all. All four are correctly absent.
///
/// The type is returned because the caller has to ask whether the guard's target ACCEPTS what the
/// guarded branch assigns: `is_string($a)` followed by `$a = "x"` is accepted and is not evidence,
/// while `is_float($a)` followed by `$a = "s"` is rejected by the checker and is.
///
/// Answering `None` for a shape the checker does narrow costs only a spurious warning (the
/// pre-existing behaviour); answering `Some` for one it does not would suppress a mark the body
/// needs, so this stays strictly narrower than the recogniser it mirrors.
fn type_guard_subject(condition: &Expr) -> Option<(&str, PhpType)> {
    match &condition.kind {
        ExprKind::FunctionCall { name, args } if args.len() == 1 => {
            // The same predicate spellings `guard_receiver_and_target` accepts, and the same
            // targets: `is_null` narrows to `Void`, which is how elephc models a value's null.
            let target = match crate::names::php_symbol_key(name.trim_start_matches('\\')).as_str()
            {
                "is_int" | "is_integer" | "is_long" => PhpType::Int,
                "is_float" | "is_double" => PhpType::Float,
                "is_real" if !crate::strict_php::is_enabled() => PhpType::Float,
                "is_string" => PhpType::Str,
                "is_bool" => PhpType::Bool,
                "is_null" => PhpType::Void,
                "is_callable" => PhpType::Callable,
                // `is_array` narrows to the element-agnostic array FAMILY, which has no single
                // `PhpType`. `Mixed` is what `GuardTarget::AnyArray::fallback_type` yields, and
                // `narrow_to` reaches for that fallback whenever the guarded name is not ALREADY
                // array-typed — which a name this scan can mark never is, because
                // `has_exact_syntactic_type` refuses array literals and `(array)` casts outright.
                // Leaving it unrecognised was the one remaining source of false advice:
                // `$a = 1; if (is_array($a)) { $a = "x"; }` warned that `--strict-locals` would
                // reject the body while strict compiled it clean.
                "is_array" => PhpType::Mixed,
                _ => return None,
            };
            Some((guarded_variable_name(&args[0])?, target))
        }
        ExprKind::InstanceOf { value, target } => match target {
            InstanceOfTarget::Name(class) => Some((
                guarded_variable_name(value)?,
                PhpType::Object(class.as_str().to_string()),
            )),
            // `generics::classes` names the instantiated class before this scan runs, so a
            // generic target here would be a template — which narrows to no storage at all.
            InstanceOfTarget::Generic(_) => None,
            InstanceOfTarget::Expr(_) => None,
        },
        // `$x === null` / `$x === false` (either operand order). `!==` is the negated form and is
        // deliberately not recognised.
        ExprKind::BinaryOp {
            left,
            op: crate::parser::ast::BinOp::StrictEq,
            right,
        } => {
            let (receiver, literal) = match guarded_variable_name(left) {
                Some(receiver) => (receiver, &right.kind),
                None => (guarded_variable_name(right)?, &left.kind),
            };
            match literal {
                ExprKind::Null => Some((receiver, PhpType::Void)),
                ExprKind::BoolLiteral(false) => Some((receiver, PhpType::False)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Returns the name behind a plain `$var` guard receiver, and `None` for every other shape.
fn guarded_variable_name(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Variable(name) => Some(name.as_str()),
        _ => None,
    }
}

/// Walks one statement.
///
/// Exhaustive over `StmtKind` on purpose: a new statement form that can write a local must be
/// classified here rather than silently defaulting to "reads nothing", which would let the scan
/// mark a name some other statement also writes.
///
/// `depth` mirrors `Checker::local_conditional_depth`, which `check_stmt` raises for the WHOLE of
/// `If`/`IfDef`/`Switch`/`While`/`DoWhile`/`For`/`Foreach`/`Try`/`Throw`/`IncludeOnceGuard`
/// (conditions, `for` update and loop subjects included). The one exception is a `for`
/// initializer, which runs unconditionally and is checked at the statement's own depth.
fn collect_stmt(checker: &Checker, stmt: &Stmt, depth: u32, facts: &mut Facts) {
    let previous_depth = facts.current_depth;
    facts.current_depth = depth;
    facts.ordinal += 1;
    crate::strict_php::with_source_mode(stmt.source_mode, || {
        collect_stmt_in_current_source_mode(checker, stmt, depth, facts);
    });
    facts.current_depth = previous_depth;
}

/// Collects one statement after installing the same physical source profile as the checker.
fn collect_stmt_in_current_source_mode(checker: &Checker, stmt: &Stmt, depth: u32, facts: &mut Facts) {
    match &stmt.kind {
        StmtKind::Assign { name, value } => {
            // `$x .= "a"` / `$x ??= 1` reach the checker as a plain `Assign` whose value is a
            // synthesized self-read at the statement's own span. A compound assignment is a
            // read-modify-write, not the clean whole-value store the mixed contract needs.
            if is_compound_assignment_self_read(value, name, stmt.span) {
                disqualify(facts, name);
            } else {
                record_assign(checker, facts, name, value, depth, stmt.span);
            }
            collect_expr(checker, value, depth, facts);
        }
        StmtKind::TypedAssign { type_expr: _, name, value } => {
            // A declared type is a programmer contract and stays strict in both modes.
            disqualify(facts, name);
            collect_expr(checker, value, depth, facts);
        }
        StmtKind::RefAssign { target, source } => {
            // File every reference-assignment site whatever its source shape: lowering consults
            // the conditional ones to skip whole-frame payload-metadata retypes, and a
            // non-variable source records no publication decision of its own.
            facts.ref_assign_sites.push((stmt.span, target.clone(), depth));
            if let ExprKind::Variable(source_name) = &source.kind {
                for name in [target.as_str(), source_name.as_str()] {
                    facts.names.entry(name.to_string()).or_default().disqualified = true;
                }
                if target != source_name {
                    facts.ref_alias_sites.push(RefAliasSite {
                        target: target.clone(),
                        source: source_name.clone(),
                        depth,
                        span: stmt.span,
                        ordinal: facts.ordinal,
                    });
                }
            } else {
                disqualify(facts, target);
                if let Some(target_facts) = facts.names.get_mut(target) {
                    target_facts.foreign_cell_bound = true;
                }
                disqualify_root(facts, source);
            }
            collect_expr(checker, source, depth, facts);
        }
        StmtKind::ArrayAssign { array, index, value } => {
            disqualify(facts, array);
            if matches!(value.kind, ExprKind::Reference(_)) {
                facts.reference_entry_receivers.insert(array.clone());
            }
            collect_expr(checker, index, depth, facts);
            collect_expr(checker, value, depth, facts);
        }
        StmtKind::ArrayPush { array, value } => {
            // A compiler-generated helper body may use a `$result[]` accumulator in the same
            // body that carries user statements. Its dummy span names no source local, so it
            // is not evidence against a user variable that happens to share the name.
            if stmt.span.identifies_a_node() {
                disqualify(facts, array);
            }
            collect_expr(checker, value, depth, facts);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            disqualify_root(facts, target);
            collect_expr(checker, target, depth, facts);
            collect_expr(checker, value, depth, facts);
        }
        StmtKind::ListUnpack { vars, value } => {
            for var in vars {
                disqualify(facts, var);
            }
            collect_expr(checker, value, depth, facts);
        }
        StmtKind::Global { vars } => {
            for var in vars {
                disqualify(facts, var);
            }
        }
        StmtKind::StaticVar { name, init } => {
            // A `static` local's storage outlives the call, so the body does not own its layout.
            disqualify(facts, name);
            // ...and record the static class itself: the component-Legacy planner rule and
            // the lowering force-box filter key on this flag, not on the shared
            // `alias_storage_external` mark (review R12 GLM F-1).
            facts.names.entry(name.clone()).or_default().static_local = true;
            collect_expr(checker, init, depth, facts);
        }
        StmtKind::Foreach { array, key_var, value_var, value_by_ref, body } => {
            if let Some(key_var) = key_var {
                disqualify(facts, key_var);
            }
            // The value variable is disqualified for BOTH forms, and the by-REFERENCE form needs
            // it: `foreach ($arr as &$v)` leaves `$v` bound to the last element's storage and
            // lowering ref-binds its slot, so a mark would promise whole-frame boxed `Mixed` for a
            // name whose value does not live in that slot. The checker's twin of this exclusion is
            // the permanent `ref_aliased_locals` marking in `stmt_check::control_flow`; the two
            // are independent, so a pre-bound `$v` with branch-divergent assignments is refused
            // here whether or not the alias marking is consulted.
            disqualify(facts, value_var);
            if *value_by_ref {
                // `foreach ($arr as &$v)` takes references INTO `$arr`'s elements.
                disqualify_root(facts, array);
            }
            collect_expr(checker, array, depth + 1, facts);
            collect_block(checker, body, depth + 1, facts);
        }
        StmtKind::Echo(expr) | StmtKind::ExprStmt(expr) => collect_expr(checker, expr, depth, facts),
        // `check_stmt` puts `throw` in a conditional scope, so its operand is one level deeper.
        StmtKind::Throw(expr) => collect_expr(checker, expr, depth + 1, facts),
        StmtKind::Return(value) => {
            if let Some(value) = value {
                collect_expr(checker, value, depth, facts);
            }
        }
        StmtKind::ConstDecl { name: _, value } => collect_expr(checker, value, depth, facts),
        StmtKind::Include { path, .. } => collect_expr(checker, path, depth, facts),
        StmtKind::PropertyAssign { object, property: _, value }
        | StmtKind::PropertyArrayPush { object, property: _, value } => {
            collect_expr(checker, object, depth, facts);
            collect_expr(checker, value, depth, facts);
        }
        StmtKind::PropertyArrayAssign { object, property: _, index, value } => {
            collect_expr(checker, object, depth, facts);
            collect_expr(checker, index, depth, facts);
            collect_expr(checker, value, depth, facts);
        }
        StmtKind::StaticPropertyAssign { receiver: _, property: _, value }
        | StmtKind::StaticPropertyArrayPush { receiver: _, property: _, value } => {
            collect_expr(checker, value, depth, facts);
        }
        StmtKind::StaticPropertyArrayAssign { receiver: _, property: _, index, value } => {
            collect_expr(checker, index, depth, facts);
            collect_expr(checker, value, depth, facts);
        }
        // Straight-line groupings: the statements inside run exactly when the group does.
        StmtKind::Synthetic(body) | StmtKind::NamespaceBlock { name: _, body } => {
            collect_block(checker, body, depth, facts)
        }
        // Conditional groups. The checker raises its depth for the whole statement, condition
        // included, so this does the same.
        StmtKind::IncludeOnceGuard { label: _, body } => {
            collect_block(checker, body, depth + 1, facts)
        }
        StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
            collect_expr(checker, condition, depth + 1, facts);
            collect_type_guarded_block(checker, condition, then_body, depth + 1, facts);
            for (condition, body) in elseif_clauses {
                collect_expr(checker, condition, depth + 1, facts);
                collect_type_guarded_block(checker, condition, body, depth + 1, facts);
            }
            // The ELSE body sees the guard's COMPLEMENT, not its target, so an assignment there is
            // merged against the running binding exactly as an unguarded one is.
            if let Some(else_body) = else_body {
                collect_block(checker, else_body, depth + 1, facts);
            }
        }
        StmtKind::IfDef { symbol: _, then_body, else_body } => {
            collect_block(checker, then_body, depth + 1, facts);
            if let Some(else_body) = else_body {
                collect_block(checker, else_body, depth + 1, facts);
            }
        }
        // `check_control_flow_stmt` narrows a `while` CONDITION's guard over the loop body (the
        // condition is re-evaluated before every iteration, so it holds on entry to each one).
        StmtKind::While { condition, body } => {
            collect_expr(checker, condition, depth + 1, facts);
            collect_type_guarded_block(checker, condition, body, depth + 1, facts);
        }
        // A `do`/`while` body runs BEFORE its condition is ever evaluated, so the checker applies
        // no narrowing to it and neither does this.
        StmtKind::DoWhile { body, condition } => {
            collect_expr(checker, condition, depth + 1, facts);
            collect_block(checker, body, depth + 1, facts);
        }
        StmtKind::For { init, condition, update, body } => {
            // `check_stmt` puts the `for` in one conditional scope, but the checker lowers the
            // depth back for the INITIALIZER, which runs exactly once whenever the statement
            // does: an assignment there is at the statement's depth. The condition and the
            // update repeat with the body and stay at the body's depth.
            if let Some(init) = init {
                collect_stmt(checker, init, depth, facts);
            }
            if let Some(condition) = condition {
                collect_expr(checker, condition, depth + 1, facts);
            }
            if let Some(update) = update {
                collect_stmt(checker, update, depth + 1, facts);
            }
            collect_block(checker, body, depth + 1, facts);
        }
        StmtKind::Switch { subject, cases, default } => {
            collect_expr(checker, subject, depth + 1, facts);
            for (patterns, body) in cases {
                for pattern in patterns {
                    collect_expr(checker, pattern, depth + 1, facts);
                }
                collect_block(checker, body, depth + 1, facts);
            }
            if let Some(default) = default {
                collect_block(checker, default, depth + 1, facts);
            }
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            collect_block(checker, try_body, depth + 1, facts);
            for CatchClause { exception_type_args: _, exception_types: _, variable, body } in catches {
                // The catch variable is bound by the clause, not by an assignment statement.
                if let Some(variable) = variable {
                    disqualify(facts, variable);
                }
                collect_block(checker, body, depth + 1, facts);
            }
            if let Some(finally_body) = finally_body {
                collect_block(checker, finally_body, depth + 1, facts);
            }
        }
        // Declarations own SEPARATE bodies, each of which gets its own scan at its own entry
        // point. Descending into them here would attribute a callee's assignments to this frame.
        StmtKind::FunctionDecl { .. }
        | StmtKind::ClassDecl { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::TraitDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. }
        // Leaves: no sub-statements and no sub-expressions.
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. } => {}
    }
}

/// Walks one expression.
///
/// Exhaustive over `ExprKind`: every shape that can WRITE a local (an expression-form assignment,
/// `++`/`--`, a by-reference call argument, a by-reference capture) disqualifies the name it
/// reaches, and every other shape recurses into its children.
fn collect_expr(checker: &Checker, expr: &Expr, depth: u32, facts: &mut Facts) {
    let previous_depth = facts.current_depth;
    facts.current_depth = depth;
    match &expr.kind {
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs() {
                collect_expr(checker, value, depth + 1, facts);
            }
        },
        ExprKind::Reference(inner) => collect_expr(checker, inner, depth, facts),
        // An expression-form assignment yields the stored value to its enclosing expression, so
        // re-binding it to boxed storage has no single well-defined result to hand back.
        ExprKind::Assignment { target, value, result_target, prelude, conditional_value_temp: _ } => {
            disqualify_root(facts, target);
            if let Some(result_target) = result_target {
                disqualify_root(facts, result_target);
                collect_expr(checker, result_target, depth, facts);
            }
            collect_expr(checker, target, depth, facts);
            collect_expr(checker, value, depth, facts);
            // The prelude runs where the enclosing expression does, so it inherits its depth.
            collect_block(checker, prelude, depth, facts);
        }
        // `++`/`--` is a read-modify-write with its own storage contract (`string_incdec_locals`).
        ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => disqualify(facts, name),
        ExprKind::FunctionCall { name, args } => {
            if is_eval_call(name.as_str()) {
                // Recorded from ANYWHERE in the body — nested inside a condition, an argument,
                // a loop, whatever — because the fact it feeds is body-scoped. `eval` is a
                // language construct in PHP's grammar, so it only ever reaches the checker as
                // this call shape (it cannot be a variable function or a callable string).
                facts.contains_eval = true;
            }
            if is_unset_call(name.as_str()) {
                // A name mentioned in ANY `unset` is left to the kill path (or to today's error).
                for arg in args {
                    disqualify_root(facts, arg);
                }
            } else if let Some(positions) = declared_by_ref_null_promotion(checker, name, args) {
                // A user / prelude function whose by-reference positions are known: only a
                // by-reference parameter that admits `null` can take a null-only local as
                // boxed storage. One that rejects it (`int &$n`) keeps the local's `null`
                // storage, so the binding check reports php's TypeError at compile time.
                // A by-value position keeps the pre-existing root disqualification (the
                // types.md carve-out documents it) without the passed_by_ref mark.
                for (arg, position) in args.iter().zip(positions) {
                    match position {
                        DeclaredArgPosition::Pointer => {
                            // `?ptr<T> &$p` gives a null local POINTER storage instead
                            // (see `record_boxed_reference_output`), so such a local is
                            // never boxed here. Root-disqualify without passed_by_ref
                            // marks — pointer storage is its own layout (Greptile
                            // PR #2706 4/5 issue 1).
                            disqualify_root(facts, arg);
                        }
                        DeclaredArgPosition::Promotable => {
                            disqualify_call_arguments(facts, std::slice::from_ref(arg));
                        }
                        DeclaredArgPosition::ByRefRejectsNull => {
                            disqualify_root(facts, arg);
                            // A by-reference position that rejects null (`int &$n`) still
                            // passes the local to a TYPED by-reference callee: the checker
                            // types the local concretely, so lowering must not force-box it
                            // either — a force-boxed local makes the callee read the box
                            // pointer as the payload (measured misread and segfault where
                            // clean main prints the PHP output; review R10 GLM F-1).
                            // Unwrap named/suppressed arguments exactly like disqualify_root
                            // does: a named argument to a typed by-ref position carries the
                            // same mark (review R12 deepseek F-1 — without the unwrap the
                            // marks were lost and the force-box miscompile came back).
                            let mut bare = arg;
                            while let ExprKind::NamedArg { value, .. }
                            | ExprKind::ErrorSuppress(value) = &bare.kind
                            {
                                bare = value;
                            }
                            if let ExprKind::Variable(var) = &bare.kind {
                                let name_facts = facts.names.entry(var.clone()).or_default();
                                name_facts.passed_by_ref = true;
                                name_facts.passed_by_ref_rejects_null = true;
                            }
                        }
                        DeclaredArgPosition::ByValue => {
                            // A by-value position of a callee that declares any
                            // by-reference parameter keeps the pre-existing root
                            // disqualification (the types.md carve-out notes it) but is
                            // NOT marked passed_by_ref: only a genuine by-reference
                            // position may exclude an alias component from force-boxing
                            // (review R10b GLM F-2 / deepseek F-1 — the blanket mark
                            // removed the force-box from a by-value name and segfaulted
                            // a later store through the rebound target).
                            disqualify_root(facts, arg);
                        }
                    }
                }
            } else if callee_may_bind_arguments_by_ref(checker, name) {
                disqualify_call_arguments(facts, args);
            }
            collect_exprs(checker, args, depth, facts);
        }
        // Every other call shape resolves its callee from a value, not from a name the scan can
        // look up, so its arguments are disqualified conservatively: a by-reference parameter
        // anywhere behind them would alias the local for the rest of the body. A named method
        // may still take a null-only local as boxed storage (`mysqli::poll($links, $errors, …)`),
        // unless some class declares that method with a `?ptr<T> &` parameter, whose null local
        // needs pointer storage instead (see `record_boxed_reference_output`).
        ExprKind::MethodCall { object, method, args }
        | ExprKind::NullsafeMethodCall { object, method, args } => {
            disqualify_named_method_arguments(checker, method, facts, args);
            collect_expr(checker, object, depth, facts);
            collect_exprs(checker, args, depth, facts);
        }
        ExprKind::StaticMethodCall { receiver: _, method, args } => {
            disqualify_named_method_arguments(checker, method, facts, args);
            collect_exprs(checker, args, depth, facts);
        }
        // A callee resolved from a value (a closure, a dynamic method or class name, a
        // constructor) can declare any parameter type, a `?ptr<T> &` one included, so a
        // null-only local passed to it keeps its natural storage.
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            disqualify_args(facts, args);
            collect_expr(checker, object, depth, facts);
            collect_expr(checker, method, depth, facts);
            collect_exprs(checker, args, depth, facts);
        }
        ExprKind::NewScopedObject { receiver: _, args }
        | ExprKind::NewObject { class_name: _, args }
        | ExprKind::NewGeneric { class_type: _, args } => {
            // A constructor argument may bind by reference (`__construct(int &$n)`), and the
            // scan runs before the typed walk resolves the constructor signature, so the bare
            // variables carry both passed_by_ref marks — without them the component stays in
            // the force-box set, the entry hoist boxes the local, and the constructor's typed
            // by-ref parameter reads the box pointer as the payload (measured segfault exit
            // 139 where PHP and clean main exit 0; review R14 GLM F-1, constructor variant of
            // the R10 GLM F-1 class). The comment that previously claimed the typed walk
            // resolves those signatures was wrong: the typed walk runs AFTER this scan.
            disqualify_args(facts, args);
            mark_dynamic_call_args_passed_by_ref(facts, args);
            collect_exprs(checker, args, depth, facts);
        }
        ExprKind::ClosureCall { var: _, args } => {
            // A variable-callee call (`$fn($d)`) parses as ClosureCall, not ExprCall: the
            // runtime callee may bind any argument by reference, so the bare variables carry
            // both passed_by_ref marks — without them the component stays in the force-box
            // set, the first-store hoist boxes the local, and the runtime-resolved typed
            // by-ref callee reads the box pointer as the payload (measured pointer-as-payload
            // garbage where PHP and clean main print int(1); review R13, dynamic-call variant
            // of the R10 GLM F-1 class).
            disqualify_args(facts, args);
            mark_dynamic_call_args_passed_by_ref(facts, args);
            collect_exprs(checker, args, depth, facts);
        }
        ExprKind::ExprCall { callee, args } => {
            disqualify_args(facts, args);
            mark_dynamic_call_args_passed_by_ref(facts, args);
            collect_expr(checker, callee, depth, facts);
            collect_exprs(checker, args, depth, facts);
        }
        ExprKind::NewDynamic { name_expr, args } => {
            disqualify_args(facts, args);
            mark_dynamic_call_args_passed_by_ref(facts, args);
            collect_expr(checker, name_expr, depth, facts);
            collect_exprs(checker, args, depth, facts);
        }
        ExprKind::NewDynamicObject { class_name, fallback_class: _, required_parent: _, args } => {
            disqualify_args(facts, args);
            mark_dynamic_call_args_passed_by_ref(facts, args);
            collect_expr(checker, class_name, depth, facts);
            collect_exprs(checker, args, depth, facts);
        }
        // `$v |> $f` passes `$v` as `$f`'s single argument, so the piped value is judged by the
        // rule the ordinary call arm applies to an argument — through the SAME helper, so the two
        // arms cannot drift: a callee that may bind it by reference disqualifies it, a known
        // by-value callee leaves it an ordinary read that is still walked for nested writes.
        // Deciding this by call SYNTAX instead cost `$v |> strval(...)` the mark that the identical
        // `strval($v)` keeps.
        //
        // The only pipe target this scan can resolve is a first-class callable over a plain
        // FUNCTION name: `fn_decls` and the builtin registry are keyed by name, so a callable
        // variable (no signature until inference), a closure literal and a method/static-method
        // first-class callable all stay conservative.
        //
        // Symmetric with the kill/retype side for the `Function(name)` class this arm resolves:
        // both sides read the same `ref_params` source, so a by-value function target marks AND
        // stays killable/retypeable while a by-ref one refuses both. The other resolvable classes
        // (`Method`/`StaticMethod` first-class callables, closures with inferred signatures) are
        // NOT symmetric yet: `infer_pipe_type` resolves them through
        // `check_pipe_known_callable_call` (kill/retype permissive, by-ref rejected per the RFC)
        // while this arm keeps them conservative — the scan has no inference-time state to
        // resolve them. Extending this match the way `ops.rs` resolves those targets is the
        // natural closure of that residual gap; until then the cost is only a withheld mark.
        ExprKind::Pipe { value, callable } => {
            let target_is_known_by_value = match &callable.kind {
                ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
                    !callee_may_bind_arguments_by_ref(checker, name)
                }
                _ => false,
            };
            if !target_is_known_by_value {
                disqualify_root(facts, value);
            }
            collect_expr(checker, value, depth, facts);
            collect_expr(checker, callable, depth, facts);
        }
        ExprKind::Closure { params: _, body: _, capture_refs, .. } => {
            // A `use (&$x)` capture aliases the enclosing body's local and can outlive this
            // statement. The closure's own body is a SEPARATE frame with its own scan, and its
            // parameter defaults are evaluated there, so neither is walked here.
            for capture in capture_refs {
                disqualify(facts, capture);
            }
        }
        ExprKind::IncludeValue { path, once: _, required: _ } => collect_expr(checker, path, depth, facts),
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                collect_expr(checker, key, depth, facts);
            }
            if let Some(value) = value {
                collect_expr(checker, value, depth, facts);
            }
        }
        ExprKind::BinaryOp { left, op: _, right } => {
            collect_expr(checker, left, depth, facts);
            collect_expr(checker, right, depth, facts);
        }
        ExprKind::InstanceOf { value, target } => {
            collect_expr(checker, value, depth, facts);
            if let InstanceOfTarget::Expr(target) = target {
                collect_expr(checker, target, depth, facts);
            }
        }
        ExprKind::YieldFrom(inner)
        | ExprKind::Clone(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { target: _, expr: inner }
        | ExprKind::PtrCast { target_type: _, expr: inner }
        | ExprKind::NamedArg { name: _, value: inner }
        | ExprKind::BufferNew { element_type: _, len: inner } => collect_expr(checker, inner, depth, facts),
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            collect_expr(checker, value, depth, facts);
            collect_expr(checker, default, depth, facts);
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            collect_expr(checker, condition, depth, facts);
            collect_expr(checker, then_expr, depth, facts);
            collect_expr(checker, else_expr, depth, facts);
        }
        ExprKind::Match { subject, arms, default } => {
            collect_expr(checker, subject, depth, facts);
            for (patterns, body) in arms {
                collect_exprs(checker, patterns, depth, facts);
                collect_expr(checker, body, depth, facts);
            }
            if let Some(default) = default {
                collect_expr(checker, default, depth, facts);
            }
        }
        ExprKind::ArrayLiteral(items) => collect_exprs(checker, items, depth, facts),
        ExprKind::ArrayLiteralAssoc(items) => {
            for (key, value) in items {
                collect_expr(checker, key, depth, facts);
                collect_expr(checker, value, depth, facts);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for expr in entry.exprs() {
                    collect_expr(checker, expr, depth, facts);
                }
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_expr(checker, array, depth, facts);
            collect_expr(checker, index, depth, facts);
        }
        ExprKind::PropertyAccess { object, property: _ }
        | ExprKind::NullsafePropertyAccess { object, property: _ }
        | ExprKind::ObjectClassName { object } => collect_expr(checker, object, depth, facts),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_expr(checker, object, depth, facts);
            collect_expr(checker, property, depth, facts);
        }
        ExprKind::FirstClassCallable(target) => {
            if let CallableTarget::Method { object, method: _ } = target {
                collect_expr(checker, object, depth, facts);
            }
        }
        // Leaves. A plain `Variable` is a READ, which never disqualifies.
        ExprKind::Variable(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_)
        | ExprKind::This
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => {}
    }
    facts.current_depth = previous_depth;
}

/// Walks a list of expressions.
fn collect_exprs(checker: &Checker, exprs: &[Expr], depth: u32, facts: &mut Facts) {
    for expr in exprs {
        collect_expr(checker, expr, depth, facts);
    }
}

/// Disqualifies the local at the root of every argument of a call that may bind one by reference.
///
/// Applied per CALL rather than per parameter index: named arguments and spreads make the
/// argument-to-parameter mapping unreliable here, and a call is only reached by this helper when
/// its callee declares a by-reference parameter at all (or cannot be resolved), which is rare.
fn disqualify_call_arguments(facts: &mut Facts, args: &[Expr]) {
    for arg in args {
        let mut bare = arg;
        while let ExprKind::NamedArg { value, .. } = &bare.kind {
            bare = value;
        }
        if let ExprKind::Variable(name) = &bare.kind {
            facts.names.entry(name.clone()).or_default().passed_by_ref = true;
            continue;
        }
        disqualify_root(facts, arg);
    }
}

/// Returns whether a called NAME may bind one of its arguments by reference.
///
/// Answers `true` whenever the callee cannot be resolved statically: an unknown callee could hold
/// a reference to the local for the rest of the body, and over-disqualifying only narrows the
/// feature, while under-disqualifying would box a local a reference still reaches.
fn callee_may_bind_arguments_by_ref(checker: &Checker, name: &Name) -> bool {
    let raw = name.as_str();
    let trimmed = raw.trim_start_matches('\\');
    // Language constructs the registry does not carry, all of which only READ their operand.
    //
    // Compared case-insensitively rather than through `php_symbol_key`, which is an ASCII
    // lowercase and would allocate a `String` at every call node this walk visits for the same
    // answer.
    if ["isset", "empty", "exit", "die"]
        .iter()
        .any(|construct| trimmed.eq_ignore_ascii_case(construct))
    {
        return false;
    }
    if let Some(decl) = checker
        .fn_decls
        .get(raw)
        .or_else(|| checker.fn_decls.get(trimmed))
    {
        // `ref_params` already carries the variadic's flag in its last slot.
        return decl.ref_params.iter().any(|by_ref| *by_ref) || decl.variadic_by_ref;
    }
    if let Some(def) = crate::builtins::registry::lookup(trimmed) {
        return def.ref_params.iter().any(|by_ref| *by_ref);
    }
    true
}

/// Disqualifies every argument root, with no null-only promotion: the arguments of a call
/// whose callee, and so its parameter storage, the scan cannot resolve.
fn disqualify_args(facts: &mut Facts, args: &[Expr]) {
    for arg in args {
        disqualify_root(facts, arg);
    }
}

/// Marks the bare variable arguments of a call whose callee the scan cannot resolve as
/// passed by reference (both flags): the runtime callee may bind them by reference, and a
/// force-boxed or published local would make a runtime-resolved TYPED by-ref callee read
/// the box pointer as the payload (measured pointer-as-payload garbage where PHP and clean
/// main print int(1) — review R13, dynamic-call variant of the R10 GLM F-1 class). The
/// conservative root disqualification from `disqualify_args` is kept on top; the marks only
/// add the force-box filter exclusion and the component-Legacy planner rule, both
/// fail-safe directions. Named/suppressed arguments are unwrapped like disqualify_root does.
fn mark_dynamic_call_args_passed_by_ref(facts: &mut Facts, args: &[Expr]) {
    for arg in args {
        let mut bare = arg;
        while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &bare.kind {
            bare = value;
        }
        if let ExprKind::Variable(name) = &bare.kind {
            let name_facts = facts.names.entry(name.clone()).or_default();
            name_facts.passed_by_ref = true;
            name_facts.passed_by_ref_rejects_null = true;
        }
    }
}

/// Handles the arguments of a call to a method named `method` on a receiver the scan cannot
/// resolve, against every class method (instance or static, case-insensitive) of that name.
/// Per positional argument, a null-only local may take boxed storage only where some
/// candidate binds that position by reference and none declares a pointer type there (a
/// `?ptr<T>` parameter, by reference or by value, needs the local's own null/pointer storage);
/// every other position is disqualified plainly. A method no class declares keeps the generic
/// by-reference handling, and named or spread arguments fall back to the whole-call rule.
/// Class maps already use normalized PHP method keys, so each class needs only two lookups.
fn disqualify_named_method_arguments(checker: &Checker, method: &str, facts: &mut Facts, args: &[Expr]) {
    if args.is_empty() {
        return;
    }
    let method_key = crate::names::php_symbol_key(method);
    let sigs: Vec<&crate::types::FunctionSig> = checker
        .classes
        .values()
        .flat_map(|class| {
            class.methods.get(&method_key).into_iter()
                .chain(class.static_methods.get(&method_key))
        })
        .collect();
    if sigs.is_empty() {
        disqualify_call_arguments(facts, args);
        return;
    }
    for (positional_index, arg) in args.iter().enumerate() {
        // Resolve the parameter this argument binds SEPARATELY for each candidate
        // signature. Named arguments look the parameter up by name within each sig:
        // unrelated classes can declare the same method name with the same parameter
        // at DIFFERENT positions (A::m(int &$n, int $v) vs B::m(int $v, mixed &$n)).
        // The old code resolved the position once via find_map (first matching sig)
        // then checked that position across ALL sigs — so if B::m came first, $n
        // resolved to position 1 and A::m's typed by-ref $n at position 0 was missed
        // (Greptile P1, SHA 098245fbe1: 'Named methods use wrong positions').
        let named_arg_name: Option<&str> = match &arg.kind {
            ExprKind::NamedArg { name, .. } => Some(name.trim_start_matches('$')),
            _ => None,
        };

        // Returns (by_ref, pointer, rejects_null) for this argument, resolved
        // per-signature. For positional/spread args the index is the same across
        // sigs; for named args each sig resolves its own position by name.
        let classify = |sig: &crate::types::FunctionSig| -> (bool, bool, bool) {
            let index: Option<usize> = match named_arg_name {
                Some(arg_name) => sig.params.iter().position(|(param_name, _)| {
                    param_name.trim_start_matches('$') == arg_name
                }),
                None => match &arg.kind {
                    ExprKind::Spread(_) => None,
                    _ => Some(positional_index),
                },
            };
            let Some(index) = index else { return (false, false, false) };
            let by_ref = sig_param_is_by_ref(sig, index);
            let pointer = sig_param_mentions_pointer(sig, index);
            let rejects_null = sig_param_index(sig, index).is_some_and(|param| {
                sig.ref_params.get(param).copied().unwrap_or(false)
                    && !sig.param_type_exprs
                        .get(param)
                        .and_then(|ty| ty.as_ref())
                        .is_none_or(type_expr_expects_boxed_mixed_storage)
            });
            (by_ref, pointer, rejects_null)
        };

        let any_by_ref = sigs.iter().any(|sig| classify(sig).0);
        let any_pointer = sigs.iter().any(|sig| classify(sig).1);
        // A named argument that no candidate signature declares binds no parameter:
        // root-disqualify only, matching the function-call path.
        let any_matched = sigs.iter().any(|sig| {
            let (by_ref, pointer, rejects_null) = classify(sig);
            by_ref || pointer || rejects_null || match named_arg_name {
                Some(arg_name) => sig.params.iter().any(|(param_name, _)| {
                    param_name.trim_start_matches('$') == arg_name
                }),
                None => !matches!(&arg.kind, ExprKind::Spread(_)),
            }
        });

        if !any_matched {
            disqualify_root(facts, arg);
            continue;
        }

        // A typed by-ref position that rejects null on ANY candidate needs the
        // force-box filter exclusion even when an UNRELATED same-named method
        // declares a pointer parameter at this position: the candidate list mixes
        // every class declaring the method name, so gating the mark on the global
        // any_pointer let an unrelated B::m(?ptr<T> $n) suppress the mark
        // A::m(int &$n) needs — the component stayed in the force-box set, the
        // entry hoist boxed the local, and the call passed the boxed cell to the
        // int &$n parameter, which read the box pointer as the payload (measured
        // int(4474472624) where PHP prints int(1) — Greptile P1, SHA 25ff042b1a:
        // 'Unrelated methods break reference calls'). Computed per candidate:
        // rejects_null already implies by_ref (ref_params), so the only new term
        // is the per-candidate !pointer.
        let any_typed_by_ref_rejects_null = sigs.iter().any(|sig| {
            let (by_ref, pointer, rejects_null) = classify(sig);
            by_ref && rejects_null && !pointer
        });

        if any_by_ref && !any_pointer {
            disqualify_call_arguments(facts, std::slice::from_ref(arg));
        } else {
            disqualify_root(facts, arg);
        }
        // The mark is deliberately NOT gated on the any_pointer branch above:
        // the no-promotion rule for pointer candidates (disqualified natural
        // storage, set by disqualify_root in the else branch) and the force-box
        // exclusion required by typed-reference candidates are independent
        // protections, and a pointer candidate needs the natural storage the
        // exclusion also preserves.
        if any_typed_by_ref_rejects_null {
            let mut bare = arg;
            while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &bare.kind {
                bare = value;
            }
            if let ExprKind::Variable(name) = &bare.kind {
                facts.names.entry(name.clone()).or_default().passed_by_ref_rejects_null = true;
            }
        }
    }
}

/// The declared parameter a positional argument `index` binds: its own, or the trailing
/// variadic one past the end.
fn sig_param_index(sig: &crate::types::FunctionSig, index: usize) -> Option<usize> {
    if index < sig.params.len() {
        Some(index)
    } else if sig.variadic.is_some() && !sig.params.is_empty() {
        Some(sig.params.len() - 1)
    } else {
        None
    }
}

/// Whether positional argument `index` binds a by-reference parameter of `sig`.
fn sig_param_is_by_ref(sig: &crate::types::FunctionSig, index: usize) -> bool {
    sig_param_index(sig, index).is_some_and(|param| sig.ref_params.get(param).copied().unwrap_or(false))
}

/// Whether positional argument `index` binds a parameter of `sig` whose type is, or contains,
/// a pointer (by reference or by value).
fn sig_param_mentions_pointer(sig: &crate::types::FunctionSig, index: usize) -> bool {
    sig_param_index(sig, index).is_some_and(|param| {
        sig.param_type_exprs
            .get(param)
            .and_then(|ty| ty.as_ref())
            .is_some_and(type_expr_mentions_pointer)
            || sig.params.get(param).is_some_and(|(_, ty)| php_type_mentions_pointer(ty))
    })
}

/// Whether a resolved parameter type is, or contains, a pointer.
fn php_type_mentions_pointer(ty: &PhpType) -> bool {
    match ty {
        PhpType::Pointer(_) => true,
        PhpType::Union(members) => members.iter().any(php_type_mentions_pointer),
        _ => false,
    }
}

/// Where one argument position of a declared callee sits relative to its by-reference
/// parameters. A by-value position must never be marked passed_by_ref — only a genuine
/// by-reference position may exclude an alias component from force-boxing (review R10b
/// GLM F-2 / deepseek F-1: the blanket mark removed the force-box from a by-value name
/// and segfaulted a later store through the rebound target where PHP and clean main
/// print int(5)).
enum DeclaredArgPosition {
    /// By-reference parameter whose declared type admits `null`: the argument may take
    /// boxed storage.
    Promotable,
    /// By-reference parameter whose declared type rejects null (`int &$n`): the local
    /// keeps its natural storage and is marked passed_by_ref.
    ByRefRejectsNull,
    /// By-reference parameter whose declared type is or contains a `ptr<T>` member
    /// (`?ptr<T> &$p`): the local takes POINTER storage, so it is root-disqualified
    /// without any passed_by_ref mark — pointer storage is neither boxed Mixed nor
    /// the local's natural representation (Greptile PR #2706 4/5 issue 1: the old
    /// callee_binds_pointer_by_ref branch blanket-disqualified every argument of the
    /// call, so sibling typed by-ref params never received their marks).
    Pointer,
    /// By-value position (spreads and extra arguments included): pre-existing root
    /// disqualification only, no passed_by_ref mark.
    ByValue,
}

/// Classifies one declared parameter position for the mixed-storage scan.
///
/// A by-value parameter is `ByValue`. A by-reference parameter whose type is or
/// contains a `ptr<T>` member is `Pointer` (pointer storage, root-disqualified
/// without passed_by_ref marks). A by-reference parameter whose type expects
/// boxed Mixed storage (`mixed`, standalone `null`) is `Promotable`. Any other
/// by-reference parameter (`int &$n`, `?int &$n`) is `ByRefRejectsNull`.
///
/// Extracted as a standalone function so the classification can be unit-tested
/// without constructing a full `Checker` (Greptile PR #2706 4/5 review, P2:
/// the regression test must exercise the per-argument classification, not just
/// the `type_expr_mentions_pointer` helper).
fn classify_declared_param(
    is_by_ref: bool,
    param_type: Option<&crate::parser::ast::TypeExpr>,
) -> DeclaredArgPosition {
    if !is_by_ref {
        DeclaredArgPosition::ByValue
    } else if param_type.is_some_and(type_expr_mentions_pointer) {
        // `?ptr<T> &$p` takes POINTER storage, not boxed Mixed and not the local's
        // natural representation — classify it separately so the call site can
        // root-disqualify it without passed_by_ref marks (Greptile PR #2706 4/5
        // issue 1: pointer params must not mask sibling typed by-ref params).
        DeclaredArgPosition::Pointer
    } else if param_type.is_none_or(type_expr_expects_boxed_mixed_storage) {
        DeclaredArgPosition::Promotable
    } else {
        DeclaredArgPosition::ByRefRejectsNull
    }
}

/// Classifies the variadic tail position for the mixed-storage scan.
///
/// A non-variadic or by-value variadic tail is `ByValue`. A by-reference
/// variadic whose element type is or contains a `ptr<T>` member is `Pointer`.
/// A by-reference variadic whose element type expects boxed Mixed storage is
/// `Promotable`. Any other by-reference variadic is `ByRefRejectsNull`.
fn classify_declared_variadic(
    is_by_ref_variadic: bool,
    variadic_type: Option<&crate::parser::ast::TypeExpr>,
) -> DeclaredArgPosition {
    if !is_by_ref_variadic {
        DeclaredArgPosition::ByValue
    } else if variadic_type.is_some_and(type_expr_mentions_pointer) {
        DeclaredArgPosition::Pointer
    } else if variadic_type.is_none_or(type_expr_expects_boxed_mixed_storage) {
        DeclaredArgPosition::Promotable
    } else {
        DeclaredArgPosition::ByRefRejectsNull
    }
}

/// For a call to a declared function, returns per argument where the position sits: a
/// BY-REFERENCE parameter whose declared type admits `null` (`?array &$a`,
/// `mixed &...$rest`) is `Promotable`; one that rejects null (`int &$n`) is
/// `ByRefRejectsNull`; any by-value parameter (`?ptr<T> $p` included), spread argument
/// or extra argument is `ByValue`. An unknown named argument lands in the variadic
/// tail (php collects it there). `None` for an unknown callee or one without any
/// by-reference parameter, leaving the caller's generic handling.
fn declared_by_ref_null_promotion(
    checker: &Checker,
    name: &Name,
    args: &[Expr],
) -> Option<Vec<DeclaredArgPosition>> {
    let raw = name.as_str();
    let trimmed = raw.trim_start_matches('\\');
    let decl = checker
        .fn_decls
        .get(raw)
        .or_else(|| checker.fn_decls.get(trimmed))?;
    if !decl.variadic_by_ref && !decl.ref_params.iter().any(|by_ref| *by_ref) {
        return None;
    }
    // Promotable is reserved for types that genuinely use boxed Mixed storage (mixed,
    // null standalone). Nullable scalars (?int, ?string, ...) use inline tagged-scalar
    // storage and typed non-scalars use their own boxed representation — force-boxing
    // those to generic Mixed makes the callee misread the payload (Greptile PR #2706
    // issue 1: measured int(4519097048) where PHP prints int(1) on inner(?int &$n)).
    let param = |index: usize| {
        classify_declared_param(
            decl.ref_params.get(index).copied().unwrap_or(false),
            decl.param_types.get(index).and_then(|ty| ty.as_ref()),
        )
    };
    let variadic = || {
        classify_declared_variadic(
            decl.variadic.is_some() && decl.variadic_by_ref,
            decl.variadic_type.as_ref(),
        )
    };
    let mut positional = 0usize;
    Some(
        args.iter()
            .map(|arg| match &arg.kind {
                ExprKind::NamedArg { name, .. } => {
                    let name = name.trim_start_matches('$');
                    match decl.params.iter().position(|param| param.trim_start_matches('$') == name) {
                        Some(index) => param(index),
                        // An unknown name lands in the variadic tail (php collects it there).
                        None => variadic(),
                    }
                }
                ExprKind::Spread(_) => DeclaredArgPosition::ByValue,
                _ => {
                    let index = positional;
                    positional += 1;
                    if index < decl.params.len() {
                        param(index)
                    } else {
                        variadic()
                    }
                }
            })
            .collect(),
    )
}

/// Whether a declared parameter type expects boxed `Mixed` storage when the argument may
/// be null. Only `mixed` and standalone `null` use generic boxed Mixed storage; nullable
/// scalars (`?int`, `?string`, `?float`, `?bool`) use an inline tagged-scalar pair, and
/// typed non-scalars (`?array`, `?Class`) use their own boxed representation — none of
/// those can be force-boxed to generic Mixed without the callee misreading the payload
/// (measured int(4519097048) where PHP prints int(1) on `inner(?int &$n)` after a
/// conditional rebind force-boxed the caller's local — Greptile PR #2706 issue 1).
fn type_expr_expects_boxed_mixed_storage(ty: &crate::parser::ast::TypeExpr) -> bool {
    use crate::parser::ast::TypeExpr;
    match ty {
        TypeExpr::Named(name) => {
            let name = name.as_str().trim_start_matches('\\');
            name.eq_ignore_ascii_case("mixed") || name.eq_ignore_ascii_case("null")
        }
        TypeExpr::Union(members) => members.iter().all(type_expr_expects_boxed_mixed_storage),
        _ => false,
    }
}

/// Whether a declared parameter type is, or contains, a `ptr<T>` member.
fn type_expr_mentions_pointer(ty: &crate::parser::ast::TypeExpr) -> bool {
    use crate::parser::ast::TypeExpr;
    match ty {
        TypeExpr::Ptr(_) => true,
        TypeExpr::Nullable(inner) => type_expr_mentions_pointer(inner),
        TypeExpr::Union(members) => members.iter().any(type_expr_mentions_pointer),
        _ => false,
    }
}

/// Returns whether a called name is PHP's `eval`.
///
/// Answers exactly what the compiler's other `eval` recognisers answer
/// (`ir_lower::expr::closures::is_eval_call_name`, `ir_lower::program::eval_aot`), which match
/// through `php_symbol_key` — an ASCII lowercase, so a case-insensitive compare is the same test
/// without the `String` this walk would allocate at EVERY call node in the body.
fn is_eval_call(name: &str) -> bool {
    name.trim_start_matches('\\').eq_ignore_ascii_case("eval")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The storage scan must not classify strict-PHP userland is_real as a float guard.
    #[test]
    fn strict_user_is_real_is_not_a_storage_type_guard() {
        let condition = Expr::new(ExprKind::FunctionCall {
            name: Name::unqualified("is_real"),
            args: vec![Expr::new(ExprKind::Variable("value".into()), crate::span::Span::dummy())],
        }, crate::span::Span::dummy());
        assert!(matches!(type_guard_subject(&condition), Some(("value", PhpType::Float))));
        {
            let _guard = crate::strict_php::scoped_enable();
            assert!(type_guard_subject(&condition).is_none());
        }
        assert!(type_guard_subject(&condition).is_some());
    }

    /// `type_expr_mentions_pointer` must detect `ptr<T>` at any nesting level.
    #[test]
    fn pointer_type_detection_covers_all_nesting_levels() {
        use crate::parser::ast::TypeExpr;

        assert!(type_expr_mentions_pointer(&TypeExpr::Ptr(None)));
        assert!(type_expr_mentions_pointer(&TypeExpr::Ptr(Some(Name::unqualified("T")))));
        assert!(type_expr_mentions_pointer(&TypeExpr::Nullable(
            Box::new(TypeExpr::Ptr(None)),
        )));
        assert!(type_expr_mentions_pointer(&TypeExpr::Union(vec![
            TypeExpr::Int,
            TypeExpr::Ptr(None),
        ])));
        assert!(!type_expr_mentions_pointer(&TypeExpr::Int));
        assert!(!type_expr_mentions_pointer(&TypeExpr::Nullable(
            Box::new(TypeExpr::Int),
        )));
        assert!(!type_expr_mentions_pointer(&TypeExpr::Union(vec![
            TypeExpr::Int,
            TypeExpr::Str,
        ])));
    }

    /// Regression test for Greptile PR #2706 4/5 issue 1 (P1): the old
    /// `callee_binds_pointer_by_ref` branch blanket-disqualified every argument
    /// of a call that has any by-ref pointer parameter, skipping the per-argument
    /// classification. Sibling typed by-ref params (`int &$n`) never received
    /// their `passed_by_ref` marks, so a conditional rebind could force-box the
    /// caller's local and the callee would read the box pointer as the payload.
    ///
    /// The fix classifies pointer by-ref params as `DeclaredArgPosition::Pointer`
    /// within `declared_by_ref_null_promotion`, so each argument gets its own
    /// classification. This test verifies that a function with BOTH a pointer
    /// by-ref param AND a regular typed by-ref param classifies each position
    /// correctly — the pointer param gets `Pointer` (no marks) and the typed
    /// by-ref param gets `ByRefRejectsNull` (full marks). With the old whole-call
    /// branch, both would have been blanket-disqualified without marks.
    #[test]
    fn pointer_byref_does_not_mask_sibling_typed_byref_classification() {
        use crate::parser::ast::TypeExpr;

        // Simulate: function probe(?ptr<V> &$p, int &$n, mixed $v)
        // param 0: ?ptr<V> &$p  — by-ref pointer  -> Pointer
        // param 1: int &$n      — by-ref typed    -> ByRefRejectsNull
        // param 2: mixed $v     — by-value         -> ByValue

        let ptr_ty = TypeExpr::Nullable(Box::new(TypeExpr::Ptr(None)));
        let int_ty = TypeExpr::Int;
        let mixed_ty = TypeExpr::Named(Name::unqualified("mixed"));

        // Pointer by-ref param must classify as Pointer (not ByRefRejectsNull).
        assert!(matches!(
            classify_declared_param(true, Some(&ptr_ty)),
            DeclaredArgPosition::Pointer
        ));

        // Sibling typed by-ref param must classify as ByRefRejectsNull.
        // This is the critical assertion: with the old callee_binds_pointer_by_ref
        // branch, this param would have been blanket-disqualified without marks.
        assert!(matches!(
            classify_declared_param(true, Some(&int_ty)),
            DeclaredArgPosition::ByRefRejectsNull
        ));

        // By-value param must classify as ByValue.
        assert!(matches!(
            classify_declared_param(false, Some(&mixed_ty)),
            DeclaredArgPosition::ByValue
        ));

        // Nullable scalar by-ref (?int &$n) must be ByRefRejectsNull, not Promotable.
        let nullable_int = TypeExpr::Nullable(Box::new(TypeExpr::Int));
        assert!(matches!(
            classify_declared_param(true, Some(&nullable_int)),
            DeclaredArgPosition::ByRefRejectsNull
        ));

        // mixed by-ref (&...$rest with mixed) must be Promotable.
        assert!(matches!(
            classify_declared_param(true, Some(&mixed_ty)),
            DeclaredArgPosition::Promotable
        ));

        // Untyped by-ref param (no type declaration) must be Promotable.
        assert!(matches!(
            classify_declared_param(true, None),
            DeclaredArgPosition::Promotable
        ));

        // Variadic: by-ref variadic with pointer element type -> Pointer.
        assert!(matches!(
            classify_declared_variadic(true, Some(&ptr_ty)),
            DeclaredArgPosition::Pointer
        ));

        // Variadic: by-ref variadic with int element type -> ByRefRejectsNull.
        assert!(matches!(
            classify_declared_variadic(true, Some(&int_ty)),
            DeclaredArgPosition::ByRefRejectsNull
        ));

        // Variadic: non-by-ref variadic -> ByValue.
        assert!(matches!(
            classify_declared_variadic(false, Some(&int_ty)),
            DeclaredArgPosition::ByValue
        ));
    }
}
