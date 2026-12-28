//! Purpose: follow manually published opaque handles through MIR.
//! Called from: the post-type-checking compiler callback.
//! Key details: normal call edges acquire results, cleanup edges do not.

use rustc_hir::def_id::DefId;
use rustc_middle::{mir::*, ty::TyCtxt};
use rustc_span::Span;
mod bounds;
mod coverage;
mod heap;
mod places;
pub(crate) mod protocols;
mod transfers;
use coverage::Coverage;
use places::{Fact, Slot};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
enum Origin {
    Argument(usize),
    Capture(usize),
    Fresh(BasicBlock),
}

#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct State {
    bindings: BTreeMap<Slot, Fact>,
    less: BTreeSet<(usize, usize)>,
    symbolic_sizes: BTreeMap<Origin, (usize, i128)>,
    extents: BTreeMap<Origin, (i128, i128)>,
    families: BTreeMap<Origin, &'static str>,
    nulls: BTreeSet<Origin>,
    live: BTreeSet<Origin>,
    retired: BTreeSet<Origin>,
}

#[derive(Default, Clone, PartialEq, Eq)]
struct Effect {
    family: Option<&'static str>,
    extent: Option<(i128, i128)>,
    fresh: bool,
    forwards: Option<usize>,
    consumes: BTreeSet<usize>,
    captures: BTreeSet<usize>,
    borrows: BTreeSet<usize>,
    unwind_before_release: BTreeSet<usize>,
}

/// Resolve external contracts by crate and definition, never by call-site tokens.
fn contract(tcx: TyCtxt<'_>, id: DefId) -> Option<Effect> {
    let origin = tcx.crate_name(id.krate);
    let item = tcx.opt_item_name(id)?;
    if let Some(effect) = protocols::resolve(tcx, id) {
        return Some(effect);
    }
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
        "elephc_memoir"
            if path.contains("runtime_foreign_owner::ForeignOpaqueOwner")
                && matches!(item.as_str(), "new" | "into_raw") =>
        {
            item.as_str() == "into_raw"
        }
        _ => return None,
    };
    Some(Effect {
        family: (origin.as_str() == "alloc").then_some("box"),
        fresh,
        consumes: if fresh { BTreeSet::new() } else { [0].into() },
        ..Default::default()
    })
}

/// Follow copies, casts, direct calls and explicit unwind successors.
fn analyze(
    tcx: TyCtxt<'_>,
    id: DefId,
    effects: &HashMap<DefId, Effect>,
    mut coverage: Option<&mut Coverage>,
) -> Effect {
    let body = tcx.optimized_mir(id);
    let mut initial = State::default();
    for (i, arg) in body.args_iter().enumerate() {
        if body.local_decls[arg].ty.is_integral() {
            initial.bindings.insert(Slot(arg, vec![]), Fact::Symbol(i, None));
        }
        if body.local_decls[arg].ty.is_raw_ptr() {
            initial
                .bindings
                .insert(Slot(arg, vec![]), Fact::Owner(Origin::Argument(i)));
        }
    }
    if matches!(tcx.def_kind(id), rustc_hir::def::DefKind::Closure) {
        let local = Local::from_usize(1);
        let ty = body.local_decls[local].ty;
        if let rustc_middle::ty::Closure(_, args) = ty.peel_refs().kind() {
            for (i, capture) in args.as_closure().upvar_tys().iter().enumerate() {
                if !capture.peel_refs().is_raw_ptr() {
                    continue;
                }
                let mut key = Slot(local, vec![]);
                if ty.is_ref() {
                    key = key.field(usize::MAX);
                }
                key = key.field(i);
                if capture.is_ref() {
                    let pointee = key.field(usize::MAX);
                    initial.bindings.insert(key, Fact::Address(pointee.clone()));
                    key = pointee;
                }
                initial.bindings.insert(key, Fact::Owner(Origin::Capture(i)));
            }
        }
    }
    let mut unwind_before_release = BTreeSet::new();
    let mut exits: Option<Effect> = None;
    let mut visited = HashSet::new();
    let mut pending = vec![(START_BLOCK, initial)];
    let mut diagnosed = HashSet::new();
    let report = coverage.is_some();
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
            if let StatementKind::StorageDead(local) = stmt.kind {
                state.clear(&Slot(local, vec![]));
            }
            if let StatementKind::Assign(pair) = &stmt.kind {
                if let Err(reason) = state
                    .check_access(tcx, id, body, pair.0, &pair.1)
                    .and_then(|_| state.assign(tcx, body, pair.0, &pair.1))
                {
                    if matches!(
                        reason,
                        "use after release" | "null dereference" | "out of bounds" | "misaligned pointer"
                    ) {
                        error(stmt.source_info.span, reason);
                    } else if !state.live.is_empty()
                        && let Some(c) = coverage.as_deref_mut()
                    {
                        c.gap(tcx, id, stmt.source_info.span, reason);
                    }
                }
            }
        }
        let term = data.terminator();
        let span = term.source_info.span;
        // An exceptional exit can bypass a release guaranteed on all normal returns.
        let outstanding = |state: &State, acc: &mut BTreeSet<usize>| {
            for i in 0..body.arg_count {
                if !state.retired.contains(&Origin::Argument(i)) {
                    acc.insert(i);
                }
            }
        };
        if matches!(term.kind, TerminatorKind::UnwindResume)
            || (!matches!(term.kind, TerminatorKind::Call { .. })
                && matches!(term.unwind(), Some(UnwindAction::Continue)))
        {
            outstanding(&state, &mut unwind_before_release);
        }
        match &term.kind {
            TerminatorKind::SwitchInt { discr, targets } => {
                if let Some(&Fact::Less(i, n, inverted)) = discr
                    .place()
                    .and_then(|p| state.slot(p).ok())
                    .and_then(|k| state.bindings.get(&k))
                {
                    let mut yes = state.clone();
                    yes.less.insert((i, n));
                    pending.push((targets.target_for_value((!inverted) as u128), yes));
                    pending.push((targets.target_for_value(inverted as u128), state));
                    continue;
                }
                if let Some(Fact::NullTest(o)) = discr
                    .place()
                    .and_then(|p| state.slot(p).ok())
                    .and_then(|k| state.bindings.get(&k))
                {
                    let mut null = state.clone();
                    null.live.remove(o);
                    null.nulls.insert(*o);
                    pending.push((targets.target_for_value(1), null));
                    pending.push((targets.target_for_value(0), state));
                    continue;
                }
                if let Some(key) = discr.place().and_then(|p| state.slot(p).ok())
                    && let Some(Fact::Number(n)) = state.bindings.get(&key)
                {
                    pending.push((targets.target_for_value(*n), state));
                    continue;
                }
            }
            TerminatorKind::Return | TerminatorKind::UnwindResume => {
                let returning = matches!(term.kind, TerminatorKind::Return);
                let result = if returning {
                    state.owner(&Slot(RETURN_PLACE, vec![]))
                } else {
                    None
                };
                if let Some(origin) = result {
                    if state.families.get(&origin) == Some(&"curl") {
                        error(span, "borrowed output escapes");
                    }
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
                        family: result
                            .and_then(|o| state.families.get(&o).copied())
                            .or_else(|| state.families.get(&Origin::Argument(0)).copied()),
                        extent: result.and_then(|o| state.extents.get(&o).copied()),
                        fresh: matches!(result, Some(Origin::Fresh(_))),
                        forwards: match result {
                            Some(Origin::Argument(i)) => Some(i),
                            _ => None,
                        },
                        borrows: BTreeSet::new(),
                        unwind_before_release: BTreeSet::new(),
                        captures: state
                            .retired
                            .iter()
                            .filter_map(|o| {
                                if let Origin::Capture(i) = o {
                                    Some(*i)
                                } else {
                                    None
                                }
                            })
                            .collect(),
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
                        if old.extent != out.extent {
                            old.extent = None
                        }
                        if old.family != out.family {
                            old.family = None
                        }
                        if old.forwards != out.forwards {
                            old.forwards = None
                        }
                        old.captures.retain(|i| out.captures.contains(i));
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
                let indirect = func.place().and_then(|p| state.slot(p).ok()).and_then(|k| {
                    match state.bindings.get(&k) {
                        Some(Fact::Function(f)) => Some(*f),
                        _ => None,
                    }
                });
                let mut callee = func.const_fn_def().map(|(def, _)| def).or(indirect);
                let keys: Vec<_> = args
                    .iter()
                    .map(|arg| {
                        arg.node.place().and_then(|p| match state.slot(p) {
                            Ok(k) => Some(k),
                            Err(reason) => {
                                if matches!(
                                    reason,
                                    "use after release"
                                        | "null dereference"
                                        | "out of bounds"
                                        | "misaligned pointer"
                                ) {
                                    error(span, reason);
                                }
                                None
                            }
                        })
                    })
                    .collect();
                let mut closure = false;
                if let Some((def, types)) = func.const_fn_def()
                    && tcx.trait_of_assoc(def).is_some()
                {
                    let types = if let Some(Fact::Concrete(receiver)) =
                        keys.first().and_then(|k| state.bindings.get(k.as_ref()?))
                        && let Some(rustc_middle::ty::GenericArgKind::Type(ty)) =
                            types.first().map(|a| a.kind())
                        && ty.is_trait()
                    {
                        tcx.mk_args_from_iter(
                            std::iter::once(
                                rustc_middle::ty::Ty::new_adt(tcx, tcx.adt_def(*receiver), tcx.mk_args(&[]))
                                    .into(),
                            )
                            .chain(types.iter().skip(1)),
                        )
                    } else {
                        types
                    };
                    if let Some(rustc_middle::ty::GenericArgKind::Type(ty)) = types.first().map(|a| a.kind())
                        && let rustc_middle::ty::Closure(f, ..) = ty.kind()
                    {
                        callee = Some(*f);
                        closure = true;
                    } else if let Ok(Some(instance)) = rustc_middle::ty::Instance::try_resolve(
                        tcx,
                        rustc_middle::ty::TypingEnv::post_analysis(tcx, id),
                        def,
                        types,
                    ) {
                        callee = Some(instance.def_id());
                    }
                }
                if let Some(def) = callee
                    && let Some(normal) = target
                    && (!state.live.is_empty()
                        || !state.retired.is_empty()
                        || keys.iter().flatten().any(|k| state.carries(k))
                        || tcx
                            .opt_item_name(def)
                            .is_some_and(|s| s.as_str() == "with_capacity"))
                {
                    let numbers = args
                        .iter()
                        .zip(&keys)
                        .map(|(arg, key)| match &arg.node {
                            Operand::Constant(c) => c.const_.try_to_scalar_int().map(|n| n.to_bits(n.size())),
                            _ => match state.bindings.get(key.as_ref()?) {
                                Some(Fact::Number(n)) => Some(*n),
                                _ => None,
                            },
                        })
                        .collect::<Vec<_>>();
                    let mut out = state.clone();
                    let stride = if let Some(arg) = args.first()
                        && let rustc_middle::ty::RawPtr(ty, _) = arg.node.ty(&body.local_decls, tcx).kind()
                    {
                        let env = rustc_middle::ty::TypingEnv::post_analysis(tcx, id);
                        tcx.layout_of(env.as_query_input(*ty))
                            .ok()
                            .map(|layout| layout.size.bytes() as i128)
                    } else {
                        None
                    };
                    let full_range = args.get(1).is_some_and(|arg| {
                        let ty = arg.node.ty(&body.local_decls, tcx);
                        ty.ty_adt_def().is_some_and(|adt| {
                            tcx.crate_name(adt.did().krate).as_str() == "core"
                                && tcx.item_name(adt.did()).as_str() == "RangeFull"
                        })
                    });
                    // Fork all feasible masked indices. A failing alternative still blocks the gate.
                    let mut numbers = numbers;
                    if matches!(
                        tcx.opt_item_name(def).map(|s| s.to_string()).as_deref(),
                        Some("remove" | "swap_remove")
                    ) && (tcx.def_path_str(def).contains("::vec::Vec")
                        || tcx.def_path_str(def).contains("::VecDeque"))
                        && let Some(Fact::Symbol(_, Some(max))) =
                            keys.get(1).and_then(|k| state.bindings.get(k.as_ref()?))
                        && *max <= 15
                    {
                        for n in 1..=*max {
                            if n & !max != 0 {
                                continue;
                            }
                            numbers[1] = Some(n);
                            let mut branch = state.clone();
                            match branch.transfer(tcx, def, &keys, &numbers, *destination, stride, full_range)
                            {
                                Ok(Some(false)) => pending.push((*normal, branch)),
                                _ => {
                                    if let Some(c) = coverage.as_deref_mut() {
                                        c.gap(tcx, id, span, "unproven index alternative")
                                    }
                                }
                            }
                        }
                        numbers[1] = Some(0);
                    }
                    match out.transfer(tcx, def, &keys, &numbers, *destination, stride, full_range) {
                        Ok(Some(may_unwind)) => {
                            if let Some(c) = coverage.as_deref_mut() {
                                c.record(id, span);
                            }
                            pending.push((*normal, out));
                            if may_unwind {
                                if !state.live.is_empty()
                                    && matches!(term.unwind(), Some(UnwindAction::Continue))
                                    && let Some(c) = coverage.as_deref_mut()
                                {
                                    c.gap(tcx, id, span, "live owner across collection unwind");
                                }
                                for next in term.successors().filter(|n| n != normal) {
                                    pending.push((next, state.clone()));
                                }
                            }
                            continue;
                        }
                        Err(reason @ ("use after release" | "expired output borrow")) => error(span, reason),
                        Err(reason) => {
                            if let Some(c) = coverage.as_deref_mut() {
                                c.gap(tcx, id, span, reason);
                            }
                        }
                        Ok(None) => {}
                    }
                }
                let effect = callee.and_then(|def| effects.get(&def));
                let actual = |i: usize| {
                    if closure && i > 0 {
                        return state.owner(&keys.get(1)?.as_ref()?.field(i - 1));
                    }
                    state.owner(keys.get(i)?.as_ref()?)
                };
                if let Some(c) = coverage.as_deref_mut() {
                    if let Some(def) = callee
                        && effect.is_some()
                    {
                        c.record(id, span);
                        c.native(id, span, def);
                        if tcx
                            .def_path_str(def)
                            .contains("runtime_foreign_owner::ForeignOpaqueOwner")
                            && tcx.item_name(def).as_str() == "new"
                        {
                            let callback = keys
                                .get(1)
                                .and_then(|k| match state.bindings.get(k.as_ref()?) {
                                    Some(Fact::Function(f)) => Some(*f),
                                    _ => None,
                                })
                                .or_else(|| args.get(1)?.node.const_fn_def().map(|(f, _)| f));
                            if let Some(callback) = callback {
                                c.native(id, span, callback);
                                if let Some(o) = actual(0)
                                    && let Some(&family) = state.families.get(&o)
                                    && protocols::resolve(tcx, callback).and_then(|e| e.family)
                                        != Some(family)
                                {
                                    error(span, "foreign callback family mismatch");
                                }
                            }
                        }
                    } else if keys.iter().flatten().any(|k| state.carries(k)) && !state.live.is_empty() {
                        let reason = callee
                            .map(|d| format!("uncontracted call {}", tcx.def_path_str(d)))
                            .unwrap_or_else(|| "unresolved callback".to_owned());
                        c.gap(tcx, id, span, &reason);
                    }
                }
                for k in keys.iter().flatten() {
                    if let Some(Fact::Owner(o) | Fact::Interior(o, _)) = state.bindings.get(k)
                        && state.families.get(o) == Some(&"curl")
                    {
                        if state.retired.contains(o) {
                            error(span, "expired output borrow");
                        }
                        if callee.is_some_and(|d| {
                            tcx.def_path_str(d) == "elephc_memoir::runtime_bytes::copy_borrowed"
                        }) {
                            if !matches!(state.bindings.get(k), Some(Fact::Owner(_)))
                                || keys.get(1).and_then(|k| state.bindings.get(k.as_ref()?))
                                    != Some(&Fact::BorrowLength(*o))
                            {
                                error(span, "borrowed output length mismatch");
                            }
                            if let Some(c) = coverage.as_deref_mut() {
                                c.record(id, span)
                            }
                        } else {
                            error(span, "invalid borrowed output use");
                        }
                    }
                }
                let result = effect.and_then(|e| e.forwards).and_then(actual);
                let bypassed = effect
                    .into_iter()
                    .flat_map(|e| e.unwind_before_release.iter())
                    .filter_map(|&i| actual(i))
                    .filter(|o| !state.retired.contains(o))
                    .collect::<Vec<_>>();
                if let Some(e) = effect {
                    let mut family_updates = vec![];
                    for &i in e.consumes.iter().chain(&e.borrows) {
                        if let Some(o) = actual(i)
                            && let Some(f) = e.family
                        {
                            if state.families.get(&o).is_some_and(|old| *old != f) {
                                error(span, "allocator family mismatch");
                            }
                            family_updates.push((o, f));
                        }
                    }
                    for &i in &e.consumes {
                        if let Some(Some(k)) = keys.get(i)
                            && matches!(state.bindings.get(k), Some(Fact::Interior(..)))
                        {
                            error(span, "release through non-base or unknown offset");
                        }
                    }
                    for &i in &e.borrows {
                        if actual(i).is_some_and(|o| state.retired.contains(&o)) {
                            error(span, "borrow after release");
                        }
                    }
                    let captured = |i: usize| {
                        let mut key = keys.first()?.as_ref()?;
                        if let Some(Fact::Address(addr)) = state.bindings.get(key) {
                            key = addr;
                        }
                        let field = key.field(i);
                        if let Some(Fact::Address(addr)) = state.bindings.get(&field) {
                            state.owner(addr)
                        } else {
                            state.owner(&field)
                        }
                    };
                    let releases = e
                        .consumes
                        .iter()
                        .map(|&i| actual(i))
                        .chain(e.captures.iter().map(|&i| captured(i)))
                        .collect::<Vec<_>>();
                    state.families.extend(family_updates);
                    for retired in releases {
                        if let Some(o) = retired {
                            if state.nulls.contains(&o) {
                                continue;
                            }
                            if !state.retired.insert(o) {
                                error(span, "double release");
                            }
                            state.live.remove(&o);
                        }
                    }
                }
                let mut exceptional = state.clone();
                for origin in bypassed {
                    exceptional.retired.remove(&origin);
                    if matches!(origin, Origin::Fresh(_)) {
                        exceptional.live.insert(origin);
                    }
                }
                if matches!(term.unwind(), Some(UnwindAction::Continue))
                    && (!exceptional.live.is_empty() || body.arg_count > 0)
                    && !callee.is_some_and(|d| {
                        d.is_local()
                            && tcx.is_mir_available(d)
                            && tcx.optimized_mir(d).basic_blocks.iter().all(|block| {
                                !matches!(block.terminator().unwind(), Some(UnwindAction::Continue))
                                    && !matches!(block.terminator().kind, TerminatorKind::UnwindResume)
                            })
                    })
                {
                    outstanding(&exceptional, &mut unwind_before_release);
                    if !exceptional.live.is_empty() && target.is_none() {
                        error(span, "unreleased manual owner on unwind");
                    } else if !exceptional.live.is_empty()
                        && let Some(c) = coverage.as_deref_mut()
                    {
                        c.gap(tcx, id, span, "live owner across implicit unwind");
                    }
                }
                for next in term.successors() {
                    let mut out = if Some(next) == *target {
                        state.clone()
                    } else {
                        exceptional.clone()
                    };
                    if Some(next) == *target {
                        // Any further bridge operation can overwrite the borrowed buffer.
                        if callee.is_some_and(|d| tcx.def_path_str(d).starts_with("curl_ffi::elephc_curl_")) {
                            for (&o, &family) in &out.families {
                                if family == "curl" {
                                    out.retired.insert(o);
                                }
                            }
                        }
                        if effect.is_some_and(|e| e.family == Some("curl")) {
                            if let Some(Fact::Address(addr)) =
                                keys.get(1).and_then(|k| state.bindings.get(k.as_ref()?))
                            {
                                let o = Origin::Fresh(bb);
                                out.retired.remove(&o);
                                out.nulls.remove(&o);
                                out.families.insert(o, "curl");
                                out.bindings.insert(addr.clone(), Fact::Owner(o));
                                if let Some(Fact::Address(length)) =
                                    keys.get(2).and_then(|k| state.bindings.get(k.as_ref()?))
                                {
                                    out.bindings.insert(length.clone(), Fact::BorrowLength(o));
                                } else if let Some(c) = coverage.as_deref_mut() {
                                    c.gap(tcx, id, span, "unresolved borrowed length slot")
                                }
                            } else if let Some(c) = coverage.as_deref_mut() {
                                c.gap(tcx, id, span, "unresolved borrowed output slot")
                            }
                        }
                        if let Ok(local) = out.slot(*destination) {
                            out.clear(&local);
                            if let Some(o) = result {
                                out.bindings.insert(local.clone(), Fact::Owner(o));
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
                                    out.nulls.remove(&o);
                                    out.extents.remove(&o);
                                    out.symbolic_sizes.remove(&o);
                                    if let Some(e) = effect {
                                        if let Some(extent) = e.extent {
                                            out.extents.insert(o, extent);
                                        } else if e.family == Some("box")
                                            && callee
                                                .is_some_and(|d| tcx.crate_name(d.krate).as_str() == "alloc")
                                            && let rustc_middle::ty::RawPtr(ty, _) =
                                                destination.ty(&body.local_decls, tcx).ty.kind()
                                            && let Some(extent) = bounds::layout(tcx, id, *ty)
                                        {
                                            out.extents.insert(o, extent);
                                        } else if e.family == Some("libc") && args.len() == 2 {
                                            let mut factors = args.iter().map(|arg| match &arg.node {
                                                Operand::Constant(c) => c
                                                    .const_
                                                    .try_to_scalar_int()
                                                    .and_then(|n| i128::try_from(n.to_bits(n.size())).ok()),
                                                _ => None,
                                            });
                                            if let (Some(Some(a)), Some(Some(b))) =
                                                (factors.next(), factors.next())
                                                && let Some(n) = a.checked_mul(b)
                                            {
                                                out.extents.insert(o, (n, 1));
                                            } else {
                                                for i in 0..2 {
                                                    if let Some(Fact::Symbol(symbol, _)) =
                                                        keys[i].as_ref().and_then(|k| state.bindings.get(k))
                                                        && let Operand::Constant(c) = &args[1 - i].node
                                                        && let Some(n) =
                                                            c.const_.try_to_scalar_int().and_then(|n| {
                                                                i128::try_from(n.to_bits(n.size())).ok()
                                                            })
                                                    {
                                                        out.symbolic_sizes.insert(o, (*symbol, n));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(f) = effect.and_then(|e| e.family) {
                                        out.families.insert(o, f);
                                    }
                                    out.bindings.insert(local.clone(), Fact::Owner(o));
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
        if matches!(term.kind, TerminatorKind::Drop { .. })
            && matches!(term.unwind(), Some(UnwindAction::Continue))
            && !state.live.is_empty()
            && let Some(c) = coverage.as_deref_mut()
        {
            c.gap(tcx, id, span, "live owner across destructor unwind");
        }
        for next in term.successors() {
            pending.push((next, state.clone()));
        }
    }
    if let Some(c) = coverage {
        for (span, _) in diagnosed {
            c.fail(id, span);
        }
    }
    let mut effect = exits.unwrap_or_default();
    effect.unwind_before_release = unwind_before_release
        .intersection(&effect.consumes)
        .copied()
        .collect();
    effect
}

/// Recompute callers when their local callee acquires an ownership effect.
pub fn audit(tcx: TyCtxt<'_>, graph: HashMap<DefId, Vec<DefId>>) -> usize {
    let mut callers: HashMap<DefId, HashSet<DefId>> = HashMap::new();
    let mut effects = HashMap::new();
    let mut pending = vec![];
    let mut seen_contracts = HashSet::new();
    let mut checked = HashSet::new();
    let mut shared_bodies = 0;
    for (&id, edges) in &graph {
        if edges.iter().any(|&d| heap::constructor(tcx, d)) {
            heap::audit(tcx, id);
            shared_bodies += 1;
        }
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
    eprintln!(
        "memoir-shared {} {shared_bodies} bodies",
        tcx.crate_name(rustc_hir::def_id::LOCAL_CRATE)
    );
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
        let summary = analyze(tcx, id, &effects, None);
        // Registry insertion and rollback are checked as a single bridge protocol.
        if tcx.def_path_str(id) == "eval_buffers::allocate_payload"
            && tcx.crate_name(id.krate).as_str() == "elephc_memoir"
        {
            continue;
        }
        if contract(tcx, id).is_none() && effects.get(&id).cloned().unwrap_or_default() != summary {
            effects.insert(id, summary);
            if matches!(tcx.def_kind(id), rustc_hir::def::DefKind::AssocFn)
                && let Some(trait_item) = tcx.trait_item_of(id)
                && let Some(parents) = callers.get(&trait_item)
            {
                pending.extend(parents);
            }
            if let Some(parents) = callers.get(&id) {
                pending.extend(parents);
            }
        }
    }
    let mut coverage = Coverage::default();
    for &id in &checked {
        analyze(tcx, id, &effects, Some(&mut coverage));
    }
    coverage.finish(tcx);
    checked.len()
}
