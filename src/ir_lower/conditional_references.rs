//! Purpose:
//! Finds the locals that only some paths bind with `=&` to a raw scalar cell, and gives them
//! boxed storage, so a read after the paths meet returns the value of the path that ran.
//!
//! Called from:
//! - `numeric_storage::lower_body` around the first lowering of a body.
//! - `LoweringContext` when it binds, reads or stores such a name.
//!
//! Key details:
//! - The backend tests at run time whether the name addresses a cell. The cell keeps its own type
//!   (an `int &` parameter owns it), so only the frame slot and the reads are `mixed`.
//! - One type must describe every cell the name can address. A name bound to cells of different
//!   types, or that owns a cell itself (`use (&$x)`), keeps the unboxed lowering.
//! - A name whose every path holds the type of the cell needs no box and keeps its raw slot.

use std::collections::{HashMap, HashSet};

use crate::parser::ast::{Stmt, StmtKind};
use crate::types::PhpType;

use super::context::LoweringContext;

/// The conditionally bound names of one body and what its first lowering learned about them.
#[derive(Default)]
pub(crate) struct ConditionalReferences {
    /// Names some path binds with `=&` while another skips the binding.
    names: HashSet<String>,
    /// The type of the cells each name joins, or `None` when no single raw scalar describes them.
    cells: HashMap<String, Option<PhpType>>,
    /// The types each name holds on a path that does not bind it.
    values: HashMap<String, Vec<PhpType>>,
    /// Names some path binds before anything gave them a value.
    unassigned: HashSet<String>,
    /// Names that create a cell of their own.
    own_cells: HashSet<String>,
    /// The names that are boxed in the current lowering, with the type of their cells.
    boxed: HashMap<String, PhpType>,
}

impl ConditionalReferences {
    /// Collects the conditionally bound names of `body`, without those another storage owns.
    pub(super) fn scan(body: &[Stmt]) -> Self {
        let mut names = HashSet::new();
        let mut owned_elsewhere = HashSet::new();
        super::integer_local_contracts::visit_statements(body, |stmt, conditional| {
            match &stmt.kind {
                StmtKind::RefAssign { target, .. }
                    if conditional && !crate::names::is_generated_local_name(target) =>
                {
                    names.insert(target.clone());
                }
                StmtKind::Global { vars } => owned_elsewhere.extend(vars.iter().cloned()),
                StmtKind::StaticVar { name, .. } => { owned_elsewhere.insert(name.clone()); }
                _ => {}
            }
        });
        names.retain(|name| !owned_elsewhere.contains(name));
        Self { names, ..Self::default() }
    }

    /// Records that `name` joins a cell that holds `cell`, and the type it held until then.
    pub(super) fn record_binding(&mut self, name: &str, cell: &PhpType, held: Option<&PhpType>) {
        if !self.names.contains(name) {
            return;
        }
        match held {
            Some(held) => self.record_value(name, held),
            None => { self.unassigned.insert(name.to_string()); }
        }
        let cell = cell.codegen_repr();
        let scalar = matches!(cell, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str);
        let cell = scalar.then_some(cell);
        self.cells.entry(name.to_string())
            .and_modify(|known| if *known != cell { *known = None; })
            .or_insert(cell);
    }

    /// Records that some path leaves a value of type `ty` in `name`.
    pub(super) fn record_value(&mut self, name: &str, ty: &PhpType) {
        if !self.names.contains(name) {
            return;
        }
        let ty = ty.codegen_repr();
        let values = self.values.entry(name.to_string()).or_default();
        if !values.contains(&ty) {
            values.push(ty);
        }
    }

    /// Returns whether bindings and values of `name` matter to this analysis.
    pub(super) fn tracks(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// Records that `name` creates a cell for its own value, whose type is that of its slot.
    pub(super) fn record_own_cell(&mut self, name: &str) {
        if self.names.contains(name) {
            self.own_cells.insert(name.to_string());
        }
    }

    /// Returns whether a path can leave `name` with a value its raw `cell` type does not describe.
    fn needs_box(&self, name: &str, cell: &PhpType) -> bool {
        self.unassigned.contains(name)
            || self.values.get(name).is_some_and(|values| values.iter().any(|ty| ty != cell))
    }

    /// Boxes the names the first lowering found bound to one type of raw scalar cell, and returns
    /// whether there are any, so that the body must be lowered again.
    fn box_discovered(&mut self, keeps_storage: impl Fn(&str) -> bool) -> bool {
        self.boxed = self.cells.iter()
            .filter_map(|(name, cell)| Some((name.clone(), cell.clone()?)))
            .filter(|(name, cell)| {
                !self.own_cells.contains(name) && self.needs_box(name, cell) && !keeps_storage(name)
            })
            .collect();
        !self.boxed.is_empty()
    }

    /// Unboxes the names whose boxed lowering made them create a cell of their own, and returns
    /// whether there are any, so that the body must be lowered again.
    fn unbox_own_cells(&mut self) -> bool {
        let boxed = self.boxed.len();
        self.boxed.retain(|name, _| !self.own_cells.contains(name));
        self.boxed.len() != boxed
    }

    /// Returns to the lowering without any box.
    fn unbox_all(&mut self) {
        self.boxed.clear();
    }

    /// Returns whether `name` has boxed storage because only some paths bind it.
    pub(super) fn is_boxed(&self, name: &str) -> bool {
        self.boxed.contains_key(name)
    }

    /// Returns the type of the raw cells the boxed `name` can address.
    pub(super) fn boxed_cell_type(&self, name: &str) -> Option<&PhpType> {
        self.boxed.get(name)
    }
}

/// Lowers `body` again with the names its first lowering found boxed, if there are any.
///
/// `lower` restores the checkpoint before the first lowering and lowers the body. Boxed storage
/// can reach a construct that refuses it or that gives the name a cell of its own. The body then
/// keeps the unboxed lowering, which the caller would have used without this pass.
pub(super) fn relower_boxed(
    ctx: &mut LoweringContext<'_, '_>, refusals: usize,
    lower: impl Fn(&mut LoweringContext<'_, '_>),
) {
    if !box_discovered(ctx) {
        return;
    }
    let unboxed_refusals = super::diagnostics::mark();
    loop {
        super::diagnostics::rollback_to(refusals);
        lower(ctx);
        if super::diagnostics::mark() > unboxed_refusals && !ctx.conditional_references.boxed.is_empty() {
            ctx.conditional_references.unbox_all();
        } else if !ctx.conditional_references.unbox_own_cells() {
            return;
        }
    }
}

/// Boxes the names the first lowering of a body found, and returns whether there are any.
///
/// A by-reference parameter or a global already lives in a cell of its own.
fn box_discovered(ctx: &mut LoweringContext<'_, '_>) -> bool {
    let mut references = std::mem::take(&mut ctx.conditional_references);
    let found = references.box_discovered(|name| {
        ctx.local_uses_global_storage(name)
            || ctx.builder.function().params.iter()
                .any(|param| param.name == name && (param.by_ref || param.variadic))
    });
    ctx.conditional_references = references;
    found
}

/// Widens the slots of boxed by-value parameters. The prologue boxes the incoming scalar.
pub(super) fn box_parameters(ctx: &mut LoweringContext<'_, '_>) {
    let names: Vec<_> = ctx.builder.function().params.iter()
        .map(|param| param.name.clone())
        .filter(|name| ctx.conditional_references.is_boxed(name))
        .collect();
    for name in names {
        ctx.set_local_type(&name, PhpType::Mixed);
    }
}
