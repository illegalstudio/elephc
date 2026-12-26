//! Purpose:
//! Finds loop-carried numeric slots whose first lowered read would truncate a promoted float.
//!
//! Called from:
//! - `function::lower_body_into_function` before ownership finalization.
//!
//! Key details:
//! - A checked arithmetic store can carry a float around a backedge despite an integer entry seed.
//! - Discovery changes no instructions; replay emits ordinary Mixed reads and preserves PHP tags.
//! - A counter whose checked seed (`$j = $i + 1`) was proven integer replays with that seed
//!   recorded as `int` (`LoweringContext::int_seed_bindings`), like an ordinary `$j = 0` seed.

use std::collections::{HashMap, HashSet};

use crate::ir::{BlockId, Function, Immediate, InstId, IrType, LocalKind, LocalSlotId,
    MixedNumericOp, Op, RuntimeCallTarget, RuntimeFnId, ValueDef, ValueId};
use crate::parser::ast::Stmt;
use crate::types::PhpType;
use super::context::{LoweringContext, LoweringSnapshot};

mod cycles;

/// Returns private numeric names with cyclic reads or unmodeled exceptional continuation.
fn loop_carried(ctx: &LoweringContext<'_, '_>) -> HashMap<String, HashSet<usize>> {
    let function = ctx.builder.function();
    // Explicit CFG edges omit throws into handlers. Widen conservatively in functions
    // with handlers, including a loop whose body always reaches its backedge via catch.
    let exceptional = function.instructions.iter().any(|inst| matches!(inst.op,
        Op::TryPushHandler | Op::CatchBind | Op::FinallyEnter));
    let cyclic_blocks: HashSet<_> = if exceptional {
        function.blocks.iter().map(|block| block.id).collect()
    } else {
        let edges: Vec<Vec<usize>> = function.blocks.iter().map(|block| {
            block.terminator.as_ref().map(crate::ir_passes::successors)
                .unwrap_or_default().into_iter().map(|id| id.as_raw() as usize).collect()
        }).collect();
        cycles::cyclic_blocks(&edges).into_iter()
            .map(|index| BlockId::from_raw(index as u32)).collect()
    };
    let mut local_writers: HashMap<LocalSlotId, Vec<ValueId>> = HashMap::new();
    for inst in &function.instructions {
        if inst.op == Op::StoreLocal {
            if let (Some(Immediate::LocalSlot(slot)), Some(&source)) = (&inst.immediate, inst.operands.first()) {
                local_writers.entry(*slot).or_default().push(source);
            }
        }
    }
    let mut writers = HashSet::new();
    for block in &function.blocks {
        if !cyclic_blocks.contains(&block.id) { continue; }
        for &id in &block.instructions {
            let inst = &function.instructions[id.as_raw() as usize];
            if inst.op != Op::StoreLocal { continue; }
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else { continue; };
            if inst.operands.first().is_some_and(|&value| numeric_writer(function, &local_writers, value)) {
                writers.insert(slot);
            }
        }
    }
    if writers.is_empty() { return HashMap::new(); }
    let mut narrow = HashSet::new();
    for block in &function.blocks {
        let loads: Vec<_> = block.instructions.iter().filter_map(|id| {
            let inst = &function.instructions[id.as_raw() as usize];
            if inst.op != Op::LoadLocal || !matches!(inst.result_type, IrType::I64 | IrType::F64) {
                return None;
            }
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else { return None; };
            writers.contains(&slot).then_some(slot)
        }).collect();
        if loads.is_empty() || !cyclic_blocks.contains(&block.id) {
            continue;
        }
        narrow.extend(loads);
    }
    let mut bindings: HashMap<String, HashSet<usize>> = HashMap::new();
    for local in &function.locals {
        if !narrow.contains(&local.id) || local.kind != LocalKind::PhpLocal
            || local.php_type.codegen_repr() != PhpType::Mixed
        { continue; }
        let Some((name, ordinal)) = binding(ctx, local.id) else { continue; };
        if !ctx.is_ref_bound_local(&name) && !ctx.local_uses_global_storage(&name) {
            bindings.entry(name).or_default().insert(ordinal);
        }
    }
    bindings
}

/// Follows assignment ownership wrappers to arithmetic that can promote to a PHP float.
fn numeric_writer(function: &Function, writers: &HashMap<LocalSlotId, Vec<ValueId>>, value: ValueId) -> bool {
    let mut pending = vec![value];
    let mut seen = HashSet::new();
    while let Some(value) = pending.pop() {
        if !seen.insert(value) { continue; }
        let Some(ValueDef::Instruction { inst, .. }) = function.value(value).map(|value| value.def) else {
            continue;
        };
        let inst = &function.instructions[inst.as_raw() as usize];
        match inst.op {
            Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul | Op::ICheckedPow
                | Op::MixedNumericBinop | Op::MixedMinMax | Op::StrIncDec => return true,
            Op::Acquire | Op::MixedClone | Op::Move | Op::Borrow | Op::EnsureOwned => {
                pending.extend(inst.operands.first().copied());
            }
            Op::LoadLocal => {
                let Some(Immediate::LocalSlot(slot)) = inst.immediate else { continue; };
                pending.extend(writers.get(&slot).into_iter().flatten().copied());
            }
            _ => {}
        }
    }
    false
}

/// Lowers a body until every `static` is read with a type its later stores respect.
///
/// The next call enters with whatever the last one stored, so a static that some store gives
/// another representation is boxed from its declaration and the whole body is lowered again,
/// numeric replays included: those can change the type a static receives. The boxed set only
/// grows and is bounded by the statics of the body.
pub(crate) fn lower_body(
    ctx: &mut LoweringContext<'_, '_>,
    body: &[Stmt],
) {
    ctx.conditional_local_declarations =
        super::integer_local_contracts::conditional_declarations(body);
    box_referenced_parameters(ctx);
    let checkpoint = ctx.snapshot();
    lower_body_storage(ctx, body, &checkpoint);
    while box_retyped_static_locals(ctx) {
        ctx.restore(checkpoint.clone());
        ctx.int_seed_bindings.clear();
        lower_body_storage(ctx, body, &checkpoint);
    }
    super::static_rebinds::refuse_unsound(ctx);
}

/// Gives `Mixed` storage, from entry, to the parameters the checker found retyped through a
/// reference (`Checker::share_local_cell`). The prologue boxes the incoming scalar.
fn box_referenced_parameters(ctx: &mut LoweringContext<'_, '_>) {
    let names: Vec<_> = ctx.builder.function().params.iter()
        .filter(|param| !param.by_ref && !param.variadic)
        .map(|param| param.name.clone())
        .filter(|name| ctx.string_incdec_locals.contains(
            &crate::types::checker::referenced_locals::boxed_parameter_key(
                &ctx.loop_storage_scope, name)))
        .collect();
    for name in names {
        let Some(slot) = ctx.local_slots.get(&name).copied() else { continue; };
        let binding = ctx.local_binding_ordinal(&name, Some(slot));
        ctx.final_mixed_locals.entry(name.clone()).or_default().insert(binding);
        ctx.builder.widen_local_storage_type(slot, PhpType::Mixed);
        ctx.set_local_type(&name, PhpType::Mixed);
    }
}

/// Replays numeric loop reads and admitted closure calls against their final Mixed storage.
///
/// The proof is sealed from the discovery pass, whose entry seeds are still the
/// proven `I64`/`F64` types. Replaying must not re-seed those locals from the Mixed
/// label it is about to force. Parameter and reference cases keep descriptor calls;
/// by-value parameters can separately acquire Mixed frame storage through their prologue.
fn lower_body_storage(
    ctx: &mut LoweringContext<'_, '_>,
    body: &[Stmt],
    checkpoint: &LoweringSnapshot,
) {
    lower_stmts(ctx, body);
    // A later use can require a boxed payload in the persistent cell of a `static` after
    // earlier stores already chose its narrow one. Lower again with every such cell boxed from
    // its declaration; the set only grows, and is bounded by the statics of the body.
    // Learning that a typed parameter addresses a cell changes which stores box it, so the
    // boxed set starts over then; that can happen once per static at most.
    let (mut boxed_cells, mut typed_cells) = (0, 0);
    loop {
        box_retyped_static_cells(ctx);
        if ctx.typed_static_cells.len() > typed_cells {
            typed_cells = ctx.typed_static_cells.len();
            boxed_cells = 0;
            if ctx.boxed_static_cells.is_empty() {
                break;
            }
            ctx.boxed_static_cells.clear();
        } else if ctx.boxed_static_cells.len() > boxed_cells {
            boxed_cells = ctx.boxed_static_cells.len();
        } else {
            break;
        }
        ctx.restore(checkpoint.clone());
        lower_stmts(ctx, body);
    }
    let mut conflicts: Vec<_> = ctx.typed_static_cells.iter()
        .filter(|(name, _)| ctx.boxed_static_cells.contains(*name)).collect();
    conflicts.sort();
    for (name, span) in conflicts {
        super::diagnostics::refuse(*span, &format!(
            "Static ${name} cannot be bound to a typed by-reference parameter here: another use \
             in this body stores or references it as `mixed`. Declare the parameter `mixed`, or \
             pass a separate variable and assign it back",
        ));
    }
    let scalar_force = loop_carried(ctx);
    let sites = ctx.numeric_closure_sites.clone();
    let tracked = ctx.numeric_tracked_locals.clone();
    let params = ctx
        .builder
        .function()
        .params
        .iter()
        .map(|param| param.name.clone())
        .collect::<HashSet<_>>();
    let mut force = scalar_force.clone();
    let mut suppress = false;
    for name in &tracked {
        if !narrow_load_of_mixed_slot(ctx, name) {
            continue;
        }
        if params.contains(name) || ctx.is_ref_bound_local(name) {
            suppress = true;
        } else {
            let binding = ctx.local_binding_ordinal(name, ctx.local_slots.get(name).copied());
            force.entry(name.clone()).or_default().insert(binding);
        }
    }
    if tracked.iter().any(|name| ctx.is_ref_bound_local(name)) {
        suppress = true;
    }
    if !suppress && force.is_empty() {
        return;
    }
    let mut final_force = if suppress { scalar_force } else { force };
    let mut int_seeds: HashMap<String, HashSet<usize>> = HashMap::new();
    ctx.restore(checkpoint.clone());
    replay(ctx, body, &sites, suppress, &final_force, &int_seeds);
    // Every trial sees all not-yet-proven recurrences widened. A promoted float bound
    // cannot masquerade as integer. Removing proven constraints can expose a copied
    // counter's integer seed or a surrounding loop, so repeat to a bounded fixed point.
    // A counter proven only together with its checked seed (`$j = $i + 1`) also needs that
    // seed recorded as `int`, or its first store would type every read of the counter `mixed`.
    for _ in 0..16 {
        let calls = readonly_calls(ctx);
        let proven = crate::ir_passes::prove_integer_slots(ctx.builder.function(), ctx.data, &calls);
        let seeded: Vec<_> = proven.seeded.iter().filter_map(|&slot| binding(ctx, slot)).collect();
        let safe_bindings: Vec<_> = proven.slots.into_iter().filter_map(|slot| binding(ctx, slot)).collect();
        let mut changed = false;
        for (name, ordinal) in safe_bindings {
            if let Some(bindings) = final_force.get_mut(&name) {
                changed |= bindings.remove(&ordinal);
            }
        }
        for (name, ordinal) in seeded {
            changed |= int_seeds.entry(name).or_default().insert(ordinal);
        }
        if !changed { break; }
        ctx.restore(checkpoint.clone());
        replay(ctx, body, &sites, suppress, &final_force, &int_seeds);
    }
}

/// Returns whether a lowered value is checked or mixed integer arithmetic, the seed shape the
/// storage proof accepts (`bounded_mixed_counter::CounterProof::accept_seed`), possibly behind
/// the acquire, clone, move or borrow an assignment adds.
pub(crate) fn is_checked_int_seed(ctx: &LoweringContext<'_, '_>, mut value: ValueId) -> bool {
    let function = ctx.builder.function();
    for _ in 0..8 {
        let Some(ValueDef::Instruction { inst, .. }) = function.value(value).map(|value| value.def) else {
            return false;
        };
        let inst = &function.instructions[inst.as_raw() as usize];
        match inst.op {
            Op::Acquire | Op::MixedClone | Op::Move | Op::Borrow if inst.immediate.is_none() => {
                let Some(&source) = inst.operands.first() else {
                    return false;
                };
                value = source;
            }
            Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul => return true,
            Op::MixedNumericBinop => {
                return matches!(inst.immediate, Some(Immediate::MixedNumericOp(
                    MixedNumericOp::Add | MixedNumericOp::Sub | MixedNumericOp::Mul)));
            }
            _ => return false,
        }
    }
    false
}

/// Records the static cells some store gave a payload their narrow type cannot describe.
///
/// Element writes and mutating builtins publish a converted container straight into the cell,
/// so the emitted stores are the one place that shows every payload it receives. They are
/// compared with the type the declaration bound, which is how the next call reads the cell;
/// the local's own slot may already have followed the conversion. Integer
/// arithmetic narrowed for a typed parameter is the exception (`LoweringContext::store_local`).
fn box_retyped_static_cells(ctx: &mut LoweringContext<'_, '_>) {
    let function = ctx.builder.function();
    let cells: HashMap<_, _> = function.instructions.iter()
        .filter(|inst| inst.op == Op::PromoteLocalRefCell && !inst.operands.is_empty())
        .filter_map(|inst| match inst.immediate {
            Some(Immediate::LocalSlotPair { first, .. }) => {
                Some((first, inst.result_php_type.codegen_repr()))
            }
            _ => None,
        })
        .collect();
    let cell_types: HashMap<String, PhpType> = cells.iter().filter_map(|(slot, ty)| {
        Some((function.locals[slot.as_raw() as usize].name.clone()?, ty.clone()))
    }).collect();
    let (mut retyped, mut alias_stores) = (Vec::new(), Vec::new());
    for inst in function.instructions.iter().filter(|inst| inst.op == Op::StoreRefCell) {
        let (Some(Immediate::LocalSlot(slot)), Some(&value)) = (&inst.immediate, inst.operands.first())
        else {
            continue;
        };
        let local = &function.locals[slot.as_raw() as usize];
        let stored = function.value(value).map(|value| value.php_type.codegen_repr());
        let Some(name) = local.name.as_ref() else { continue; };
        let Some(cell) = cells.get(slot) else {
            if let Some(stored) = stored {
                alias_stores.push((name.clone(), stored));
            }
            continue;
        };
        if *cell != PhpType::Mixed && stored.as_ref() != Some(cell)
            && !(*cell == PhpType::Int && ctx.typed_static_cells.contains_key(name))
        {
            retyped.push(name.clone());
        }
    }
    ctx.boxed_static_cells.extend(retyped);
    // An alias has a slot of its own, so its stores name the static only through the alias map.
    for (alias, stored) in alias_stores {
        for name in ctx.static_cells_named(&alias) {
            if let Some(cell) = cell_types.get(&name) {
                ctx.record_static_alias_store(&alias, cell, &stored);
            }
        }
    }
}

/// Records the plain statics whose storage no longer matches their initializer's type, and
/// returns whether there was a new one.
///
/// Both the stored values and the slot's final type are compared with the declaration: a
/// store shows a type the slot may since have left, and an in-place container conversion
/// retypes the slot without a store.
fn box_retyped_static_locals(ctx: &mut LoweringContext<'_, '_>) -> bool {
    let function = ctx.builder.function();
    if !function.locals.iter().any(|local| local.kind == LocalKind::StaticLocal) {
        return false;
    }
    let written = |op: Op| function.instructions.iter().filter_map(move |inst| {
        let (true, Some(Immediate::LocalSlot(slot)), Some(&value)) =
            (inst.op == op, &inst.immediate, inst.operands.first()) else { return None; };
        Some((*slot, function.value(value)?.php_type.codegen_repr()))
    });
    let mut declared = HashMap::new();
    let mut observed: Vec<_> = written(Op::StoreStaticLocal).collect();
    for (slot, initial) in written(Op::InitStaticLocal) {
        let local = &function.locals[slot.as_raw() as usize];
        if local.kind == LocalKind::StaticLocal && !matches!(initial, PhpType::Void | PhpType::Mixed) {
            observed.push((slot, local.php_type.codegen_repr()));
            declared.insert(slot, initial);
        }
    }
    let retyped: Vec<_> = observed.into_iter().filter_map(|(slot, stored)| {
        if stored == *declared.get(&slot)? { return None; }
        function.locals[slot.as_raw() as usize].name.clone()
    }).collect();
    let known = ctx.boxed_static_locals.len();
    ctx.boxed_static_locals.extend(retyped);
    ctx.boxed_static_locals.len() > known
}

/// Replays one body with a binding-scoped storage contract and the original call-site proofs.
///
/// `int_seeds` names the counters whose checked seed the previous trial proved integer.
fn replay(
    ctx: &mut LoweringContext<'_, '_>, body: &[Stmt], sites: &HashSet<crate::span::Span>,
    suppress: bool, force: &HashMap<String, HashSet<usize>>,
    int_seeds: &HashMap<String, HashSet<usize>>,
) {
    ctx.numeric_proof_sealed = true;
    ctx.int_seed_bindings = int_seeds.clone();
    if !suppress {
        ctx.numeric_closure_sites = sites.clone();
    }
    for (name, bindings) in force {
        ctx.final_mixed_locals.entry(name.clone()).or_default().extend(bindings);
    }
    // Parameters already have slots at the checkpoint. Their prologue boxes an incoming
    // scalar when its final frame representation is Mixed, without changing the call ABI.
    let mut entry_names: Vec<_> = ctx.final_mixed_locals.keys().cloned().collect();
    entry_names.sort();
    for name in entry_names {
        if ctx.has_local_slot(&name) && ctx.is_final_mixed_local(&name) {
            ctx.set_local_type(&name, PhpType::Mixed);
        }
    }
    lower_stmts(ctx, body);
}

/// Resolves a physical storage epoch even after unset removed its active name binding.
fn binding(ctx: &LoweringContext<'_, '_>, slot: LocalSlotId) -> Option<(String, usize)> {
    let local = ctx.builder.function().locals.get(slot.as_raw() as usize)?;
    let name = ctx.local_slots.iter().find(|(_, candidate)| **candidate == slot)
        .map(|(name, _)| name.as_str()).or_else(|| local.name.as_deref().map(|name| {
            name.strip_suffix("#cow").unwrap_or(name)
        }))?;
    Some((name.to_owned(), ctx.local_binding_ordinal(name, Some(slot))))
}

/// Identifies call positions that copy scalar values rather than alias their originating slot.
fn readonly_calls(ctx: &LoweringContext<'_, '_>) -> HashMap<InstId, HashSet<usize>> {
    let function = ctx.builder.function();
    function.instructions.iter().enumerate().filter_map(|(index, inst)| {
        let parameters = match (inst.op, &inst.immediate) {
            (Op::Call, Some(Immediate::Data(target))) => {
                let name = ctx.data.function_names.get(target.as_raw() as usize)?;
                let signature = ctx.functions.get(name)?;
                if signature.variadic.is_some() || inst.operands.len() != signature.params.len() {
                    return None;
                }
                signature.ref_params.clone()
            }
            (Op::MethodCall, Some(Immediate::Data(target))) => {
                let receiver = *inst.operands.first()?;
                let PhpType::Object(class_name) = ctx.builder.value_php_type(receiver) else {
                    return None;
                };
                let class = ctx.classes.get(class_name.trim_start_matches('\\'))?;
                let method = ctx.data.strings.get(target.as_raw() as usize)?;
                // Exact final user targets share lowering's ordinary method argument ABI.
                // Dynamic receivers, intrinsics and source adapters remain conservative.
                if class.is_internal || !(class.is_final
                    || class.final_methods.contains(&crate::names::php_symbol_key(method)))
                { return None; }
                let signature = super::expr::method_signature(ctx, receiver, method)?;
                if signature.variadic.is_some() || signature.by_ref_return || signature.is_generator
                    || signature.ref_params.len() != signature.params.len()
                    || inst.operands.len() != signature.params.len() + 1
                { return None; }
                // The receiver is never a scalar candidate. Account for its hidden position
                // without admitting it as an ordinary by-value argument to this proof.
                let mut parameters = vec![true];
                parameters.extend(signature.ref_params);
                parameters
            }
            (Op::RuntimeCall, Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(target)))) => {
                let definition = crate::builtins::registry::lookup(target.as_eir())?;
                if !definition.spec.semantics.runtime_functions.contains(*target) { return None; }
                if definition.variadic.is_some() {
                    // array_push keeps individual by-value variadic operands in EIR;
                    // its first operand alone is a by-reference receiver address.
                    if *target != RuntimeFnId::ArrayPush
                        || definition.ref_params.len() != definition.params.len()
                    { return None; }
                    let regular = definition.params.len().checked_sub(1)?;
                    if inst.operands.len() < regular { return None; }
                    let mut parameters = definition.ref_params[..regular].to_vec();
                    parameters.resize(inst.operands.len(), *definition.ref_params.last()?);
                    parameters
                } else {
                    if inst.operands.len() != definition.params.len() { return None; }
                    definition.ref_params.clone()
                }
            }
            _ => return None,
        };
        let positions = parameters.iter().enumerate()
            .filter_map(|(index, by_ref)| (!by_ref).then_some(index)).collect();
        Some((InstId::from_raw(index as u32), positions))
    }).collect()
}

/// Lowers each statement in source order.
fn lower_stmts(ctx: &mut LoweringContext<'_, '_>, body: &[Stmt]) {
    for stmt in body {
        crate::ir_lower::stmt::lower_stmt(ctx, stmt);
    }
}

/// Reports a load whose result type is narrower than the slot's final Mixed storage.
fn narrow_load_of_mixed_slot(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    let Some(slot) = ctx.local_slots.get(name).copied() else {
        return false;
    };
    if ctx.builder.local_php_type(slot).codegen_repr() != PhpType::Mixed {
        return false;
    }
    ctx.builder.function().instructions.iter().any(|inst| {
        inst.op == Op::LoadLocal
            && matches!(inst.immediate, Some(Immediate::LocalSlot(loaded)) if loaded == slot)
            && inst.result_php_type.codegen_repr() != PhpType::Mixed
    })
}
