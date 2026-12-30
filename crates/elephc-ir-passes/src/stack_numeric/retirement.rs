//! Purpose:
//! Identifies numeric locals whose finalized stores only publish frame-owned cells.
//!
//! Called from:
//! - Frame layout after numeric producer and seed storage has been assigned.
//!
//! Key details:
//! - Slot-access safety alone does not prove that every stored producer uses a frame cell.
//! - Every live store must resolve to a selected producer or the slot's scalar seed cell.
//! - Unknown writers retain runtime retirement; transparent aliases reuse the existing proof.
//! - Process-entry heap initializers invalidate this EIR-only proof before publishing storage.

use std::collections::{HashMap, HashSet};

use elephc_ir::{Function, Immediate, LocalSlotId, Op, ValueId};

/// Returns proven numeric locals that can never own a heap-allocated numeric cell.
pub fn frame_only_locals(
    function: &Function,
    numeric_locals: &HashSet<LocalSlotId>,
    cells: &HashMap<ValueId, usize>,
    seeds: &HashMap<LocalSlotId, usize>,
) -> HashSet<LocalSlotId> {
    let mut candidates = numeric_locals.clone();
    let mut written = HashSet::new();
    for block in &function.blocks {
        for id in &block.instructions {
            let Some(inst) = function.instruction(*id) else { continue; };
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else { continue; };
            if inst.op != Op::StoreLocal || !candidates.contains(&slot) {
                continue;
            }
            written.insert(slot);
            let frame_backed = inst.operands.first().is_some_and(|&value| {
                let seed = seeds.contains_key(&slot) && function.value(value).is_some_and(|value| {
                    super::scalar_numeric(&value.ir_type, &value.php_type)
                });
                seed || super::is_stack_value(function, cells, value)
            });
            if !frame_backed {
                candidates.remove(&slot);
            }
        }
    }
    candidates.retain(|slot| written.contains(slot));
    candidates
}
