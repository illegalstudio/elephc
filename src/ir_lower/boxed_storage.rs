//! Purpose:
//! Finds the scalar storages of a lowered body that receive a value of another type, so the body
//! can be lowered again with those storages boxed.
//!
//! Called from:
//! - `ir_lower::numeric_storage::lower_body`, after each lowering of a body.
//!
//! Key details:
//! - Two storages outlive the flow facts of one name: the symbol of an inline `static`, which the
//!   next call reads, and the cell that `$x = &$n` shares, which the other name reads. Code that
//!   was lowered before a store, or for another name, still expects the initial type, so a store
//!   of another type would be narrowed into it or read back as garbage.
//! - The answer comes from the emitted instructions, so it uses the types lowering really stores.
//!   An addition that can overflow is boxed (`int|float`) and therefore counts.
//! - A name is boxed for the whole body, together with every local that `=&` connects it to.
//! - A cell this frame does not own (a property, an array element, a typed by-reference
//!   parameter) or that belongs to a local declared with a type has a payload the body cannot
//!   change. Those keep their own store contract.

use std::collections::{HashMap, HashSet};

use crate::ir::{Function, Immediate, LocalKind, LocalSlotId, Op, ValueDef, ValueId};
use crate::names::is_generated_local_name;
use crate::span::Span;
use crate::types::PhpType;

use super::context::{LoweredValue, LoweringContext};

/// The locals of a lowered body whose stores do not fit their storage yet.
pub(super) struct MismatchedLocals {
    /// Locals that need boxed storage.
    pub(super) boxed: HashSet<String>,
    /// Names whose `++` or `--` must be checked, because their cell has to stay an integer.
    pub(super) integer_cells: HashSet<String>,
}

/// Returns the locals of the lowered body that need another storage or a check and do not have
/// it yet.
pub(super) fn mismatched_locals(ctx: &LoweringContext<'_, '_>) -> MismatchedLocals {
    let function = ctx.builder.function();
    let mut found = mismatched_aliases(function, &ctx.typed_locals);
    found.boxed.extend(mismatched_statics(function));
    found.boxed.retain(|name| {
        !ctx.boxed_storage_locals.contains(name) && !ctx.local_uses_global_storage(name)
    });
    found.integer_cells.retain(|name| {
        !ctx.integer_cell_locals.contains(name) && !ctx.local_uses_global_storage(name)
    });
    found
}

/// Returns whether `stored` needs another representation than the scalar storage `storage`.
fn mismatches(storage: &PhpType, stored: &PhpType) -> bool {
    let scalar = matches!(
        storage,
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str
            | PhpType::Void | PhpType::TaggedScalar
    );
    let boolean = |ty: &PhpType| matches!(ty, PhpType::Bool | PhpType::False);
    let nullable_int = *storage == PhpType::TaggedScalar && matches!(stored, PhpType::Int | PhpType::Void);
    scalar
        && storage != stored
        && *stored != PhpType::Never
        && !(boolean(storage) && boolean(stored))
        && !nullable_int
}

/// Returns the representation of a stored value.
fn stored_type(function: &Function, value: Option<&ValueId>) -> Option<PhpType> {
    function.value(*value?).map(|value| value.php_type.codegen_repr())
}

/// Returns the inline statics whose stores do not all have the type of their initializer.
fn mismatched_statics(function: &Function) -> HashSet<String> {
    let mut initial: HashMap<LocalSlotId, PhpType> = HashMap::new();
    let mut stores = Vec::new();
    for inst in &function.instructions {
        let Some(Immediate::LocalSlot(slot)) = inst.immediate else { continue };
        let Some(stored) = stored_type(function, inst.operands.first()) else { continue };
        match inst.op {
            Op::InitStaticLocal => { initial.insert(slot, stored); }
            Op::StoreStaticLocal => stores.push((slot, stored)),
            _ => {}
        }
    }
    stores
        .into_iter()
        .filter(|(slot, stored)| initial.get(slot).is_some_and(|storage| mismatches(storage, stored)))
        .filter_map(|(slot, _)| local_name(function, slot))
        .collect()
}

/// Returns the locals that `=&` connects to a scalar cell of this frame which a store through
/// any of its names gives another type.
///
/// A `++` through a name that is also bound to a cell with a fixed type does not box the group:
/// it is checked instead, so the name can be used for both.
fn mismatched_aliases(function: &Function, typed_locals: &HashSet<String>) -> MismatchedLocals {
    let mut edges = Vec::new();
    let mut borrowed: HashSet<String> = function
        .params
        .iter()
        .filter(|param| param.by_ref)
        .map(|param| param.name.clone())
        .chain(typed_locals.iter().cloned())
        .collect();
    let mut pending = Vec::new();
    for inst in &function.instructions {
        match (inst.op, &inst.immediate) {
            (Op::AliasLocalRefCell, Some(Immediate::LocalSlotPair { first, second })) => {
                edges.extend(local_name(function, *first).zip(local_name(function, *second)));
            }
            (
                Op::BindRefCellPtr | Op::AdoptRefCellPtr | Op::IterCurrentValueRef,
                Some(Immediate::LocalSlot(slot) | Immediate::LocalSlotPair { first: slot, .. }),
            ) => borrowed.extend(local_name(function, *slot)),
            (Op::StoreRefCell, Some(Immediate::LocalSlot(slot))) => {
                let mismatched = stored_type(function, inst.operands.first())
                    .is_some_and(|stored| mismatches(&inst.result_php_type.codegen_repr(), &stored));
                if mismatched {
                    let name = local_name(function, *slot);
                    pending.extend(name.map(|name| (name, stores_step(function, inst.operands.first()))));
                }
            }
            _ => {}
        }
    }
    // An alias of a borrowed cell is borrowed too. A store into a name that is only ever bound
    // to cells of other owners keeps their contract.
    loop {
        let before = borrowed.len();
        for (target, source) in &edges {
            if borrowed.contains(source) {
                borrowed.insert(target.clone());
            }
        }
        if borrowed.len() == before {
            break;
        }
    }
    let owned = |name: &String| !borrowed.contains(name);
    let mut boxed = HashSet::new();
    let mut integer_cells = HashSet::new();
    for (name, step) in pending {
        if boxed.contains(&name) {
            continue;
        }
        let checked = step && !owned(&name);
        let mut group = vec![name.clone()];
        let mut seen = HashSet::from([name.clone()]);
        while let Some(member) = group.pop() {
            for (target, source) in &edges {
                for (from, to) in [(target, source), (source, target)] {
                    if *from == member && seen.insert(to.clone()) {
                        group.push(to.clone());
                    }
                }
            }
        }
        // `$r = &$o->m()` may bind a borrowed cell on one path and a compiler temporary that
        // holds a plain result on another. The temporary follows the borrowed contract.
        if edges.iter().any(|(target, source)| {
            seen.contains(source)
                && owned(source)
                && (owned(target) || !is_generated_local_name(source))
        }) {
            if checked {
                integer_cells.insert(name);
            } else {
                boxed.extend(seen.into_iter().filter(|name| !is_generated_local_name(name)));
            }
        } else if checked && seen.iter().any(|name| typed_locals.contains(name)) {
            integer_cells.insert(name);
        }
    }
    MismatchedLocals { boxed, integer_cells }
}

/// Returns whether a stored value is the direct result of `++` or `--` on an integer.
fn stores_step(function: &Function, value: Option<&ValueId>) -> bool {
    let Some(ValueDef::Instruction { inst, .. }) =
        value.and_then(|value| function.value(*value)).map(|value| value.def)
    else {
        return false;
    };
    matches!(function.instructions[inst.as_raw() as usize].op, Op::ICheckedAdd | Op::ICheckedSub)
}

/// Returns the PHP name of a slot.
fn local_name(function: &Function, slot: LocalSlotId) -> Option<String> {
    let local = function.locals.get(slot.as_raw() as usize)?;
    matches!(local.kind, LocalKind::PhpLocal | LocalKind::StaticLocal)
        .then(|| local.name.clone())
        .flatten()
}

impl LoweringContext<'_, '_> {
    /// Returns whether a frame local named `name` must be boxed in the whole body.
    pub(super) fn needs_boxed_storage(&self, name: &str) -> bool {
        self.boxed_storage_locals.contains(name)
    }

    /// Returns whether `value` is the plain read of a local that an alias bound in a loop can
    /// have turned into a shared cell, whose owner the epilogue releases.
    pub(super) fn reads_loop_aliased_local(&self, value: LoweredValue) -> bool {
        self.builder.value_defining_instruction(value.value).is_some_and(|inst| {
            inst.op == Op::LoadLocal
                && matches!(inst.immediate, Some(Immediate::LocalSlot(slot))
                    if local_name(self.builder.function(), slot)
                        .is_some_and(|name| self.loop_aliased_locals.contains(&name)))
        })
    }

    /// Gives the boxed parameters their storage type before the body is lowered.
    ///
    /// The prologue boxes an incoming scalar whose frame slot is boxed, so the call keeps its
    /// ABI. A by-reference parameter addresses the caller's storage, which cannot change.
    pub(super) fn box_entry_parameters(&mut self) {
        let mut names: Vec<_> = self
            .builder
            .function()
            .params
            .iter()
            .filter(|param| !param.by_ref && self.boxed_storage_locals.contains(&param.name))
            .map(|param| param.name.clone())
            .collect();
        names.retain(|name| self.has_local_slot(name));
        for name in names {
            self.set_local_type(&name, PhpType::Mixed);
        }
    }

    /// Boxes a value whose representation has more than one word, or needs its own release,
    /// before it is stored in the symbol of a boxed inline `static`.
    ///
    /// The backend boxes the other types while it stores them.
    pub(super) fn box_value_for_static_symbol(
        &mut self,
        name: &str,
        value: LoweredValue,
        span: Option<Span>,
    ) -> LoweredValue {
        let boxed_static = self.local_kinds.get(name) == Some(&LocalKind::StaticLocal)
            && !self.local_uses_global_storage(name)
            && self.local_slots.get(name).is_some_and(|slot| {
                self.builder.local_php_type(*slot).codegen_repr() == PhpType::Mixed
            });
        let needs_box = matches!(
            self.builder.value_php_type(value.value).codegen_repr(),
            PhpType::Str | PhpType::TaggedScalar | PhpType::Callable
        );
        if boxed_static && needs_box {
            self.box_value_as_mixed(value, PhpType::Mixed, span)
        } else {
            value
        }
    }
}
