//! Purpose: check typed dereferences against known allocation extents.
//! Called from: MIR assignments and pointer transfers.
//! Key details: represent byte displacements as a constant plus one scaled argument.

use super::*;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Hash)]
pub(super) struct Offset {
    pub bytes: i128,
    pub symbol: usize,
    pub factor: i128,
    pub max: Option<u128>,
}

/// Use the target ABI for both access width and alignment.
pub(super) fn layout<'tcx>(
    tcx: TyCtxt<'tcx>,
    id: DefId,
    ty: rustc_middle::ty::Ty<'tcx>,
) -> Option<(i128, i128)> {
    let env = rustc_middle::ty::TypingEnv::post_analysis(tcx, id);
    let l = tcx.layout_of(env.as_query_input(ty)).ok()?;
    Some((l.size.bytes() as i128, l.align.abi.bytes() as i128))
}

impl State {
    /// Inspect reads and writes before the assignment replaces any provenance.
    pub(super) fn check_access<'tcx>(
        &self,
        tcx: TyCtxt<'tcx>,
        id: DefId,
        body: &Body<'tcx>,
        dest: Place<'tcx>,
        rv: &Rvalue<'tcx>,
    ) -> Result<(), &'static str> {
        let check = |p: Place<'tcx>| {
            if !p.is_indirect() {
                return Ok(());
            }
            let (o, d) = match self.bindings.get(&Slot(p.local, vec![])) {
                Some(Fact::Owner(o)) => (o, Some(Offset::default())),
                Some(Fact::Interior(o, d)) => (o, *d),
                _ => return Ok(()),
            };
            if self.nulls.contains(o) {
                return Err("null dereference");
            }
            if self.retired.contains(o) {
                return Err("use after release");
            }
            if let Some(&(symbol, stride)) = self.symbolic_sizes.get(o) {
                // calloc(n, stride) has no addressable byte at or beyond n * stride.
                if let Some(d) = d
                    && d.symbol == symbol
                    && d.factor >= stride
                    && d.bytes >= 0
                {
                    return Err("out of bounds");
                }
                return Err("unproven symbolic allocation bound");
            }
            let Some(&(size, align)) = self.extents.get(o) else {
                if self.families.get(o) == Some(&"libc") {
                    return Err("unknown allocation size");
                }
                return Ok(());
            };
            let rustc_middle::ty::RawPtr(ty, _) = body.local_decls[p.local].ty.kind() else {
                return Ok(());
            };
            let (width, required) = layout(tcx, id, *ty).ok_or("unknown access layout")?;
            let d = d.ok_or("unknown access displacement")?;
            let last = if d.factor == 0 {
                d.bytes
            } else {
                d.max
                    .and_then(|m| i128::try_from(m).ok())
                    .and_then(|m| m.checked_mul(d.factor))
                    .and_then(|m| m.checked_add(d.bytes))
                    .ok_or("unbounded pointer access")?
            };
            if d.bytes.min(last) < 0 || d.bytes.max(last) > size - width {
                return Err("out of bounds");
            }
            if align >= required && (d.bytes % required != 0 || d.factor % required != 0) {
                return Err("misaligned pointer");
            }
            if align < required {
                return Err("unproven access alignment");
            }
            Ok(())
        };
        check(dest)?;
        match rv {
            Rvalue::Use(op, ..) | Rvalue::Cast(_, op, _) | Rvalue::UnaryOp(_, op) => {
                if let Some(p) = op.place() {
                    check(p)?
                }
            }
            Rvalue::BinaryOp(_, pair) => {
                for op in [&pair.0, &pair.1] {
                    if let Some(p) = op.place() {
                        check(p)?
                    }
                }
            }
            Rvalue::CopyForDeref(p) | Rvalue::Ref(_, _, p) => check(*p)?,
            _ => {}
        }
        Ok(())
    }
}
