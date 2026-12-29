//! Purpose: verify bridge implementations against the caller's ownership protocol.
//! Called from: the pinned driver when checking the three provider libraries.
//! Key details: only successful call edges create results. Null exits do not owe a release.

use crate::flow::protocols;
use rustc_hir::def_id::{DefId, LOCAL_CRATE};
use rustc_middle::{mir::*, ty::TyCtxt};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Value {
    Input,
    NullTest,
    Null,
    Fresh,
    Buffer,
    Release,
}

#[derive(Clone, Default, Eq, PartialEq, Hash)]
struct Path {
    values: BTreeMap<Local, Value>,
    null: Option<bool>,
    acquired: u8,
    retired: u8,
    destroyed: bool,
    published: u8,
}

/// Follow only direct local operands. Projected data is not the allocation itself.
fn read(path: &Path, op: &Operand<'_>) -> Option<Value> {
    path.values.get(&op.place()?.as_local()?).copied()
}

/// Prove fresh-or-null returns, unique adoption on non-null paths, and borrowed output stores.
fn summarize(tcx: TyCtxt<'_>, id: DefId, role: &str) -> Result<(), &'static str> {
    let body = tcx.optimized_mir(id);
    let mut initial = Path::default();
    if body.arg_count > 0 {
        initial.values.insert(Local::from_usize(1), Value::Input);
    }
    let mut pending = vec![(START_BLOCK, initial)];
    let mut seen = HashSet::new();
    let mut witness = false;
    while let Some((bb, mut p)) = pending.pop() {
        if !seen.insert((bb, p.clone())) {
            continue;
        }
        if seen.len() > 4096 {
            return Err("provider state budget exceeded");
        }
        let block = &body.basic_blocks[bb];
        for st in &block.statements {
            if let StatementKind::Assign(a) = &st.kind {
                let v = match &a.1 {
                    Rvalue::Use(op, ..) | Rvalue::Cast(_, op, _) => read(&p, op),
                    _ => None,
                };
                if let Some(local) = a.0.as_local() {
                    p.values.remove(&local);
                    if let Some(v) = v {
                        p.values.insert(local, v);
                    }
                } else if a.0.is_indirect() && v == Some(Value::Buffer) {
                    p.published += 1
                }
            }
        }
        let term = block.terminator();
        match &term.kind {
            TerminatorKind::SwitchInt { discr, targets } if read(&p, discr) == Some(Value::NullTest) => {
                for null in [true, false] {
                    let mut branch = p.clone();
                    branch.null = Some(null);
                    pending.push((targets.target_for_value(null as u128), branch));
                }
                continue;
            }
            TerminatorKind::Call {
                func,
                args,
                destination,
                target,
                ..
            } => {
                let name = func
                    .const_fn_def()
                    .map(|(d, _)| tcx.def_path_str(d))
                    .unwrap_or_default();
                let first = args.first().and_then(|a| read(&p, &a.node));
                let mut value = None;
                if name.ends_with("::is_null") && first == Some(Value::Input) {
                    value = Some(Value::NullTest)
                }
                if name.ends_with("::null_mut") {
                    value = Some(Value::Null)
                }
                if name.ends_with("::cast") {
                    value = first
                }
                if name.contains("boxed::") && name.ends_with("::into_raw") || name == "into_handle" {
                    p.acquired += 1;
                    value = Some(Value::Fresh)
                }
                if name.contains("boxed::") && name.ends_with("::from_raw")
                    || name.ends_with("::drop_exec_builder")
                {
                    if first != Some(Value::Input) {
                        return Err("release does not use the incoming handle");
                    }
                    p.retired += 1;
                    if name.ends_with("::drop_exec_builder") {
                        p.destroyed = true;
                    } else {
                        value = Some(Value::Release);
                    }
                }
                if first == Some(Value::Release) && name.ends_with("::mem::drop") {
                    p.destroyed = true;
                }
                if name.ends_with("::mem::forget") && first == Some(Value::Release) {
                    return Err("retired owner was forgotten");
                }
                if name.ends_with("::as_mut_ptr") {
                    value = Some(Value::Buffer)
                }
                if p.retired > 1 || p.acquired > 1 || p.published > 1 {
                    return Err("duplicate ownership event");
                }
                if let Some(dst) = destination.as_local() {
                    p.values.remove(&dst);
                    if let Some(v) = value {
                        p.values.insert(dst, v);
                    }
                }
                if let Some(next) = target {
                    pending.push((*next, p));
                }
                continue;
            }
            TerminatorKind::Drop { place, .. }
                if place
                    .as_local()
                    .is_some_and(|local| p.values.get(&local) == Some(&Value::Release)) =>
            {
                p.destroyed = true;
            }
            TerminatorKind::Return => {
                if p.retired > 0 && role != "retire" || p.acquired > 0 && role != "acquire" {
                    return Err("unexpected ownership transition");
                }
                match role {
                    "acquire" => match (p.values.get(&RETURN_PLACE), p.acquired) {
                        (Some(Value::Fresh), 1) => witness = true,
                        (Some(Value::Null), 0) => {}
                        _ => return Err("return is neither fresh nor null"),
                    },
                    "retire" => {
                        if p.retired == 1 && p.destroyed {
                            witness = true
                        } else if p.null != Some(true) {
                            return Err("non-null path bypasses retirement");
                        }
                    }
                    "borrow" => witness = true,
                    "output" => witness |= p.published == 1,
                    _ => return Err("unknown provider effect"),
                }
            }
            _ => {}
        }
        for next in term.successors() {
            pending.push((next, p.clone()));
        }
    }
    if witness {
        Ok(())
    } else {
        Err("missing normal ownership witness")
    }
}

/// Match the ABI catalog to actual local definitions and the closures that publish curl storage.
pub fn audit(tcx: TyCtxt<'_>) {
    let krate = tcx.crate_name(LOCAL_CRATE);
    let mut expected = BTreeMap::new();
    for &(shape, role, family) in protocols::RULES {
        if matches!(
            (krate.as_str(), family),
            ("elephc_crypto", "crypto") | ("elephc_pcntl", "exec") | ("elephc_curl", "curl")
        ) {
            let symbol = shape.split('(').next().unwrap().rsplit("::").next().unwrap();
            let path = match family {
                "exec" => format!("exec::{symbol}"),
                "curl" => format!("abi::{symbol}::{{closure#0}}"),
                _ => symbol.to_owned(),
            };
            expected.insert(path, if family == "curl" { "output" } else { role });
        }
    }
    match krate.as_str() {
        "elephc_crypto" => {
            expected.insert("into_handle".into(), "acquire");
        }
        "elephc_pcntl" => {
            expected.insert("exec::drop_exec_builder".into(), "retire");
        }
        _ => {}
    }
    for local in tcx.hir_body_owners() {
        let id = local.to_def_id();
        let name = tcx.def_path_str(id);
        if let Some(role) = expected.remove(&name) {
            match summarize(tcx, id, role) {
                Ok(()) => eprintln!("memoir-provider {krate} {name} {role}"),
                Err(reason) => {
                    tcx.dcx()
                        .span_err(tcx.def_span(id), format!("[memoir-provider] {name} {reason}"));
                }
            }
        }
    }
    if !expected.is_empty() {
        tcx.dcx().err(format!("[memoir-provider] missing {expected:?}"));
    }
}

/// Recognizes straight-line local wrappers that retire exactly one incoming pointer.
/// Conditional wrappers have no unconditional summary and remain checked in their own bodies.
fn retirement_argument(tcx: TyCtxt<'_>, id: DefId) -> Option<usize> {
    if !id.is_local() || !tcx.is_mir_available(id) { return None; }
    let body = tcx.optimized_mir(id);
    let mut origins = BTreeMap::new();
    for i in 1..=body.arg_count { origins.insert(Local::from_usize(i), i - 1); }
    let mut seen = HashSet::new();
    let mut block = START_BLOCK;
    let mut retired = None;
    while seen.insert(block) {
        let current = &body.basic_blocks[block];
        for statement in &current.statements {
            if let StatementKind::Assign(a) = &statement.kind {
                let dst = a.0.as_local()?;
                let origin = match &a.1 {
                    Rvalue::Use(op, ..) | Rvalue::Cast(CastKind::PtrToPtr, op, _) =>
                        op.place().and_then(|p| p.as_local()).and_then(|l| origins.get(&l).copied()),
                    _ => None,
                };
                origins.remove(&dst);
                if let Some(origin) = origin { origins.insert(dst, origin); }
            }
        }
        match &current.terminator().kind {
            TerminatorKind::Goto { target } | TerminatorKind::Drop { target, .. } => block = *target,
            TerminatorKind::Return => return retired,
            TerminatorKind::Call { func, args, destination, target: Some(target), .. } => {
                let (def, _) = func.const_fn_def()?;
                let name = tcx.def_path_str(def);
                if (name.starts_with("std::boxed::Box::<") && name.ends_with("::from_raw")) || name == "libc::free" {
                    if retired.is_some() { return None; }
                    retired = args.first().and_then(|a| a.node.place()?.as_local())
                        .and_then(|l| origins.get(&l).copied());
                    retired?;
                } else if !name.ends_with("::mem::drop") { return None; }
                if let Some(dst) = destination.as_local() { origins.remove(&dst); }
                block = *target;
            }
            _ => return None,
        }
    }
    None
}

/// Follow direct raw-pointer copies and casts after a unique adoption or free.
/// Direct field places keep their identity. Dereferences require a separate alias model.
pub fn bridge_retirements(tcx: TyCtxt<'_>, id: DefId) -> usize {
    if !tcx.is_mir_available(id) {
        return 0;
    }
    let body = tcx.optimized_mir(id);
    let mut releases = BTreeMap::new();
    for (bb, block) in body.basic_blocks.iter_enumerated() {
        let TerminatorKind::Call { func, args, .. } = &block.terminator().kind else { continue };
        let Some((def, _)) = func.const_fn_def() else { continue };
        let name = tcx.def_path_str(def);
        let argument = if (name.starts_with("std::boxed::Box::<") && name.ends_with("::from_raw"))
            || name == "libc::free" { Some(0) } else { retirement_argument(tcx, def) };
        if let Some(local) = argument.and_then(|index| args.get(index))
            .and_then(|a| a.node.place().filter(|p| !p.is_indirect())) {
            releases.insert(bb, local);
        }
    }

    for (&start, &source) in &releases {
        // rustc usually moves a short-lived copy into the call. Follow its source
        // inside this block, unless a newer write already replaced the source.
        let mut origin = source;
        let mut overwritten = HashSet::new();
        for st in body.basic_blocks[start].statements.iter().rev() {
            if let StatementKind::Assign(a) = &st.kind
                && !a.0.is_indirect()
            {
                let dst = a.0;
                if dst == origin {
                    let op = match &a.1 {
                        Rvalue::Use(op, ..) | Rvalue::Cast(CastKind::PtrToPtr, op, _) => op,
                        _ => break,
                    };
                    let Some(src) = op.place().filter(|p| !p.is_indirect()) else { break };
                    if overwritten.iter().any(|dst: &Place<'_>|
                        dst.local == src.local && src.projection.starts_with(dst.projection)) { break }
                    origin = src;
                }
                overwritten.insert(dst);
            }
        }
        let mut pending = vec![(start, source), (start, origin)];
        let mut seen = HashSet::new();
        while let Some((from, local)) = pending.pop() {
            if !seen.insert((from, local)) { continue }
            let term = body.basic_blocks[from].terminator();
            if let TerminatorKind::Call { destination, .. } = &term.kind
                && *destination == local { continue }
            for next in term.successors() {
                let block = &body.basic_blocks[next];
                let mut aliases = HashSet::from([local]);
                for st in &block.statements {
                    match &st.kind {
                        StatementKind::Assign(a) => {
                            if a.0.is_indirect() { continue; }
                            let dst = a.0;
                            let copied = match &a.1 {
                                Rvalue::Use(op, ..) | Rvalue::Cast(CastKind::PtrToPtr, op, _) =>
                                    op.place().filter(|p| !p.is_indirect()).is_some_and(|l| aliases.contains(&l)),
                                _ => false,
                            };
                            aliases.retain(|p| !(p.local == dst.local && p.projection.starts_with(dst.projection)));
                            if copied { aliases.insert(dst); }
                        }
                        StatementKind::StorageDead(l) | StatementKind::StorageLive(l) => {
                            aliases.retain(|p| p.local != *l);
                        }
                        _ => {}
                    }
                }
                if releases.get(&next).is_some_and(|l| aliases.contains(l)) {
                    tcx.dcx().err(format!("[memoir-retirement] repeated adoption or free in {} ({start:?} to {next:?})", tcx.def_path_str(id)));
                    return releases.len();
                }
                pending.extend(aliases.into_iter().map(|l| (next, l)));
            }
        }
    }
    releases.len()
}
