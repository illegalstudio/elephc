//! Purpose: follow manually published opaque handles through MIR.
//! Called from: the post-type-checking compiler callback.
//! Key details: normal call edges acquire results, cleanup edges do not.

use rustc_hir::def_id::DefId;
use rustc_middle::{mir::*, ty::TyCtxt};
use rustc_span::Span;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
enum Origin {
    Argument(usize),
    Fresh(BasicBlock),
}

#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct State {
    bindings: BTreeMap<Local, Origin>,
    live: BTreeSet<Origin>,
    retired: BTreeSet<Origin>,
}

#[derive(Default, Clone, PartialEq, Eq)]
struct Effect {
    fresh: bool,
    forwards: Option<usize>,
    consumes: BTreeSet<usize>,
}

/// Resolve external contracts by crate and definition, never by call-site tokens.
fn contract(tcx: TyCtxt<'_>, id: DefId) -> Option<Effect> {
    let origin = tcx.crate_name(id.krate);
    let item = tcx.opt_item_name(id)?;
    if !matches!(
        item.as_str(),
        "publish_new" | "publish_registered" | "publish" | "reclaim" | "new" | "into_raw" | "from_raw"
    ) {
        return None;
    }
    let path = tcx.def_path_str(id);
    let fresh = match origin.as_str() {
        "alloc" if path.contains("boxed::") && matches!(item.as_str(), "into_raw" | "from_raw") => {
            item.as_str() == "into_raw"
        }
        "elephc_memoir"
            if path.contains("runtime_opaque_owner::")
                && matches!(
                    item.as_str(),
                    "publish_new" | "publish_registered" | "publish" | "reclaim"
                ) =>
        {
            item.as_str() != "reclaim"
        }
        "elephc_memoir" if path.ends_with("ForeignOpaqueOwner::<T>::new") => false,
        _ => return None,
    };
    Some(Effect {
        fresh,
        consumes: if fresh { BTreeSet::new() } else { [0].into() },
        ..Default::default()
    })
}

/// Follow copies, casts, direct calls and explicit unwind successors.
fn analyze(tcx: TyCtxt<'_>, id: DefId, effects: &HashMap<DefId, Effect>, report: bool) -> Effect {
    let body = tcx.optimized_mir(id);
    let mut initial = State::default();
    for (i, arg) in body.args_iter().enumerate() {
        if body.local_decls[arg].ty.is_raw_ptr() {
            initial.bindings.insert(arg, Origin::Argument(i));
        }
    }
    let mut exits: Option<Effect> = None;
    let mut visited = HashSet::new();
    let mut pending = vec![(START_BLOCK, initial)];
    let mut diagnosed = HashSet::new();
    let mut error = |span: Span, reason: &str| {
        if report && diagnosed.insert((span, reason.to_owned())) {
            tcx.dcx()
                .span_err(span.source_callsite(), format!("[memoir-mir] {reason}"));
        }
    };
    while let Some((bb, mut state)) = pending.pop() {
        if !visited.insert((bb, state.clone())) {
            continue;
        }
        if visited.len() > 16384 {
            error(body.span, "owner path budget exceeded");
            break;
        }
        let data = &body.basic_blocks[bb];
        for stmt in &data.statements {
            if let StatementKind::Assign(pair) = &stmt.kind {
                let (dest, rv) = &**pair;
                let src = match rv {
                    Rvalue::Use(op, ..) | Rvalue::Cast(_, op, _) => op.place(),
                    Rvalue::CopyForDeref(p) | Rvalue::Ref(_, _, p) | Rvalue::RawPtr(_, p) => Some(*p),
                    _ => None,
                };
                for p in [src, Some(*dest)].into_iter().flatten() {
                    if p.is_indirect()
                        && state
                            .bindings
                            .get(&p.local)
                            .is_some_and(|o| state.retired.contains(o))
                    {
                        error(stmt.source_info.span, "use after release");
                    }
                }
                if let Some(local) = dest.as_local() {
                    let value = src
                        .and_then(|p| p.as_local())
                        .and_then(|l| state.bindings.get(&l).copied());
                    state.bindings.remove(&local);
                    if let Some(v) = value {
                        state.bindings.insert(local, v);
                    }
                }
            }
        }
        let term = data.terminator();
        let span = term.source_info.span;
        match &term.kind {
            TerminatorKind::Return | TerminatorKind::UnwindResume => {
                let returning = matches!(term.kind, TerminatorKind::Return);
                let result = if returning {
                    state.bindings.get(&RETURN_PLACE).copied()
                } else {
                    None
                };
                if let Some(origin) = result {
                    if state.retired.contains(&origin) {
                        error(span, "return after release");
                    }
                    state.live.remove(&origin);
                }
                if !state.live.is_empty() {
                    error(span, "unreleased manual owner");
                }
                if returning {
                    let out = Effect {
                        fresh: matches!(result, Some(Origin::Fresh(_))),
                        forwards: match result {
                            Some(Origin::Argument(i)) => Some(i),
                            _ => None,
                        },
                        consumes: state
                            .retired
                            .iter()
                            .filter_map(|o| match o {
                                Origin::Argument(i) => Some(*i),
                                _ => None,
                            })
                            .collect(),
                    };
                    if let Some(old) = &mut exits {
                        old.fresh |= out.fresh;
                        if old.forwards != out.forwards {
                            old.forwards = None
                        }
                        old.consumes.retain(|i| out.consumes.contains(i));
                    } else {
                        exits = Some(out)
                    }
                }
            }
            TerminatorKind::Call {
                func,
                args,
                destination,
                target,
                ..
            } => {
                let callee = func.const_fn_def().map(|(def, _)| def);
                let effect = callee.and_then(|def| effects.get(&def));
                let actual = |i: usize| {
                    args.get(i)?
                        .node
                        .place()?
                        .as_local()
                        .and_then(|l| state.bindings.get(&l).copied())
                };
                let result = effect.and_then(|e| e.forwards).and_then(actual);
                if let Some(e) = effect {
                    for &i in &e.consumes {
                        if let Some(o) = actual(i) {
                            if !state.retired.insert(o) {
                                error(span, "double release");
                            }
                            state.live.remove(&o);
                        }
                    }
                }
                for next in term.successors() {
                    let mut out = state.clone();
                    if Some(next) == *target {
                        if let Some(local) = destination.as_local() {
                            out.bindings.remove(&local);
                            if let Some(o) = result {
                                out.bindings.insert(local, o);
                            }
                            if effect.is_some_and(|e| e.fresh) {
                                // Deferred teardown restores an existing ABI lease to its original address.
                                let restore = tcx
                                    .def_path_str(id)
                                    .ends_with("ffi::context::finish_eval_context")
                                    && callee.is_some_and(|d| {
                                        tcx.def_path_str(d).ends_with("runtime_opaque_owner::publish")
                                    })
                                    && state.retired.contains(&Origin::Argument(0));
                                if !restore {
                                    let o = Origin::Fresh(bb);
                                    if !out.live.insert(o) {
                                        error(span, "overwritten manual owner");
                                    }
                                    out.retired.remove(&o);
                                    out.bindings.insert(local, o);
                                }
                            }
                        } else if effect.is_some_and(|e| e.fresh) {
                            error(span, "unmodelled owner destination");
                        }
                    }
                    pending.push((next, out));
                }
                continue;
            }
            _ => (),
        }
        for next in term.successors() {
            pending.push((next, state.clone()));
        }
    }
    exits.unwrap_or_default()
}

/// Recompute callers when their local callee acquires an ownership effect.
pub fn audit(tcx: TyCtxt<'_>, graph: HashMap<DefId, Vec<DefId>>) -> usize {
    let mut callers: HashMap<DefId, HashSet<DefId>> = HashMap::new();
    let mut effects = HashMap::new();
    let mut pending = vec![];
    let mut seen_contracts = HashSet::new();
    let mut checked = HashSet::new();
    for (&id, edges) in &graph {
        // Seed pure pointer-forwarding helpers even when they never call a primitive.
        if matches!(
            tcx.def_kind(id),
            rustc_hir::def::DefKind::Fn | rustc_hir::def::DefKind::AssocFn
        ) {
            let sig = tcx.fn_sig(id).instantiate_identity().skip_binder();
            if sig.output().is_raw_ptr() && sig.inputs().iter().any(|ty| ty.is_raw_ptr()) {
                pending.push(id);
            }
        }
        for &edge in edges {
            callers.entry(edge).or_default().insert(id);
            if seen_contracts.insert(edge)
                && let Some(e) = contract(tcx, edge)
            {
                effects.insert(edge, e);
            }
            if effects.contains_key(&edge) {
                pending.push(id);
            }
        }
    }
    pending.sort_by_key(|id| id.index.as_u32());
    pending.dedup();
    let mut rounds = HashMap::new();
    while let Some(id) = pending.pop() {
        let n = rounds.entry(id).or_insert(0);
        *n += 1;
        if *n > graph.len() + 1 {
            tcx.dcx()
                .span_err(tcx.def_span(id), "[memoir-mir] nonconvergent call graph");
            break;
        }
        checked.insert(id);
        let summary = analyze(tcx, id, &effects, false);
        if contract(tcx, id).is_none() && effects.get(&id).cloned().unwrap_or_default() != summary {
            effects.insert(id, summary);
            if let Some(parents) = callers.get(&id) {
                pending.extend(parents);
            }
        }
    }
    for &id in &checked {
        analyze(tcx, id, &effects, true);
    }
    checked.len()
}
