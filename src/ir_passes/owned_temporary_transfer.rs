//! Purpose:
//! Moves an owned heap temporary into the local that receives it instead of retaining a second
//! owner and releasing the first one right after the store.
//!
//! Called from:
//! - `driver::optimize_module()` after the ordinary optimization fixed point.
//!
//! Key details:
//! - Applies to `acquire v; [release_local_slot;] store_local; release v` over objects and arrays.
//! - `v` must have no other use, so dropping the pair leaves every refcount unchanged.
//! - Only slot retirement and the publishing store may sit between the pair: any call there
//!   could drop the published owner and would then depend on the temporary keeping the value.
//! - Lifetime pins (acquires carrying an immediate) are never touched.

use std::collections::HashMap;

use crate::ir::{DataPool, Function, IrHeapKind, IrType, Op, Ownership};

use super::driver::IrPass;
use super::rewrite::{count_value_uses, neutralize_to_nop, replace_all_uses};

/// Transfers owned object and array temporaries into their destination local.
pub struct OwnedTemporaryTransfer;

impl IrPass for OwnedTemporaryTransfer {
    /// Names this ownership finalization pass for validation diagnostics.
    fn name(&self) -> &'static str {
        "owned-temporary-transfer"
    }

    /// Runs after every pass that recognizes the acquired copy of a temporary.
    fn run_after_fixed_point(&self) -> bool {
        true
    }

    /// Avoids use counting when the function retains nothing.
    fn is_applicable(&self, function: &Function) -> bool {
        function.instructions.iter().any(|inst| inst.op == Op::Acquire)
    }

    /// Cancels each retain whose source temporary is released straight after publication.
    fn run(&self, function: &mut Function, _data: &mut DataPool) -> bool {
        let uses = count_value_uses(function);
        let mut replacements = HashMap::new();
        let mut removed = Vec::new();

        for block in &function.blocks {
            for (position, &acquire_id) in block.instructions.iter().enumerate() {
                let Some(acquire) = function.instruction(acquire_id) else { continue };
                if acquire.op != Op::Acquire || acquire.immediate.is_some() {
                    continue;
                }
                let (Some(&source), Some(result)) = (acquire.operands.first(), acquire.result)
                else {
                    continue;
                };
                let (Some(source_value), Some(result_value)) =
                    (function.value(source), function.value(result))
                else {
                    continue;
                };
                if source_value.ownership != Ownership::Owned
                    || !matches!(
                        source_value.ir_type,
                        IrType::Heap(IrHeapKind::Object | IrHeapKind::Array | IrHeapKind::Hash)
                    )
                    || source_value.ir_type != result_value.ir_type
                    || source_value.php_type != result_value.php_type
                    || uses.get(&source) != Some(&2)
                {
                    continue;
                }
                let mut published = false;
                for &id in &block.instructions[position + 1..] {
                    let Some(inst) = function.instruction(id) else { break };
                    match inst.op {
                        Op::Nop => {}
                        Op::ReleaseLocalSlot if !published => {}
                        Op::StoreLocal if !published && inst.operands == [result] => {
                            published = true;
                        }
                        Op::Release
                            if published
                                && inst.operands == [source]
                                && inst.immediate.is_none() =>
                        {
                            replacements.insert(result, source);
                            removed.extend([acquire_id, id]);
                            break;
                        }
                        _ => break,
                    }
                }
            }
        }

        if replacements.is_empty() {
            return false;
        }
        replace_all_uses(function, &replacements);
        for id in removed {
            neutralize_to_nop(&mut function.instructions[id.as_raw() as usize]);
        }
        true
    }
}
