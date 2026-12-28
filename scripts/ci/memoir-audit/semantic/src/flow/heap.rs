//! Purpose: detect persistent strong cycles in local shared allocation graphs.
//! Called from: the MIR gate for bodies constructing Rc or Arc owners.
//! Key details: allocation sites bound the graph. Weak edges never retain a node.

use super::*;

type Nodes = BTreeSet<BasicBlock>;

#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct Heap {
    aliases: BTreeMap<Local, Nodes>,
    fields: BTreeMap<Local, usize>,
    edges: BTreeMap<(BasicBlock, usize), Nodes>,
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

    /// Widen alternative states by union at a busy CFG join.
    fn join(&mut self, other: &Self) {
        for (&key, values) in &other.aliases {
            if let Some(&field) = other.fields.get(&key) {
                self.fields
                    .entry(key)
                    .and_modify(|f| {
                        if *f != field {
                            *f = usize::MAX
                        }
                    })
                    .or_insert(field);
            }
            self.aliases.entry(key).or_default().extend(values);
        }
        for (&key, values) in &other.edges {
            self.edges.entry(key).or_default().extend(values);
        }
        self.repeated.extend(&other.repeated);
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
    let body = tcx.optimized_mir(id);
    let mut work = vec![(START_BLOCK, Heap::default())];
    let mut seen = HashSet::new();
    let mut joins = BTreeMap::<BasicBlock, (usize, Heap)>::new();
    while let Some((bb, mut h)) = work.pop() {
        let (visits, union) = joins.entry(bb).or_default();
        union.join(&h);
        *visits += 1;
        if *visits > 32 {
            h = union.clone()
        }
        if !seen.insert((bb, h.clone())) {
            continue;
        }
        if seen.len() > 8192 {
            tcx.dcx()
                .span_err(body.span, "[memoir-heap] graph budget exceeded");
            return;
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
            TerminatorKind::Return | TerminatorKind::UnwindResume if h.cyclic() => {
                tcx.dcx().span_err(
                    term.source_info.span,
                    "[memoir-heap] possible persistent strong cycle",
                );
                return;
            }
            TerminatorKind::Drop { place, .. } if place.as_local().is_some() => {
                h.aliases.remove(&place.local);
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
                if let Some((def, _)) = func.const_fn_def() {
                    let first = args.first().map(|a| h.read(&a.node)).unwrap_or_default();
                    if constructor(tcx, def) {
                        if out.edges.contains_key(&(bb, usize::MAX)) {
                            out.repeated.insert(bb);
                        }
                        v.insert(bb);
                        out.store(&v, usize::MAX, &first);
                    } else if matches!(tcx.crate_name(def.krate).as_str(), "alloc" | "core" | "std") {
                        let name = tcx.item_name(def);
                        let path = tcx.def_path_str(def);
                        match name.as_str() {
                            "downgrade" => {}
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
}
