//! Purpose: retain provenance through MIR aggregates and pointer indirection.
//! Called from: the ownership worklist.
//! Key details: strong updates kill descendants, copies snapshot all fields first.

use super::*;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub(super) struct Slot(pub Local, pub Vec<usize>);

impl Slot {
    /// Select a field without conflating adjacent tuple elements.
    pub fn field(&self, index: usize) -> Self {
        let mut path = self.clone();
        path.1.push(index);
        path
    }

    /// Check whether an assignment overwrites this field.
    fn within(&self, base: &Self) -> bool {
        self.0 == base.0 && self.1.starts_with(&base.1)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(super) enum Fact {
    Owner(Origin),
    NullTest(Origin),
    BorrowLength(Origin),
    Interior(Origin, Option<bounds::Offset>),
    Less(usize, usize, bool),
    Symbol(usize, Option<u128>),
    Sequence(Vec<Fact>, usize),
    Set(BTreeSet<Origin>),
    Map(BTreeMap<Result<u128, usize>, Fact>),
    Address(Slot),
    Function(DefId),
    Concrete(DefId),
    Number(u128),
}

impl State {
    /// Only actual ownership facts can satisfy a retirement.
    pub fn owner(&self, key: &Slot) -> Option<Origin> {
        match self.bindings.get(key) {
            Some(Fact::Owner(o)) => Some(*o),
            _ => None,
        }
    }

    /// Resolve reference chains while distinguishing the allocation from its contents.
    pub fn slot(&self, p: Place<'_>) -> Result<Slot, &'static str> {
        let mut key = Slot(p.local, vec![]);
        for elem in p.projection {
            match elem {
                ProjectionElem::Field(i, _) => key = key.field(i.index()),
                ProjectionElem::Downcast(..) => {}
                ProjectionElem::ConstantIndex {
                    offset,
                    from_end: false,
                    ..
                } => key = key.field(offset as usize),
                ProjectionElem::Index(local) => {
                    if let Some(Fact::Number(i)) = self.bindings.get(&Slot(local, vec![])) {
                        key = key.field(*i as usize);
                    } else {
                        return Err("dynamic index");
                    }
                }
                ProjectionElem::Deref => match self.bindings.get(&key) {
                    Some(Fact::Owner(o) | Fact::Interior(o, _)) if self.nulls.contains(o) => {
                        return Err("null dereference");
                    }
                    Some(Fact::Address(target)) => key = target.clone(),
                    Some(Fact::Owner(o) | Fact::Interior(o, _)) if self.retired.contains(o) => {
                        return Err("use after release");
                    }
                    _ => key = key.field(usize::MAX),
                },
                _ => return Err("unsupported projection"),
            }
        }
        Ok(key)
    }

    /// Clear overwritten aliases and dead locals without discharging outstanding obligations.
    pub fn clear(&mut self, base: &Slot) {
        self.bindings.retain(|key, _| !key.within(base));
    }

    /// Snapshot a subtree so overlapping moves retain the right provenance.
    fn copy(&self, from: &Slot, to: &Slot, updates: &mut Vec<(Slot, Fact)>) {
        for (k, v) in &self.bindings {
            if k.within(from) {
                let mut dest = to.clone();
                dest.1.extend_from_slice(&k.1[from.1.len()..]);
                updates.push((dest, v.clone()));
            }
        }
    }

    /// Preserve function constants, scalar indices, and values read through references.
    fn operand(
        &self,
        op: &Operand<'_>,
        dest: &Slot,
        updates: &mut Vec<(Slot, Fact)>,
    ) -> Result<(), &'static str> {
        if let Some((id, _)) = op.const_fn_def() {
            updates.push((dest.clone(), Fact::Function(id)));
        } else if let Some(src) = op.place() {
            self.copy(&self.slot(src)?, dest, updates);
        } else if let Operand::Constant(c) = op
            && let Some(n) = c.const_.try_to_scalar_int()
        {
            updates.push((dest.clone(), Fact::Number(n.to_bits(n.size()))));
        }
        Ok(())
    }

    /// Interpret field construction, casts, references and discriminant reads.
    pub fn assign<'tcx>(
        &mut self,
        tcx: TyCtxt<'tcx>,
        body: &Body<'tcx>,
        dest: Place<'tcx>,
        rv: &Rvalue<'tcx>,
    ) -> Result<(), &'static str> {
        let target = self.slot(dest)?;
        let mut updates = vec![];
        match rv {
            Rvalue::Cast(_, op, ty) if ty.peel_refs().is_trait() => {
                let concrete = op.ty(&body.local_decls, tcx).peel_refs();
                if let rustc_middle::ty::Adt(def, args) = concrete.kind()
                    && args.is_empty()
                {
                    updates.push((target.clone(), Fact::Concrete(def.did())));
                }
            }
            Rvalue::Cast(_, op, ty)
                if ty.is_integral()
                    && op.ty(&body.local_decls, tcx).is_integral()
                    && *ty != op.ty(&body.local_decls, tcx) =>
            {
                // A narrowing cast cannot cancel a displacement based on the original argument.
                self.operand(op, &target, &mut updates)?;
                updates.retain(|(_, v)| !matches!(v, Fact::Symbol(..) | Fact::Number(_)));
            }
            Rvalue::Use(op, ..) | Rvalue::Cast(_, op, _) => self.operand(op, &target, &mut updates)?,
            Rvalue::Ref(_, _, p) | Rvalue::RawPtr(_, p) => {
                if p.projection.len() == 1
                    && p.is_indirect()
                    && let Some(Fact::Concrete(id)) = self.bindings.get(&Slot(p.local, vec![]))
                {
                    updates.push((target.clone(), Fact::Concrete(*id)));
                } else {
                    updates.push((target.clone(), Fact::Address(self.slot(*p)?)));
                }
            }
            Rvalue::Discriminant(p) => {
                if let Some(Fact::Number(value)) = self.bindings.get(&self.slot(*p)?) {
                    updates.push((target.clone(), Fact::Number(*value)));
                }
            }
            Rvalue::CopyForDeref(p) => self.copy(&self.slot(*p)?, &target, &mut updates),
            Rvalue::Aggregate(kind, fields) => {
                for (i, op) in fields.iter().enumerate() {
                    self.operand(op, &target.field(i), &mut updates)?;
                }
                if let AggregateKind::Adt(def, variant, ..) = **kind
                    && tcx.adt_def(def).is_enum()
                {
                    let tag = tcx.adt_def(def).discriminant_for_variant(tcx, variant).val;
                    updates.push((target.clone(), Fact::Number(tag)));
                }
                if let AggregateKind::Closure(def, _) = **kind {
                    updates.push((target.clone(), Fact::Function(def)));
                }
            }
            Rvalue::BinaryOp(op, pair) => {
                let symbol = |operand: &Operand<'tcx>| {
                    if operand.ty(&body.local_decls, tcx) != tcx.types.usize {
                        return None;
                    }
                    match self.bindings.get(&self.slot(operand.place()?).ok()?) {
                        Some(Fact::Symbol(i, None)) => Some(*i),
                        _ => None,
                    }
                };
                if let (Some(i), Some(n)) = (symbol(&pair.0), symbol(&pair.1)) {
                    let fact = match op {
                        BinOp::Lt | BinOp::Ge => Some(Fact::Less(i, n, *op == BinOp::Ge)),
                        BinOp::Gt | BinOp::Le => Some(Fact::Less(n, i, *op == BinOp::Le)),
                        _ => None,
                    };
                    if let Some(fact) = fact {
                        updates.push((target.clone(), fact));
                    }
                }
                if let (BinOp::BitAnd, Operand::Constant(c)) = (op, &pair.1)
                    && let Some(n) = c.const_.try_to_scalar_int()
                {
                    updates.push((
                        target.clone(),
                        Fact::Symbol(body.arg_count + target.0.as_usize(), Some(n.to_bits(n.size()))),
                    ));
                }

                for operand in [&pair.0, &pair.1] {
                    if let Some(p) = operand.place() {
                        let key = self.slot(p)?;
                        if let Some(Fact::Owner(o) | Fact::Interior(o, _)) = self.bindings.get(&key)
                            && matches!(
                                op,
                                BinOp::Offset
                                    | BinOp::Add
                                    | BinOp::Sub
                                    | BinOp::AddWithOverflow
                                    | BinOp::SubWithOverflow
                            )
                        {
                            let slot = if matches!(op, BinOp::AddWithOverflow | BinOp::SubWithOverflow) {
                                target.field(0)
                            } else {
                                target.clone()
                            };
                            updates.push((slot, Fact::Interior(*o, None)));
                        }
                    }
                }
            }
            _ => {}
        }
        if target.1.contains(&usize::MAX)
            && updates.iter().any(|(_, v)| {
                matches!(
                    v,
                    Fact::Owner(_) | Fact::Interior(..) | Fact::Sequence(..) | Fact::Map(_) | Fact::Set(_)
                )
            })
        {
            return Err("owner escapes through a foreign slot");
        }
        self.clear(&target);
        self.bindings.extend(updates);
        Ok(())
    }

    /// Test whether a call carries a tracked owner, directly or inside a wrapper.
    pub fn carries(&self, base: &Slot) -> bool {
        self.bindings.iter().any(|(key, value)| {
            key.within(base)
                && match value {
                    Fact::Owner(_) | Fact::Interior(..) => true,
                    Fact::Address(other) => self.bindings.iter().any(|(k, f)| {
                        k.within(other)
                            && matches!(
                                f,
                                Fact::Owner(_)
                                    | Fact::Interior(..)
                                    | Fact::Sequence(..)
                                    | Fact::Map(_)
                                    | Fact::Set(_)
                            )
                    }),
                    Fact::Sequence(v, _) => !v.is_empty(),
                    Fact::Set(v) => !v.is_empty(),
                    Fact::Map(v) => !v.is_empty(),
                    _ => false,
                }
        })
    }
}
