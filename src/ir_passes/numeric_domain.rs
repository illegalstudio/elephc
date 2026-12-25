//! Purpose:
//! Proves that an EIR value graph can contain only PHP integers or floats.
//!
//! Called from:
//! - `codegen::stack_numeric` before frame selection and scalar retirement.
//! - `ir_passes::concat_reset` before treating numeric updates as scratch-inert.
//! - `ir_passes::buffer_access::numeric` before treating numeric boxes as buffer-preserving.
//!
//! Key details:
//! - Every local writer participates in the proof, including seeds and loop backedges.
//! - Calls, parameters with unknown tags, references and nonnumeric values fail closed, and so
//!   does a slot that a load can read after an eval or include rebinds it.
//! - Immutable slot access facts and definitive rejections are shared across queries.

use std::collections::{HashMap, HashSet};
use crate::ir::{BlockId, Function, Immediate, IrHeapKind, IrType, LocalKind, LocalSlotId, Op, ValueId};
use crate::types::PhpType;
use crate::ir::MixedNumericOp;

/// Accepts only the three arithmetic operations with exact integer overflow-to-float semantics.
pub(crate) fn mixed(inst: &crate::ir::Instruction) -> bool {
    inst.op == Op::MixedNumericBinop && matches!(inst.immediate,
        Some(Immediate::MixedNumericOp(MixedNumericOp::Add | MixedNumericOp::Sub | MixedNumericOp::Mul)))
}

/// Recognizes a `min()`/`max()` selection, which copies one operand's tag and payload.
///
/// With only numeric operands the winner is an integer or a float, so the result stays inside
/// the numeric domain and the selection only observes its operands.
pub(crate) fn min_max(inst: &crate::ir::Instruction) -> bool {
    inst.op == Op::MixedMinMax && matches!(inst.immediate,
        Some(Immediate::I64(rule)) if crate::ir::MinMaxRule::from_immediate(rule)
            .is_some_and(|rule| rule.accepts_operand_count(inst.operands.len())))
}

/// Recognizes only the two unary steps whose numeric semantics are checked addition.
pub(crate) fn increment(inst: &crate::ir::Instruction) -> bool {
    inst.op == Op::StrIncDec && matches!(inst.immediate, Some(Immediate::I64(-1 | 1)))
}

/// Recognizes ordered numeric predicates whose unordered floating-point result is false.
pub(crate) fn comparison(inst: &crate::ir::Instruction) -> bool {
    use crate::ir::CmpPredicate::{Slt, Sle, Sgt, Sge};
    inst.op == Op::PhpRelCmp && matches!(inst.immediate, Some(Immediate::CmpPredicate(Slt | Sle | Sgt | Sge)))
}

/// Recognizes strict identity, which compares numeric tags and then their exact payloads.
pub(crate) fn identity(inst: &crate::ir::Instruction) -> bool {
    matches!(inst.op, Op::StrictEq | Op::StrictNotEq) && inst.operands.len() == 2
}

/// Checks a closed numeric graph, constructing dominance only for otherwise numeric private slots.
/// Local cycles are accepted inductively only after every writer and dominating seed passes.
pub(crate) fn inputs(function: &Function, values: &[ValueId]) -> bool {
    NumericInputs::new(function).query(values, false)
}

/// Retains completed numeric facts for one immutably borrowed function.
/// Provisional cycle facts stay private until the entire conjunctive query succeeds.
pub(crate) struct NumericInputs<'a> {
    function: &'a Function,
    enabled: bool,
    proven: HashSet<ValueId>,
    rejected: HashSet<ValueId>,
    working: HashMap<ValueId, bool>,
    locals: NumericLocals,
}

/// Cached local facts; positive cycle assumptions are committed only after a whole query passes.
#[derive(Default)]
struct NumericLocals {
    proven: HashSet<LocalSlotId>,
    rejected: HashSet<LocalSlotId>,
    working: HashSet<LocalSlotId>,
    accesses: Option<Vec<LocalAccess>>,
    escaping: Option<HashSet<LocalSlotId>>,
    dominance: Option<crate::ir_passes::DominanceInfo>,
    /// Positions of the instructions that can rebind a named local behind the slot's back.
    scope_writers: Option<Vec<(BlockId, usize)>>,
}

/// One slot's immutable writers, forbidden operations and live CFG access positions.
#[derive(Default)]
struct LocalAccess {
    forbidden: bool,
    writers: Vec<ValueId>,
    stores: Vec<(BlockId, usize)>,
    loads: Vec<(BlockId, usize)>,
}

impl<'a> NumericInputs<'a> {
    /// Binds all cached facts to an immutable function and its handler policy.
    pub(crate) fn new(function: &'a Function) -> Self {
        #[cfg(test)]
        INPUTS_CREATED.with(|created| created.set(created.get() + 1));
        let enabled = !function.instructions.iter().any(|inst| matches!(inst.op,
            Op::TryPushHandler | Op::CatchBind | Op::FinallyEnter));
        Self { function, enabled, proven: HashSet::new(), rejected: HashSet::new(),
            working: HashMap::new(), locals: NumericLocals::default() }
    }

    /// Publishes only complete successes and definitive failures, never provisional facts.
    pub(crate) fn prove(&mut self, values: &[ValueId]) -> bool {
        self.query(values, true)
    }

    /// Avoids retaining a second value set when the caller needs only one query.
    fn query(&mut self, values: &[ValueId], retain: bool) -> bool {
        self.working.clear();
        self.locals.working.clear();
        if !self.enabled { return false; }
        let mut slots = HashSet::new();
        let safe = values.iter().all(|&value| numeric(
            self.function, value, &mut slots, &mut self.locals, &self.proven, &self.rejected, &mut self.working,
        ));
        if safe && retain {
            self.proven.extend(self.working.iter().filter_map(|(&value, &safe)| safe.then_some(value)));
            self.locals.proven.extend(self.locals.working.drain());
        }
        self.rejected.extend(self.working.iter().filter_map(|(&value, &safe)| (!safe).then_some(value)));
        self.working.clear();
        self.locals.working.clear();
        safe
    }

    /// Freezes complete facts for codegen after the function's frame proof is finished.
    pub(crate) fn into_proven_values(self) -> HashSet<ValueId> {
        self.proven
    }
}

/// Shares value decisions within one conjunctive proof, avoiding exponential shared-DAG walks.
///
/// Local cycles may provisionally succeed while their writers are visited. Every writer
/// must succeed for the whole proof to pass; provisional successes never escape a failed query.
fn numeric(function: &Function, value: ValueId, slots: &mut HashSet<LocalSlotId>, locals: &mut NumericLocals, proven: &HashSet<ValueId>, rejected: &HashSet<ValueId>, known: &mut HashMap<ValueId, bool>) -> bool {
    if proven.contains(&value) { return true; }
    if rejected.contains(&value) { return false; }
    if let Some(&safe) = known.get(&value) { return safe; }
    let safe = numeric_uncached(function, value, slots, locals, proven, rejected, known);
    known.insert(value, safe);
    safe
}

/// Requires scalar metadata or a boxed value whose complete origin is numeric.
fn numeric_uncached(function: &Function, value: ValueId, slots: &mut HashSet<LocalSlotId>, locals: &mut NumericLocals, proven: &HashSet<ValueId>, rejected: &HashSet<ValueId>, known: &mut HashMap<ValueId, bool>) -> bool {
    let Some(metadata) = function.value(value) else { return false; };
    if matches!((&metadata.ir_type, &metadata.php_type),
        (IrType::I64, PhpType::Int) | (IrType::F64, PhpType::Float))
    {
        return true;
    }
    if metadata.ir_type != IrType::Heap(IrHeapKind::Mixed)
        || metadata.php_type.codegen_repr() != PhpType::Mixed
    {
        return false;
    }
    let Some(inst) = super::rewrite::defining_instruction(function, value) else { return false; };
    match inst.op {
        Op::Acquire | Op::MixedClone | Op::Move | Op::Borrow | Op::EnsureOwned | Op::MixedBox => {
            inst.operands.first().is_some_and(|&value| numeric(function, value, slots, locals, proven, rejected, known))
        }
        Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul => {
            inst.operands.len() == 2 && inst.operands.iter().all(|&value| numeric(function, value, slots, locals, proven, rejected, known))
        }
        Op::MixedNumericBinop if mixed(inst) => {
            inst.operands.len() == 2 && inst.operands.iter().all(|&value| numeric(function, value, slots, locals, proven, rejected, known))
        }
        Op::MixedMinMax if min_max(inst) => {
            inst.operands.iter().all(|&value| numeric(function, value, slots, locals, proven, rejected, known))
        }
        Op::StrIncDec if increment(inst) => {
            inst.operands.len() == 1 && numeric(function, inst.operands[0], slots, locals, proven, rejected, known)
        }
        Op::LoadLocal => {
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else { return false; };
            let Some(local) = function.locals.get(slot.as_raw() as usize) else { return false; };
            if local.kind != LocalKind::PhpLocal || (slot.as_raw() as usize) < function.params.len() {
                return false;
            }
            if locals.rejected.contains(&slot) { return false; }
            // Active and working slots are optimistic cycle facts, private to this query.
            if locals.proven.contains(&slot) || locals.working.contains(&slot) || slots.contains(&slot) {
                return true;
            }
            #[cfg(test)]
            SLOT_VALIDATIONS.with(|checks| checks.set(checks.get() + 1));
            if locals.escaping.get_or_insert_with(|| crate::ir_passes::address_escaping_slots(function)).contains(&slot) {
                locals.rejected.insert(slot);
                return false;
            }
            let access = &locals.accesses.get_or_insert_with(|| local_accesses(function))[slot.as_raw() as usize];
            if access.forbidden {
                locals.rejected.insert(slot);
                return false;
            }
            let scope_writers = locals.scope_writers.get_or_insert_with(|| scope_writer_positions(function));
            if !scope_writers.is_empty() && scope_write_reaches_load(function, access, scope_writers) {
                locals.rejected.insert(slot);
                return false;
            }
            let writers = access.writers.clone();
            slots.insert(slot);
            let safe = !writers.is_empty() && writers.iter().all(|&value| {
                numeric(function, value, slots, locals, proven, rejected, known)
            }) && initialized(&locals.accesses.as_ref().unwrap()[slot.as_raw() as usize], locals.dominance.get_or_insert_with(|| {
                crate::ir_passes::compute_dominance(function)
            }));
            slots.remove(&slot);
            if safe { locals.working.insert(slot); }
            else {
                // Failure with optimistic cycle assumptions is definitive for this immutable function.
                locals.rejected.insert(slot);
            }
            safe
        }
        _ => false,
    }
}

/// Lists the instructions that can rebind a named local with no `store_local` in this function.
///
/// `eval('$k = "s";')` (and a dynamic `eval($code)`, a profiled language-construct call)
/// writes the caller's variables through its scope, so a slot whose only visible writer is
/// `$k = 1` can hold a string after one. Other language constructs (`exit`, `die`, `print`,
/// `isset`, ...) never touch the frame and keep the proof.
fn scope_writer_positions(function: &Function) -> Vec<(BlockId, usize)> {
    let mut positions = Vec::new();
    for block in &function.blocks {
        for (position, &id) in block.instructions.iter().enumerate() {
            let inst = &function.instructions[id.as_raw() as usize];
            if inst.op == Op::EvalLiteralCall || super::local_scope::is_dynamic_eval(inst) {
                positions.push((block.id, position));
            }
        }
    }
    positions
}

/// Reports whether a load of the slot can follow a scope writer with no store in between.
///
/// Only such a load can observe what eval wrote. A store after the eval (`eval('1;'); $i = 0;`
/// before a hot loop) rebinds the slot to a checked value again, so the loop keeps its proof.
fn scope_write_reaches_load(
    function: &Function,
    access: &LocalAccess,
    scope_writers: &[(BlockId, usize)],
) -> bool {
    let first_at_or_after = |events: &[(BlockId, usize)], block: BlockId, from: usize| {
        events.iter().filter(|&&(event_block, position)| event_block == block && position >= from)
            .map(|&(_, position)| position).min()
    };
    let mut entered = HashSet::new();
    let mut pending: Vec<(BlockId, usize)> =
        scope_writers.iter().map(|&(block, position)| (block, position + 1)).collect();
    while let Some((block, from)) = pending.pop() {
        let load = first_at_or_after(&access.loads, block, from);
        let store = first_at_or_after(&access.stores, block, from);
        match (load, store) {
            (Some(load), Some(store)) if load < store => return true,
            (Some(_), None) => return true,
            (_, Some(_)) => continue,
            (None, None) => {}
        }
        let Some(terminator) = function.blocks.get(block.as_raw() as usize)
            .and_then(|block| block.terminator.as_ref()) else { continue; };
        for successor in crate::ir_passes::cfg::successors(terminator) {
            if entered.insert(successor) {
                pending.push((successor, 0));
            }
        }
    }
    false
}

/// Requires a dominating store before every read, including reads feeding another slot's writer.
/// The enclosing origin proof checks every stored value's numeric domain separately, so a
/// computed numeric temporary can initialize its slot without requiring a literal seed.
fn initialized(access: &LocalAccess, dominance: &crate::ir_passes::DominanceInfo) -> bool {
    access.loads.iter().all(|&(block, position)| access.stores.iter().any(|&(seed_block, seed_position)| {
        if seed_block == block { seed_position < position }
        else { dominance.dominates(seed_block, block) }
    }))
}

/// Indexes every slot once, retaining the old all-instructions writer and live-CFG seed policy.
fn local_accesses(function: &Function) -> Vec<LocalAccess> {
    let mut accesses: Vec<_> = (0..function.locals.len()).map(|_| LocalAccess::default()).collect();
    for inst in &function.instructions {
        match inst.immediate {
            Some(Immediate::LocalSlot(slot)) => {
                let Some(access) = accesses.get_mut(slot.as_raw() as usize) else { continue; };
                match inst.op {
                    Op::StoreLocal => match inst.operands.first() {
                        Some(&value) => access.writers.push(value),
                        None => access.forbidden = true,
                    },
                    Op::LoadLocal | Op::ReleaseLocalSlot => {},
                    _ => access.forbidden = true,
                }
            }
            Some(Immediate::LocalSlotPair { first, second })
            | Some(Immediate::PropertyRefCell { first, second, .. }) => {
                for slot in [first, second] {
                    if let Some(access) = accesses.get_mut(slot.as_raw() as usize) { access.forbidden = true; }
                }
            }
            _ => {},
        }
    }
    for block in &function.blocks {
        for (position, &id) in block.instructions.iter().enumerate() {
            let inst = &function.instructions[id.as_raw() as usize];
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else { continue; };
            let Some(access) = accesses.get_mut(slot.as_raw() as usize) else { continue; };
            if inst.op == Op::LoadLocal { access.loads.push((block.id, position)); }
            if inst.op == Op::StoreLocal { access.stores.push((block.id, position)); }
        }
    }
    accesses
}

#[cfg(test)]
std::thread_local! {
    /// Counts expensive slot eligibility checks within this test thread's proof.
    static SLOT_VALIDATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Counts `NumericInputs` constructions, each of which starts with empty whole-function caches.
    static INPUTS_CREATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Returns how many `NumericInputs` this test thread has constructed so far.
#[cfg(test)]
pub(crate) fn inputs_created() -> usize {
    INPUTS_CREATED.with(|created| created.get())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Builder, Ownership, Terminator};

    /// Builds a shared local cycle and returns its final load and scalar witnesses.
    fn shared_cycle() -> (Function, ValueId, ValueId, ValueId) {
        let mut function = Function::new("numeric_domain_work".into(), IrType::I64, PhpType::Int);
        let slot = function.add_local(
            Some("sum".into()), IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed, LocalKind::PhpLocal,
        );
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let zero = builder.emit_const_i64(0);
        let one = builder.emit_const_i64(1);
        let nonnumeric = builder.emit_const_bool(false);
        builder.emit_store_local(slot, zero);
        for _ in 0..128 {
            let previous = builder.emit_load_local(slot, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            let next = builder.emit(
                Op::MixedNumericBinop, vec![previous, one],
                Some(Immediate::MixedNumericOp(MixedNumericOp::Add)),
                IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed, Ownership::Owned,
            ).unwrap();
            builder.emit_store_local(slot, next);
        }
        let loaded = builder.emit_load_local(slot, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
        builder.terminate(Terminator::Return { value: Some(zero) });
        (function, loaded, nonnumeric, one)
    }

    /// Builds `$n = 0; eval(...); [$n = 1;] <load $n>` and returns the load, optionally with the
    /// load at the head of a loop whose body ends in the eval (the backedge reaches the load).
    ///
    /// The eval is a stand-in instruction retagged `EvalLiteralCall`. The proof never reads a
    /// scope writer's operands: an `EvalLiteralCall` always counts, and a
    /// `LanguageConstructCall` counts only when it is a profiled dynamic eval with a non-void
    /// result (`local_scope::is_dynamic_eval`), which `writer_fixture` lets a test retag.
    fn eval_fixture(store_after_eval: bool, load_in_loop: bool) -> (Function, ValueId) {
        writer_fixture(store_after_eval, load_in_loop, |inst| inst.op = Op::EvalLiteralCall)
    }

    /// Builds the eval fixture's shape with the stand-in instruction retagged by `retag`.
    fn writer_fixture(
        store_after_eval: bool,
        load_in_loop: bool,
        retag: impl FnOnce(&mut crate::ir::Instruction),
    ) -> (Function, ValueId) {
        let mut function = Function::new("numeric_domain_eval".into(), IrType::I64, PhpType::Int);
        let slot = function.add_local(
            Some("n".into()), IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed, LocalKind::PhpLocal,
        );
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        let body = builder.create_named_block("body", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let zero = builder.emit_const_i64(0);
        let one = builder.emit_const_i64(1);
        builder.emit_store_local(slot, zero);
        let (eval, loaded);
        if load_in_loop {
            builder.terminate(Terminator::Br { target: body, args: vec![] });
            builder.position_at_end(body);
            loaded = builder.emit_load_local(slot, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            eval = builder.emit_const_i64(7);
            builder.terminate(Terminator::Br { target: body, args: vec![] });
        } else {
            eval = builder.emit_const_i64(7);
            if store_after_eval {
                builder.emit_store_local(slot, one);
            }
            loaded = builder.emit_load_local(slot, IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed);
            builder.terminate(Terminator::Return { value: Some(zero) });
        }
        let eval = function.instructions.iter_mut()
            .find(|inst| inst.result == Some(eval)).expect("the stand-in instruction exists");
        retag(eval);
        (function, loaded)
    }

    /// `eval('1;'); $i = 0;` rebinds the slot after the eval, so a later load keeps its proof:
    /// a hot loop below one unrelated eval stays on the numeric fast path.
    #[test]
    fn numeric_domain_store_after_eval_keeps_the_slot_numeric() {
        let (function, loaded) = eval_fixture(true, false);
        assert!(inputs(&function, &[loaded]));
    }

    /// A load the eval can reach with no store in between can read whatever the eval bound
    /// (`$k = 1; eval('$k = "s";'); [$k => 1]`), so the slot loses its proof.
    #[test]
    fn numeric_domain_load_after_eval_without_store_is_not_numeric() {
        let (function, loaded) = eval_fixture(false, false);
        assert!(!inputs(&function, &[loaded]));
    }

    /// A load above the eval in a loop body is reached through the backedge, so it loses the
    /// proof too.
    #[test]
    fn numeric_domain_eval_reaches_loop_head_load_through_backedge() {
        let (function, loaded) = eval_fixture(false, true);
        assert!(!inputs(&function, &[loaded]));
    }

    /// `die()`/`exit()` are profiled language constructs too, but they yield void and never
    /// touch the frame, so a load they reach keeps its proof; only a dynamic eval rebinds.
    #[test]
    fn numeric_domain_die_is_not_a_scope_writer() {
        let profile = |inst: &mut crate::ir::Instruction, result: PhpType| {
            inst.op = Op::LanguageConstructCall;
            inst.immediate = Some(Immediate::ProfiledData {
                data: crate::ir::DataId::from_raw(0),
                strict_php: false,
            });
            inst.result_php_type = result;
        };
        let (function, loaded) = writer_fixture(false, true, |inst| profile(inst, PhpType::Void));
        assert!(inputs(&function, &[loaded]));
        let (function, loaded) = writer_fixture(false, true, |inst| profile(inst, PhpType::Mixed));
        assert!(!inputs(&function, &[loaded]));
    }

    /// A tag-only predicate observes the value without exposing its private numeric slot.
    #[test]
    fn numeric_domain_type_predicate_preserves_private_slot() {
        let (mut function, loaded, _, _) = shared_cycle();
        let entry = function.entry;
        let term = function.blocks[entry.as_raw() as usize].terminator.take().unwrap();
        let mut builder = Builder::new(&mut function);
        builder.position_at_end(entry);
        builder.emit(Op::TypePredicate, vec![loaded],
            Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Int)),
            IrType::I64, PhpType::Bool, Ownership::NonHeap);
        builder.terminate(term);
        assert!(crate::ir::validate_function(&function).is_ok());
        assert!(inputs(&function, &[loaded]));
    }

    /// A min/max selection stays numeric only when both of its operands are numeric.
    #[test]
    fn numeric_domain_min_max_selection_follows_its_operands() {
        for numeric_partner in [true, false] {
            let (mut function, loaded, nonnumeric, one) = shared_cycle();
            let entry = function.entry;
            let term = function.blocks[entry.as_raw() as usize].terminator.take().unwrap();
            let mut builder = Builder::new(&mut function);
            builder.position_at_end(entry);
            let partner = if numeric_partner { one } else { nonnumeric };
            let selected = builder.emit(Op::MixedMinMax, vec![loaded, partner],
                Some(Immediate::I64(crate::ir::MinMaxRule::MinPair.immediate())),
                IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed, Ownership::Owned).unwrap();
            builder.terminate(term);
            assert!(crate::ir::validate_function(&function).is_ok());
            assert_eq!(inputs(&function, &[selected]), numeric_partner);
            assert!(inputs(&function, &[loaded]), "the selection only observes the local");
        }
    }

    /// Shared local cycles validate accesses once while retaining all-writer checks.
    #[test]
    fn numeric_domain_reuses_prechecked_slot_eligibility() {
        let (mut function, loaded, nonnumeric, _) = shared_cycle();
        SLOT_VALIDATIONS.with(|checks| checks.set(0));
        assert!(inputs(&function, &[loaded]));
        assert_eq!(SLOT_VALIDATIONS.with(|checks| checks.get()), 1,
            "revisited loads must reuse the active slot's validated accesses");

        let mut tainted = function.clone();
        let writer = tainted.instructions.iter_mut().rev().find(|inst| inst.op == Op::StoreLocal).unwrap();
        writer.operands[0] = nonnumeric;
        assert!(!inputs(&tainted, &[loaded]), "a later nonnumeric writer must still reject the whole cycle");

        let seed = function.instructions.iter_mut().find(|inst| inst.op == Op::StoreLocal).unwrap();
        seed.op = Op::Nop;
        seed.immediate = None;
        seed.operands.clear();
        seed.effects = Op::Nop.default_effects();
        assert!(!inputs(&function, &[loaded]), "an active cycle must not initialize its own entry value");
    }

    /// Complete facts survive unrelated failures and eliminate repeated function-local queries.
    #[test]
    fn numeric_domain_reuses_only_completed_function_facts() {
        let (function, loaded, nonnumeric, _) = shared_cycle();
        let mut proof = NumericInputs::new(&function);
        SLOT_VALIDATIONS.with(|checks| checks.set(0));
        assert!(proof.prove(&[loaded]));
        let completed = proof.proven.clone();
        for inst in function.instructions.iter().filter(|inst| inst.op == Op::LoadLocal) {
            assert!(proof.prove(&[inst.result.unwrap()]));
        }
        assert!(!proof.prove(&[nonnumeric]));
        assert_eq!(proof.proven, completed);
        assert!(proof.working.is_empty());
        assert!(proof.prove(&[loaded]));
        assert_eq!(SLOT_VALIDATIONS.with(|checks| checks.get()), 1);
    }

    /// Failed cycles and conjunctions never publish provisional successes into later queries.
    #[test]
    fn numeric_domain_failed_queries_do_not_publish_cycle_facts() {
        let (mut function, loaded, nonnumeric, one) = shared_cycle();
        let first_load = function.instructions.iter().find(|inst| inst.op == Op::LoadLocal).unwrap().result.unwrap();
        let writer = function.instructions.iter_mut().rev().find(|inst| inst.op == Op::StoreLocal).unwrap();
        writer.operands[0] = nonnumeric;
        let mut proof = NumericInputs::new(&function);
        assert!(proof.prove(&[one]));
        assert!(!proof.prove(&[loaded]));
        assert_eq!(proof.proven, HashSet::from([one]));
        assert!(proof.working.is_empty());
        assert!(!proof.prove(&[first_load]));
        assert_eq!(proof.proven, HashSet::from([one]));

        let (valid, loaded, nonnumeric, _) = shared_cycle();
        let mut proof = NumericInputs::new(&valid);
        assert!(!proof.prove(&[loaded, nonnumeric]));
        assert!(proof.proven.is_empty());
        assert!(proof.working.is_empty());
        assert!(proof.locals.proven.is_empty());
        assert!(proof.locals.working.is_empty());
        assert!(proof.prove(&[loaded]));
    }

    /// Distinct loads of one accepted or rejected slot reuse its complete eligibility decision.
    #[test]
    fn numeric_domain_reuses_slot_verdicts_for_independent_loads() {
        for valid in [true, false] {
            let (mut function, _, nonnumeric, _) = shared_cycle();
            if !valid {
                let seed = function.instructions.iter_mut().find(|inst| inst.op == Op::StoreLocal).unwrap();
                seed.operands[0] = nonnumeric;
            }
            let end = function.blocks[0].terminator.take().unwrap();
            let mut b = Builder::new(&mut function);
            b.position_at_end(crate::ir::BlockId::from_raw(0));
            let loads: Vec<_> = (0..128).map(|_| b.emit_load_local(
                LocalSlotId::from_raw(0), IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed,
            )).collect();
            b.terminate(end);
            let mut proof = NumericInputs::new(&function);
            SLOT_VALIDATIONS.with(|checks| checks.set(0));
            for load in loads {
                assert_eq!(proof.prove(&[load]), valid);
            }
            assert_eq!(SLOT_VALIDATIONS.with(|checks| checks.get()), 1,
                "accepted and rejected slots must not rescan the function for each read");
        }
    }
}
