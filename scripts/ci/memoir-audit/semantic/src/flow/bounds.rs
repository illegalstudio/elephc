//! Purpose: check typed dereferences against known allocation extents.
//! Called from: MIR assignments and pointer transfers.
//! Key details: represent byte displacements as a constant plus two independently guarded scaled arguments.

use super::*;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Hash)]
pub(super) struct Offset {
    pub bytes: i128,
    pub symbol: usize,
    pub factor: i128,
    pub max: Option<u128>,
    pub second: Option<(usize, i128)>,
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
    /// A chain of strict unsigned comparisons bounds its first operand.
    fn bounded(&self, start: usize, end: usize) -> bool {
        let mut work = vec![start];
        let mut seen = BTreeSet::new();
        while let Some(at) = work.pop() {
            if !seen.insert(at) {
                continue;
            }
            for &(_, to) in self.less.range((at, 0)..=(at, usize::MAX)) {
                if to == end {
                    return true;
                }
                work.push(to)
            }
        }
        false
    }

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
                    && d.second.is_none()
                    && d.symbol == symbol
                    && d.factor >= stride
                    && d.bytes >= 0
                {
                    return Err("out of bounds");
                }
                if let Some(d) = d
                    && self.bounded(d.symbol, symbol)
                    && d.second.is_none_or(|(j, _)| self.bounded(j, symbol))
                    && let rustc_middle::ty::RawPtr(ty, _) = body.local_decls[p.local].ty.kind()
                    && let Some((width, alignment)) = layout(tcx, id, *ty)
                {
                    return prove(d, stride, width, alignment);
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
            if d.second.is_some() {
                return Err("unknown access displacement");
            }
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

/// Look for a violating unsigned index on a successful calloc path.
/// Integer arithmetic exposes overflow before any target-width truncation.
fn prove(d: Offset, stride: i128, width: i128, alignment: i128) -> Result<(), &'static str> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::{LazyLock, Mutex};
    static CACHE: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default);
    // The audited Linux x86-64 ABI guarantees 16-byte alignment for calloc.
    if alignment > 16 {
        return Err("unsupported allocation alignment");
    }
    let query = format!(
        "(set-logic QF_LIA)
 (set-option :timeout 2000)
 (declare-const i Int) (declare-const j Int) (declare-const n Int)
 (define-fun size () Int (* n {stride}))
 (define-fun offset () Int (+ (* i {factor}) (* j {other}) {bytes}))
 (assert (and (<= 0 i) (< i n) (<= 0 j) (< j n) (<= n 18446744073709551615)
              (<= size 18446744073709551615)))
 (assert (or (< offset 0) (> (+ offset {width}) size)
             (> offset 18446744073709551615) (not (= (mod offset {alignment}) 0))))
 (check-sat)",
        other = d.second.map_or(0, |(_, k)| k),
        factor = d.factor,
        bytes = d.bytes
    );
    let mut cache = CACHE.lock().unwrap();
    let safe = if let Some(&v) = cache.get(&query) {
        v
    } else {
        let mut child = Command::new("z3")
            .args(["-in", "-smt2"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| "Z3 unavailable")?;
        let write = child.stdin.take().unwrap().write_all(query.as_bytes());
        let result = child.wait_with_output().map_err(|_| "Z3 failed")?;
        if write.is_err() || !result.status.success() {
            return Err("Z3 failed");
        }
        let v = match result.stdout.as_slice() {
            b"unsat\n" => true,
            b"sat\n" => false,
            _ => return Err("inconclusive Z3 result"),
        };
        cache.insert(query, v);
        v
    };
    if safe {
        Ok(())
    } else {
        Err("possible symbolic bounds or alignment violation")
    }
}
