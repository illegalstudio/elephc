//! Purpose: detect persistent strong cycles in local shared allocation graphs.
//! Called from: the MIR gate for bodies constructing Rc or Arc owners.
//! Key details: allocation sites bound the graph. Weak edges never retain a node.

use super::*;

// Each allocation is distinguished by its complete local call string.
type Node = usize;
type Nodes = BTreeSet<Node>;
#[derive(Default)]
struct Context {
    sites: HashMap<Vec<(DefId, BasicBlock)>, Node>,
    calls: Vec<(DefId, BasicBlock)>,
    steps: usize,
}

#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct Heap {
    aliases: BTreeMap<Local, Nodes>,
    fields: BTreeMap<Local, usize>,
    edges: BTreeMap<(Node, usize), Nodes>,
    repeated: Nodes,
}

impl Heap {
    /// Project through local references. Aggregates conservatively carry all strong fields.
    fn read(&self, op: &Operand<'_>) -> Nodes {
        op.place()
            .and_then(|p| self.aliases.get(&p.local))
            .cloned()
            .unwrap_or_default()
    }

    /// Remember the outer cell across references and DerefMut temporaries.
    fn field(&self, p: Place<'_>) -> usize {
        p.projection
            .iter()
            .find_map(|part| match part {
                ProjectionElem::Field(i, _) => Some(i.as_usize()),
                _ => None,
            })
            .or_else(|| self.fields.get(&p.local).copied())
            .unwrap_or(usize::MAX)
    }

    /// Revisited allocation sites summarize multiple objects and need weak updates.
    fn store(&mut self, receivers: &Nodes, field: usize, values: &Nodes) {
        for node in receivers {
            if receivers.len() == 1 && !self.repeated.contains(node) {
                self.edges.insert((*node, field), values.clone());
            } else {
                self.edges.entry((*node, field)).or_default().extend(values);
            }
        }
    }

    /// Transitive closure reaches its starting point only for a retaining cycle.
    fn cyclic(&self) -> bool {
        self.edges.iter().any(|((start, _), children)| {
            let mut work = children.iter().copied().collect::<Vec<_>>();
            let mut seen = Nodes::new();
            while let Some(node) = work.pop() {
                if node == *start {
                    return true;
                }
                if seen.insert(node) {
                    work.extend(
                        self.edges
                            .range((node, 0)..=(node, usize::MAX))
                            .flat_map(|(_, v)| v.iter().copied()),
                    )
                }
            }
            false
        })
    }
}
/// Identify standard shared pointer constructors using their resolved crate and definition.
pub(super) fn constructor(tcx: TyCtxt<'_>, def: DefId) -> bool {
    if tcx.crate_name(def.krate).as_str() != "alloc"
        || !tcx.opt_item_name(def).is_some_and(|s| s.as_str() == "new")
    {
        return false;
    }
    let path = tcx.def_path_str(def);
    path.contains("::rc::Rc") || path.contains("::sync::Arc")
}

/// Track strong aliases through cell updates and explicit or implicit local drops.
pub(super) fn audit(tcx: TyCtxt<'_>, id: DefId) {
    let mut ctx = Context::default();
    let _ = explore(tcx, id, Heap::default(), &mut ctx);
}

/// Keep alternative paths separate up to a hard budget. Exceeding it is a
/// diagnostic, never a successful proof obtained from a lossy merge.
fn explore(tcx: TyCtxt<'_>, id: DefId, initial: Heap, ctx: &mut Context) -> Vec<(bool, Heap)> {
    let mut exits = Vec::new();
    let body = tcx.optimized_mir(id);
    if ctx.calls.len() > 12 {
        tcx.dcx()
            .span_err(body.span, "[memoir-heap] unresolved recursive shared effect");
        return exits;
    }
    let mut work = vec![(START_BLOCK, initial)];
    let mut seen = HashSet::new();
    while let Some((bb, mut h)) = work.pop() {
        // MIR temporaries with no possible owner are indistinguishable from
        // absent aliases. Do not fork paths solely on unrelated scalar locals.
        h.aliases.retain(|_, nodes| !nodes.is_empty());
        h.fields
            .retain(|k, f| *f != usize::MAX && h.aliases.contains_key(k));
        h.edges
            .retain(|(_, field), nodes| *field == usize::MAX || !nodes.is_empty());
        if !seen.insert((bb, h.clone())) {
            continue;
        }
        ctx.steps += 1;
        if ctx.steps > 32768 {
            tcx.dcx()
                .span_err(body.span, "[memoir-heap] graph budget exceeded");
            return exits;
        }
        let block = &body.basic_blocks[bb];
        for st in &block.statements {
            if let StatementKind::StorageDead(l) = st.kind {
                h.aliases.remove(&l);
                h.fields.remove(&l);
            }
            let StatementKind::Assign(a) = &st.kind else {
                continue;
            };
            let v = match &a.1 {
                Rvalue::Use(op, ..) | Rvalue::Cast(_, op, _) => h.read(op),
                Rvalue::Ref(_, _, p) | Rvalue::RawPtr(_, p) | Rvalue::CopyForDeref(p) => {
                    h.aliases.get(&p.local).cloned().unwrap_or_default()
                }
                Rvalue::Aggregate(_, fields) => fields.iter().flat_map(|op| h.read(op)).collect(),
                _ => Nodes::new(),
            };
            if a.0.is_indirect() {
                if let Some(nodes) = h.aliases.get(&a.0.local).cloned() {
                    h.store(&nodes, h.field(a.0), &v)
                }
            } else if a.0.as_local().is_some() {
                let field = match &a.1 {
                    Rvalue::Ref(_, _, p) | Rvalue::RawPtr(_, p) | Rvalue::CopyForDeref(p) => h.field(*p),
                    Rvalue::Use(op, ..) | Rvalue::Cast(_, op, _) => {
                        op.place().map_or(usize::MAX, |p| h.field(p))
                    }
                    _ => usize::MAX,
                };
                h.fields.insert(a.0.local, field);
                h.aliases.insert(a.0.local, v);
            } else {
                h.aliases.entry(a.0.local).or_default().extend(v);
            }
        }
        let term = block.terminator();
        match &term.kind {
            TerminatorKind::Return | TerminatorKind::UnwindResume => {
                if !ctx.calls.is_empty() || !h.cyclic() {
                    exits.push((matches!(term.kind, TerminatorKind::Return), h));
                    continue;
                }
                tcx.dcx().span_err(
                    term.source_info.span,
                    "[memoir-heap] possible persistent strong cycle",
                );
                return exits;
            }
            TerminatorKind::Drop { place, target, .. } if place.as_local().is_some() => {
                if let Some(nodes) = h.aliases.remove(&place.local)
                    && !nodes.is_empty()
                    && let rustc_middle::ty::Adt(adt, _) = body.local_decls[place.local].ty.kind()
                    && let Some(drop) = adt.destructor(tcx)
                    && drop.did.is_local()
                    && tcx.is_mir_available(drop.did)
                {
                    let mut inner = h.clone();
                    inner.aliases.clear();
                    inner.fields.clear();
                    inner.aliases.insert(Local::from_usize(1), nodes);
                    ctx.calls.push((id, bb));
                    let results = explore(tcx, drop.did, inner, ctx);
                    ctx.calls.pop();
                    for (normal, result) in results {
                        let mut after = h.clone();
                        after.edges = result.edges;
                        after.repeated = result.repeated;
                        for next in term.successors() {
                            if (next == *target) == normal {
                                work.push((next, after.clone()));
                            }
                        }
                    }
                    continue;
                }
            }
            TerminatorKind::Call {
                func,
                args,
                destination,
                target,
                ..
            } => {
                let mut out = h.clone();
                let mut v = Nodes::new();
                let field = args
                    .first()
                    .and_then(|a| a.node.place())
                    .map_or(usize::MAX, |p| h.field(p));
                out.fields.insert(destination.local, usize::MAX);
                if let Some((def, types)) = func.const_fn_def() {
                    let mut callee = def;
                    if tcx.trait_of_assoc(def).is_some()
                        && let Some(rustc_middle::ty::GenericArgKind::Type(ty)) =
                            types.first().map(|t| t.kind())
                        && let rustc_middle::ty::Closure(f, ..) = ty.kind()
                    {
                        callee = *f;
                    }
                    if callee.is_local()
                        && tcx.is_mir_available(callee)
                        && args.iter().any(|a| !h.read(&a.node).is_empty())
                    {
                        let mut inner = h.clone();
                        inner.aliases.clear();
                        inner.fields.clear();
                        for (i, arg) in args.iter().enumerate() {
                            let local = Local::from_usize(i + 1);
                            inner.aliases.insert(local, h.read(&arg.node));
                            if let Some(p) = arg.node.place() {
                                inner.fields.insert(local, h.field(p));
                            }
                        }
                        ctx.calls.push((id, bb));
                        let results = explore(tcx, callee, inner, ctx);
                        ctx.calls.pop();
                        for (normal, mut result) in results {
                            let mut after = h.clone();
                            after.edges = result.edges;
                            after.repeated = result.repeated;
                            if normal {
                                after.aliases.insert(
                                    destination.local,
                                    result.aliases.remove(&RETURN_PLACE).unwrap_or_default(),
                                );
                                after.fields.insert(
                                    destination.local,
                                    result.fields.get(&RETURN_PLACE).copied().unwrap_or(usize::MAX),
                                );
                            }
                            for next in term.successors() {
                                if (Some(next) == *target) == normal {
                                    work.push((next, after.clone()));
                                }
                            }
                        }
                        continue;
                    }
                    let first = args.first().map(|a| h.read(&a.node)).unwrap_or_default();
                    if constructor(tcx, def) {
                        let mut key = ctx.calls.clone();
                        key.push((id, bb));
                        let n = ctx.sites.len();
                        let node = *ctx.sites.entry(key).or_insert(n);
                        if out.edges.contains_key(&(node, usize::MAX)) {
                            out.repeated.insert(node);
                        }
                        v.insert(node);
                        out.store(&v, usize::MAX, &first);
                    } else if matches!(tcx.crate_name(def.krate).as_str(), "alloc" | "core" | "std") {
                        let name = tcx.item_name(def);
                        let path = tcx.def_path_str(def);
                        match name.as_str() {
                            "downgrade" => {}
                            "push" | "push_back" | "push_front" | "insert" | "clear"
                                if path.contains("::vec::") || path.contains("::collections::") =>
                            {
                                let mut values = Nodes::new();
                                if name.as_str() != "clear" {
                                    for node in &first {
                                        values.extend(
                                            h.edges.get(&(*node, field)).into_iter().flatten().copied(),
                                        );
                                    }
                                    for a in args.iter().skip(1) {
                                        values.extend(h.read(&a.node));
                                    }
                                }
                                out.store(&first, field, &values);
                            }
                            "clone" | "deref" | "deref_mut" | "borrow" | "borrow_mut" | "get" | "as_ptr"
                            | "new" => {
                                v = first;
                                out.fields.insert(destination.local, field);
                            }
                            "replace" | "take" | "set" if path.contains("Cell") => {
                                v = first
                                    .iter()
                                    .flat_map(|n| h.edges.get(&(*n, field)).into_iter().flatten())
                                    .copied()
                                    .collect();
                                let values = args.get(1).map(|a| h.read(&a.node)).unwrap_or_default();
                                out.store(&first, field, &values);
                            }
                            _ => {}
                        }
                    }
                }
                out.aliases.insert(destination.local, v);
                for next in term.successors() {
                    work.push((
                        next,
                        if Some(next) == *target {
                            out.clone()
                        } else {
                            h.clone()
                        },
                    ))
                }
                continue;
            }
            _ => {}
        }
        for next in term.successors() {
            work.push((next, h.clone()));
        }
    }
    exits
}
