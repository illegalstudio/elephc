//! Purpose: discover native memory sites before MIR protocol selection.
//! Called from: the expanded HIR visitor for every production body.
//! Key details: count by caller and resolved definition, independent of aliases.

use super::*;
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub struct Inventory {
    rows: BTreeMap<String, usize>,
    safe: HashSet<DefId>,
}

impl Inventory {
    /// Compare expanded calls and pointer operations with the bridge operation baseline.
    pub fn bridge(self, tcx: TyCtxt<'_>) {
        let name = tcx.crate_name(LOCAL_CRATE);
        eprintln!("memoir-bridge {name} {}", self.rows.len());
        let mut observed = self.rows;
        let mut keys = HashSet::new();
        for row in include_str!("../bridges.tsv").lines() {
            let Some((key, n)) = row.rsplit_once('\t') else {
                tcx.dcx().err("invalid bridge entry");
                continue;
            };
            if !keys.insert(key) || n.parse::<usize>().is_err() || n == "0" {
                tcx.dcx().err("duplicate or invalid bridge contract");
            }
            if key.split('\t').next() != Some(name.as_str()) {
                continue;
            }
            let actual = observed.remove(key);
            if actual.is_none_or(|v| Some(v) != n.parse().ok()) {
                tcx.dcx().err(format!(
                    "[memoir-bridge] stale or changed {row}, actual {actual:?}"
                ));
            }
        }
        for (key, n) in observed {
            tcx.dcx().err(format!("[memoir-bridge] unclassified {key}\t{n}"));
        }
    }

    /// Keep a separate multiplicity for each boundary in a body.
    pub fn add(&mut self, tcx: TyCtxt<'_>, owner: DefId, kind: &str, target: &str) {
        let key = format!(
            "{}\t{}\t{kind}\t{target}",
            tcx.crate_name(LOCAL_CRATE),
            tcx.def_path_str(owner)
        );
        *self.rows.entry(key).or_default() += 1;
    }

    /// Inspect ABI and pointer direction even for unrecognized external libraries.
    pub fn signature(
        &mut self,
        tcx: TyCtxt<'_>,
        owner: DefId,
        sig: ty::FnSig<'_>,
        target: &str,
        entry: bool,
    ) {
        let native = !sig.abi().name().starts_with("Rust");
        let raw = sig.inputs_and_output.iter().any(|t| t.is_raw_ptr());
        if native {
            let kind = if !raw {
                if entry { "scalar-export" } else { "scalar-ffi" }
            } else if entry {
                "export"
            } else {
                "ffi"
            };
            let args = sig
                .inputs()
                .iter()
                .map(|t| {
                    if t.is_mutable_ptr() {
                        "w"
                    } else if t.is_raw_ptr() {
                        "r"
                    } else {
                        "-"
                    }
                })
                .collect::<String>();
            self.add(
                tcx,
                owner,
                kind,
                &format!(
                    "{target}({args})->{}",
                    if sig.output().is_raw_ptr() { "ptr" } else { "-" }
                ),
            );
        // The compiler lowers format_args! through this internal constructor.
        } else if !entry && sig.safety().is_unsafe() && target != "std::fmt::Arguments::<'a>::new" {
            self.add(tcx, owner, "unsafe", target);
        }
    }

    /// Check direct calls and function values, including raw conversion primitives.
    pub fn function(&mut self, tcx: TyCtxt<'_>, owner: DefId, def: DefId, entry: bool) {
        if !entry && self.safe.contains(&def) {
            return;
        }
        let sig = tcx.fn_sig(def).instantiate_identity().skip_binder();
        let primitive = (sig.inputs_and_output.iter().any(|t| t.is_raw_ptr())
            || matches!(tcx.crate_name(def.krate).as_str(), "alloc" | "core" | "std"))
            && matches!(
                tcx.item_name(def).as_str(),
                "into_raw"
                    | "from_raw"
                    | "into_raw_parts"
                    | "forget"
                    | "leak"
                    | "transmute"
                    | "alloc"
                    | "dealloc"
                    | "realloc"
                    | "alloc_zeroed"
                    | "drop_in_place"
                    | "wrapping_add"
                    | "wrapping_sub"
                    | "wrapping_offset"
                    | "wrapping_byte_add"
                    | "wrapping_byte_sub"
                    | "wrapping_byte_offset"
                    | "expose_provenance"
                    | "with_exposed_provenance"
                    | "with_exposed_provenance_mut"
            );
        let primitive = primitive
            || (tcx.item_name(def).as_str() == "new"
                && tcx.crate_name(def.krate).as_str() == "core"
                && tcx.def_path_str(def).contains("ManuallyDrop"));
        if !primitive && sig.abi().name().starts_with("Rust") && !sig.safety().is_unsafe() {
            self.safe.insert(def);
            return;
        }
        let name = tcx.def_path_str(def);
        // Compiler-generated, argument-free inventory registration has no ABI payload.
        if name == "inventory::ErasedNode::submit" && tcx.def_path_str(owner).ends_with("::_::__ctor") {
            return;
        }
        if name.ends_with("::_::__ctor")
            && sig.inputs().is_empty()
            && sig.output().is_unit()
            && (entry || tcx.def_path_str(owner).ends_with("::_::__CTOR"))
        {
            return;
        }
        if !entry
            && primitive
            && (sig.inputs_and_output.iter().any(|t| t.is_raw_ptr())
                || !tcx.item_name(def).as_str().starts_with("wrapping_"))
        {
            self.add(tcx, owner, "primitive", &name);
        }
        self.signature(tcx, owner, sig, &name, entry);
    }

    /// Reconcile the multiset against reviewed caller, operation and ABI contracts.
    pub fn finish(self, tcx: TyCtxt<'_>) {
        let krate = tcx.crate_name(LOCAL_CRATE);
        eprintln!("memoir-inventory {krate} {}", self.rows.values().sum::<usize>());
        if std::env::var_os("MEMOIR_PRINT").is_some() {
            for (key, n) in &self.rows {
                eprintln!("inventory-row\t{key}\t{n}");
            }
        }
        let Ok(mode) = std::env::var("MEMOIR_REPORT") else {
            return;
        };
        let mut expected = BTreeMap::new();
        for row in include_str!("../inventory.tsv")
            .lines()
            .filter(|s| !s.starts_with('#'))
        {
            let fields = row.split('\t').collect::<Vec<_>>();
            let [variant, name, caller, kind, target, count, policy] = fields.as_slice() else {
                tcx.dcx().err("invalid inventory row");
                continue;
            };
            let valid = match *kind {
                "scalar-export" | "scalar-ffi" => matches!(*policy, "scalar" | "handle" | "callback"),
                "export" | "ffi" => matches!(
                    *policy,
                    "acquire" | "retire" | "borrow" | "transfer" | "runtime-cell" | "adapter" | "callback"
                ),
                "address" | "asm" | "unsafe" | "primitive" | "cast" | "deref" => *policy == "rust",
                _ => false,
            };
            let n = count.parse::<usize>().unwrap_or(0);
            if !valid
                || !crate::flow::protocols::reviewed(target, policy)
                || n == 0
                || caller.is_empty()
                || target.is_empty()
                || !matches!(*variant, "both" | "default" | "curl")
                || !matches!(*name, "elephc" | "elephc_memoir" | "elephc_magician")
            {
                tcx.dcx().err(format!("invalid memory contract {row}"));
                continue;
            }
            if *name == krate.as_str() && (*variant == "both" || *variant == mode) {
                let key = fields[1..5].join("\t");
                if expected.insert(key, n).is_some() {
                    tcx.dcx().err("duplicate memory contract");
                }
            }
        }
        for (key, n) in self.rows {
            let reviewed = expected.remove(&key).unwrap_or_default();
            if n != reviewed {
                tcx.dcx().err(format!(
                    "[memoir-inventory] {key} observed {n}, reviewed {reviewed}"
                ));
            }
        }
        for key in expected.keys() {
            tcx.dcx().err(format!("[memoir-inventory] stale {key}"));
        }
    }
}
