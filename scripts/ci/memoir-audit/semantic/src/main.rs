//! Purpose: run the Memoir semantic pass inside a pinned rustc.
//! Called from: the isolated Cargo workspace wrapper.
//! Key details: production targets and the stable source gate never link rustc_private.
#![feature(rustc_private)]
extern crate rustc_driver;
extern crate rustc_hir;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_span;

use rustc_driver::{Callbacks, Compilation};
use rustc_hir::{
    Expr, ExprKind,
    def::DefKind,
    def_id::{DefId, LOCAL_CRATE},
    intravisit::{self, Visitor},
};
use rustc_middle::ty::{self, TyCtxt, TypeckResults};
use rustc_span::Span;
use std::process::ExitCode;

mod flow;
mod inventory;
mod providers;
struct Analysis;
struct Calls<'tcx, 'a> {
    inventory: &'a mut inventory::Inventory,
    owner: DefId,
    tcx: TyCtxt<'tcx>,
    types: &'tcx TypeckResults<'tcx>,
    magician: bool,
    count: usize,
    edges: Vec<DefId>,
}
impl<'tcx> Calls<'tcx, '_> {
    /// Match the resolved definition, independent of how the caller spelled it.
    fn check(&mut self, def: DefId, span: Span) {
        self.count += 1;
        let tcx = self.tcx;
        self.edges.push(def);
        self.inventory.function(tcx, self.owner, def, false);
        let origin = tcx.crate_name(def.krate);

        let native = matches!(origin.as_str(), "core" | "alloc" | "std" | "libc");
        if !native {
            return;
        }
        let item = tcx.item_name(def);
        let name = tcx.def_path_str(def);
        let boxed = name.contains("boxed::")
            && matches!(
                item.as_str(),
                "into_raw" | "from_raw" | "into_raw_with_allocator" | "from_raw_in" | "leak"
            );
        let forbidden = self.magician
            && (name.contains("::ptr::")
                && matches!(
                    item.as_str(),
                    "read"
                        | "write"
                        | "read_unaligned"
                        | "write_unaligned"
                        | "copy"
                        | "copy_nonoverlapping"
                        | "drop_in_place"
                        | "replace"
                        | "swap"
                        | "write_bytes"
                        | "read_volatile"
                        | "write_volatile"
                )
                || (name.contains("::vec::") || name.contains("::ffi::"))
                    && matches!(
                        item.as_str(),
                        "from_raw"
                            | "into_raw"
                            | "from_raw_parts"
                            | "from_raw_parts_in"
                            | "into_raw_parts"
                            | "into_raw_parts_with_alloc"
                            | "from_ptr"
                    )
                || name.contains("::mem::") && item.as_str() == "forget"
                || name.contains("::slice::")
                    && matches!(item.as_str(), "from_raw_parts" | "from_raw_parts_mut")
                || name.contains("::alloc::")
                    && matches!(item.as_str(), "alloc" | "dealloc" | "realloc" | "alloc_zeroed")
                || origin.as_str() == "libc"
                    && matches!(
                        item.as_str(),
                        "free" | "malloc" | "calloc" | "realloc" | "memmove" | "memcpy" | "memset" | "strdup"
                    ));
        if (boxed || forbidden)
            && matches!(tcx.crate_name(LOCAL_CRATE).as_str(), "elephc" | "elephc_magician")
        {
            tcx.dcx().span_err(
                span.source_callsite(),
                format!("[memoir-hir] {name} must be encapsulated by Memoir"),
            );
        }
    }
}
impl<'tcx> Visitor<'tcx> for Calls<'tcx, '_> {
    /// Visit expanded expressions, including local macros and UFCS function values.
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            ExprKind::AddrOf(rustc_hir::BorrowKind::Raw, ..) => {
                self.inventory.add(self.tcx, self.owner, "address", "raw")
            }
            ExprKind::InlineAsm(..) => self.inventory.add(self.tcx, self.owner, "asm", "inline"),
            ExprKind::Unary(rustc_hir::UnOp::Deref, base)
                if self.types.expr_ty_adjusted(base).is_raw_ptr() =>
            {
                self.inventory.add(self.tcx, self.owner, "deref", "raw")
            }
            ExprKind::Cast(base, _)
                if self.types.expr_ty(base).is_raw_ptr() || self.types.expr_ty(e).is_raw_ptr() =>
            {
                self.inventory.add(self.tcx, self.owner, "cast", "raw")
            }
            ExprKind::Call(func, _) => {
                let ty = self.types.expr_ty_adjusted(func);
                if matches!(ty.kind(), ty::FnPtr(..)) {
                    self.inventory.signature(
                        self.tcx,
                        self.owner,
                        ty.fn_sig(self.tcx).skip_binder(),
                        "callback",
                        false,
                    );
                }
            }
            ExprKind::Path(ref q) => {
                if let Some(def) = self.types.qpath_res(q, e.hir_id).opt_def_id() {
                    if matches!(self.tcx.def_kind(def), DefKind::Fn | DefKind::AssocFn) {
                        self.check(def, e.span)
                    }
                }
            }
            ExprKind::Closure(c) => self.edges.push(c.def_id.to_def_id()),
            ExprKind::MethodCall(..) => {
                if let Some(def) = self.types.type_dependent_def_id(e.hir_id) {
                    self.check(def, e.span)
                }
            }
            ExprKind::Assign(lhs, ..) | ExprKind::AssignOp(_, lhs, _) if self.magician => {
                let mut place = lhs;
                while let ExprKind::Field(inner, _) | ExprKind::Index(inner, ..) = place.kind {
                    place = inner;
                }
                if let ExprKind::Unary(rustc_hir::UnOp::Deref, base) = place.kind
                    && matches!(self.types.expr_ty_adjusted(base).kind(), ty::RawPtr(..))
                {
                    self.tcx.dcx().span_err(
                        lhs.span.source_callsite(),
                        "[memoir-pointer] direct raw pointer store outside Memoir",
                    );
                }
            }
            _ => (),
        }
        intravisit::walk_expr(self, e)
    }
}
impl Callbacks for Analysis {
    /// Run only once type checking and expansion are complete.
    fn after_analysis<'tcx>(
        &mut self,
        _: &rustc_interface::interface::Compiler,
        tcx: TyCtxt<'tcx>,
    ) -> Compilation {
        let name = tcx.crate_name(LOCAL_CRATE);
        if std::env::var_os("MEMOIR_PROVIDER").is_some() {
            providers::audit(tcx);
            if std::env::var_os("MEMOIR_BRIDGES").is_none() {
                return Compilation::Continue;
            }
        }
        let mut count = 0;
        let mut inventory = inventory::Inventory::default();
        let mut graph = std::collections::HashMap::new();
        for id in tcx.hir_body_owners() {
            if !matches!(
                tcx.def_kind(id),
                DefKind::Fn
                    | DefKind::AssocFn
                    | DefKind::Closure
                    | DefKind::Static { .. }
                    | DefKind::Const { .. }
                    | DefKind::AssocConst { .. }
            ) {
                continue;
            }
            if matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn) {
                inventory.function(tcx, id.to_def_id(), id.to_def_id(), true);
            }
            let mut v = Calls {
                inventory: &mut inventory,
                owner: id.to_def_id(),
                tcx,
                types: tcx.typeck(id),
                magician: name.as_str() == "elephc_magician",
                count: 0,
                edges: vec![],
            };
            v.visit_body(tcx.hir_body_owned_by(id));
            count += v.count;
            if matches!(
                tcx.def_kind(id),
                DefKind::Fn | DefKind::AssocFn | DefKind::Closure
            ) {
                graph.insert(id.to_def_id(), v.edges);
            }
        }
        if std::env::var_os("MEMOIR_BRIDGES").is_some()
            && !matches!(name.as_str(), "elephc" | "elephc_magician" | "elephc_memoir")
        {
            let checked: usize = graph.keys().map(|&id| providers::bridge_retirements(tcx, id)).sum();
            eprintln!("memoir-retirements {name} {} bodies, {checked} sites", graph.len());
            inventory.bridge(tcx);
            return Compilation::Continue;
        }
        inventory.finish(tcx);
        let bodies = flow::audit(tcx, graph);
        eprintln!("memoir-semantic {name}: {count} resolved paths, {bodies} MIR bodies");
        Compilation::Continue
    }
}
/// Cargo supplies the selected compiler as the first wrapper argument.
fn main() -> ExitCode {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    rustc_driver::catch_with_exit_code(|| rustc_driver::run_compiler(&args, &mut Analysis))
}
