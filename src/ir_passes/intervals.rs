//! Purpose:
//! Builds linear-program-order live intervals for EIR values from per-block
//! liveness. Intervals are the input to the linear-scan register allocator.
//!
//! Called from:
//! - `crate::ir_passes::regalloc` (register allocation core).
//!
//! Key details:
//! - Blocks are numbered in reverse postorder. Each block reserves a position
//!   for its parameters (block entry), one per instruction, and one for its
//!   terminator. Intervals are contiguous `[start, end]` ranges (classic
//!   Poletto-Sarkar): a value is conservatively considered live across any hole
//!   between its definition and its last use.

use crate::fast_hash::FastMap as HashMap;

use crate::ir::{BlockId, Function, InstId, IrType, ValueDef, ValueId};
use crate::ir_passes::cfg::reverse_postorder;
use crate::ir_passes::clobber::{
    edge_materialization_may_call, instruction_is_volatile_safe, terminator_is_volatile_safe,
};
use crate::ir_passes::liveness::{terminator_uses, LivenessInfo};

/// A value's contiguous live range in linear program order: live from `start`
/// (its definition point) through `end` (its last use or last live-out point).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveInterval {
    /// The value this interval describes.
    pub value: ValueId,
    /// The value's IR type, used by the allocator to pick a register pool.
    pub ir_type: IrType,
    /// Linear position of the value's definition.
    pub start: u32,
    /// Linear position of the value's last use or last live-out edge.
    pub end: u32,
    /// Number of times the value is used (as an instruction operand or
    /// terminator use). Drives the spill heuristic: frequently-used values are
    /// cheaper to keep in registers and more expensive to spill.
    pub weight: u32,
    /// True when no instruction or terminator that could clobber a caller-saved
    /// register executes while the value is live (strictly after its definition,
    /// up to and including its last use). Such intervals may use caller-saved
    /// registers, which need no prologue save/restore.
    pub call_free: bool,
}

/// Linear position numbering for a function: where each block's parameters,
/// instructions, and terminator sit on the single linear axis the allocator
/// scans.
struct LinearNumbering {
    /// Position assigned to a block's entry (where its parameters are defined).
    block_start: HashMap<BlockId, u32>,
    /// Position assigned to a block's terminator (its last live-out point).
    block_end: HashMap<BlockId, u32>,
    /// Position assigned to each instruction.
    inst_pos: HashMap<InstId, u32>,
    /// Blocks in reverse postorder, the order positions were assigned in.
    order: Vec<BlockId>,
}

/// Numbers blocks in reverse postorder. Each block reserves one position for
/// its entry/parameters, one per instruction, and one for its terminator, so
/// definitions precede their dominated uses on the linear axis.
fn number_positions(func: &Function) -> LinearNumbering {
    let order = reverse_postorder(func);
    let mut block_start = HashMap::default();
    let mut block_end = HashMap::default();
    let mut inst_pos = HashMap::default();
    let mut pos = 0u32;

    for &block_id in &order {
        let block = func.block(block_id).expect("ordered block exists");
        block_start.insert(block_id, pos);
        pos += 1;
        for inst_id in &block.instructions {
            inst_pos.insert(*inst_id, pos);
            pos += 1;
        }
        block_end.insert(block_id, pos);
        pos += 1;
    }

    LinearNumbering {
        block_start,
        block_end,
        inst_pos,
        order,
    }
}

/// Builds one contiguous live interval per value defined in a reachable block.
///
/// The start is the value's definition position. The end is the maximum of its
/// use positions (instruction operands and terminator uses) and the terminator
/// position of every block where the value is live-out, so values that stay
/// live across edges and loop back-edges span the intervening positions.
pub fn build_intervals(func: &Function, liveness: &LivenessInfo) -> Vec<LiveInterval> {
    let numbering = number_positions(func);

    let mut starts: HashMap<ValueId, u32> = HashMap::default();
    let mut ends: HashMap<ValueId, u32> = HashMap::default();

    // Seed each value with its definition position. Values defined in blocks
    // unreachable from entry have no position and are skipped entirely.
    for (index, value) in func.values.iter().enumerate() {
        let value_id = ValueId::from_raw(index as u32);
        let def_pos = match &value.def {
            ValueDef::BlockParam { block, .. } => numbering.block_start.get(block).copied(),
            ValueDef::Instruction { inst, .. } => numbering.inst_pos.get(inst).copied(),
        };
        if let Some(def_pos) = def_pos {
            starts.insert(value_id, def_pos);
            ends.insert(value_id, def_pos);
        }
    }

    let mut weights: HashMap<ValueId, u32> = HashMap::default();
    let mut clobbers: Vec<u32> = Vec::new();

    let extend = |value: ValueId, position: u32, ends: &mut HashMap<ValueId, u32>| {
        if let Some(end) = ends.get_mut(&value) {
            if position > *end {
                *end = position;
            }
        }
    };

    // Operands a callable value captured, keyed by every value that carries that callable. A
    // callback consumer (`usort($a, $o->cmp(...))`, `usort($a, [$o, 'cmp'])`) may bind the
    // callable statically: codegen then walks back from its callback operand to the literal that
    // built it -- through `Acquire` or a local it was stored in -- and reads the captured receiver
    // THERE, at the consumer. That read is a use the operand lists do not show, so without it the
    // receiver's slot was handed to a later value and `usort` ran the comparator with the
    // descriptor, or another object, as `$this`.
    let hidden = HiddenReads::new(func);
    let last_position = numbering.block_end.values().copied().max().unwrap_or(0);

    for &block_id in &numbering.order {
        let block = func.block(block_id).expect("ordered block exists");

        // A predecessor's edge-copy retain can run after an earlier parameter
        // was stored. Keep all parameters at such an entry off volatile homes.
        if edge_materialization_may_call(func, block_id) {
            clobbers.push(numbering.block_start[&block_id]);
        }

        for inst_id in &block.instructions {
            let position = numbering.inst_pos[inst_id];
            let inst = func.instruction(*inst_id).expect("valid instruction");
            for operand in &inst.operands {
                extend(*operand, position, &mut ends);
                *weights.entry(*operand).or_insert(0) += 1;
            }
            for value in hidden.of(func, inst) {
                // A use placed before the definition is reached through a back edge: the value
                // has to survive the whole loop, so keep it to the end.
                let reach = match starts.get(&value) {
                    Some(start) if *start > position => last_position,
                    _ => position,
                };
                extend(value, reach, &mut ends);
            }
            if !instruction_is_volatile_safe(func, inst) {
                clobbers.push(position);
            }
        }

        let terminator_position = numbering.block_end[&block_id];
        if let Some(term) = &block.terminator {
            for value in terminator_uses(term) {
                extend(value, terminator_position, &mut ends);
                *weights.entry(value).or_insert(0) += 1;
            }
            if !terminator_is_volatile_safe(func, term) {
                clobbers.push(terminator_position);
            }
        }
        for value in liveness.live_out_of(block_id) {
            extend(*value, terminator_position, &mut ends);
        }
    }

    clobbers.sort_unstable();

    let mut intervals: Vec<LiveInterval> = starts
        .into_iter()
        .map(|(value, start)| {
            let end = ends[&value].max(start);
            LiveInterval {
                value,
                ir_type: func.value(value).expect("value exists").ir_type,
                start,
                end,
                weight: weights.get(&value).copied().unwrap_or(0),
                call_free: is_call_free(&clobbers, start, end),
            }
        })
        .collect();
    intervals.sort_by_key(|iv| (iv.start, iv.value.as_raw()));
    intervals
}

/// Every value an instruction re-reads from its producer although it is not an operand.
///
/// This is the single source of truth for that kind of hidden read: codegen locates the producer
/// it walks back to through it (and debug-asserts membership, see `static_callback_name_operand`),
/// and [`build_intervals`] extends each listed value's live range to the reading instruction. A
/// walk-back added in codegen without being listed here reads a slot that may already belong to
/// another value. The one kind is the receivers a callable literal captured, read where a
/// callback consumer (`usort` and friends) binds the callable statically. The long-term fix is an
/// explicit operand on the consuming instruction, which makes the generic liveness see the use.
pub(crate) struct HiddenReads {
    captures: HashMap<ValueId, Vec<ValueId>>,
}

impl HiddenReads {
    /// Analyses `func` once; [`HiddenReads::of`] is then cheap per instruction.
    pub(crate) fn new(func: &Function) -> Self {
        Self { captures: callable_captures(func) }
    }

    /// The values `inst` reads from their producers besides its operands.
    pub(crate) fn of(&self, _func: &Function, inst: &crate::ir::Instruction) -> Vec<ValueId> {
        let mut reads = Vec::new();
        for operand in &inst.operands {
            if let Some(captured) = self.captures.get(operand) {
                reads.extend(captured.iter().copied());
            }
        }
        reads
    }

    /// The operands a callable carrier captured: what a static callback binding reads at its consumer.
    pub(crate) fn captured_by(&self, carrier: ValueId) -> &[ValueId] {
        self.captures.get(&carrier).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// Maps every value that carries a callable to the operands that callable captured (see the
/// `captures` comment in [`build_intervals`]): a `FirstClassCallableNew` result, a two-slot
/// `[$object, 'method']` literal, an `Acquire` of a carrier, and any load of a local a carrier was
/// stored into. Locals are tracked function-wide, as a union over every store, because the
/// consumer can sit in another block than the literal; over-approximating only keeps a receiver
/// alive longer. The flow through locals is iterated to a fixed point.
fn callable_captures(func: &Function) -> HashMap<ValueId, Vec<ValueId>> {
    use crate::ir::{Immediate, LocalSlotId, Op};
    let mut captures: HashMap<ValueId, Vec<ValueId>> = HashMap::default();
    let mut slot_captures: HashMap<LocalSlotId, Vec<ValueId>> = HashMap::default();
    let merge = |into: &mut Vec<ValueId>, from: &[ValueId]| {
        let before = into.len();
        for value in from {
            if !into.contains(value) {
                into.push(*value);
            }
        }
        into.len() != before
    };
    loop {
        let mut changed = false;
        for inst in &func.instructions {
            match inst.op {
                Op::FirstClassCallableNew => {
                    if let (Some(result), false) = (inst.result, inst.operands.is_empty()) {
                        changed |= merge(captures.entry(result).or_default(), &inst.operands);
                    }
                }
                // Wider literals are not callables, so their elements keep their own ranges.
                Op::ArrayNew => {
                    if let (Some(result), Some(Immediate::Capacity(2))) = (inst.result, &inst.immediate) {
                        captures.entry(result).or_default();
                    }
                }
                Op::ArrayPush => {
                    if let (Some(array), Some(value)) = (inst.operands.first(), inst.operands.get(1)) {
                        if let Some(captured) = captures.get_mut(array) {
                            changed |= merge(captured, &[*value]);
                        }
                    }
                }
                Op::Acquire => {
                    if let (Some(result), Some(source)) = (inst.result, inst.operands.first()) {
                        if let Some(captured) = captures.get(source).cloned() {
                            changed |= merge(captures.entry(result).or_default(), &captured);
                        }
                    }
                }
                Op::StoreLocal => {
                    if let (Some(Immediate::LocalSlot(slot)), Some(value)) =
                        (&inst.immediate, inst.operands.first())
                    {
                        if let Some(captured) = captures.get(value).cloned() {
                            changed |= merge(slot_captures.entry(*slot).or_default(), &captured);
                        }
                    }
                }
                Op::LoadLocal => {
                    if let (Some(result), Some(Immediate::LocalSlot(slot))) = (inst.result, &inst.immediate) {
                        if let Some(captured) = slot_captures.get(slot).cloned() {
                            changed |= merge(captures.entry(result).or_default(), &captured);
                        }
                    }
                }
                _ => {}
            }
        }
        if !changed {
            return captures;
        }
    }
}

/// Returns true when no clobber position lies in the closed range
/// `[start, end]`.
///
/// Both endpoints are included. A clobber at the definition position (`start`)
/// means the defining instruction is itself a clobber: a call-emitting op such
/// as `Call` stores its result into the value's register and only then runs its
/// trailing argument-cleanup calls, which clobber caller-saved registers and so
/// would corrupt the just-stored result. A clobber at the last-use position
/// (`end`) means a multi-operand clobbering op can call a runtime helper while
/// materializing an earlier operand, clobbering a caller-saved register that
/// still holds this value before it is read. Either case disqualifies the
/// interval from a caller-saved register.
fn is_call_free(clobbers: &[u32], start: u32, end: u32) -> bool {
    // First clobber with position >= start.
    let lo = clobbers.partition_point(|&pos| pos < start);
    // First clobber with position > end.
    let hi = clobbers.partition_point(|&pos| pos <= end);
    lo >= hi
}
