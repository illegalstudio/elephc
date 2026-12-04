//! Purpose:
//! Groups the PDO Tier-D callback adapters (`__rt_pdo_*`) emitted into the runtime
//! `.text` section. These are the shared, stateless codegen adapters that re-enter
//! compiled-PHP callables on behalf of the `elephc-pdo` bridge: collation
//! comparators, scalar user functions, and aggregate step/finalize callbacks.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`, gated by
//!   `RuntimeFeatures::pdo_udf` so the family is emitted only when a PDO callback
//!   registration is reachable.
//!
//! Key details:
//! - Each adapter is a single `.globl __rt_pdo_*` symbol whose address is taken by
//!   the `__elephc_pdo_adapter_addr` builtin and handed to the bridge; the bridge
//!   stores and calls it but never references a `__rt_*` symbol directly.

mod pdo_call_agg_final;
mod pdo_call_agg_step;
mod pdo_call_collation;
mod pdo_call_scalar;

pub(crate) use pdo_call_agg_final::emit_pdo_call_agg_final;
pub(crate) use pdo_call_agg_step::emit_pdo_call_agg_step;
pub(crate) use pdo_call_collation::emit_pdo_call_collation;
pub(crate) use pdo_call_scalar::emit_pdo_call_scalar;

/// Writes the SQL bridge status through a pointer saved in the callback frame.
fn emit_out_status(emitter: &mut crate::codegen_support::emit::Emitter, slot: usize, status: i64) {
    use crate::codegen_support::abi;
    let address = abi::tertiary_scratch_reg(emitter);
    let value = abi::int_result_reg(emitter);
    abi::load_at_offset(emitter, address, slot);
    abi::emit_load_int_immediate(emitter, value, status);
    abi::emit_store_to_address(emitter, value, address, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::{emit::Emitter, platform::Target};

    /// Callback and destructor cleanup stay inside native boundaries on each target.
    #[test]
    fn sqlite_callback_owners_are_retired_through_protected_cleanup() {
        let adapters: [(&str, fn(&mut Emitter), usize); 4] = [
            ("collation", emit_pdo_call_collation, 3),
            ("scalar", emit_pdo_call_scalar, 4),
            ("agg_step", emit_pdo_call_agg_step, 4),
            ("agg_final", emit_pdo_call_agg_final, 5),
        ];
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for (name, emit, guarded_releases) in adapters {
                let mut emitter = Emitter::new(target);
                emit(&mut emitter);
                let assembly = emitter.output();
                let protected = assembly.lines().filter(|line| {
                    line.contains("bl __rt_cleanup_invoke") || line.contains("call __rt_cleanup_invoke")
                });
                assert_eq!(protected.count(), guarded_releases, "{target:?} {name}");
                assert!(!assembly.contains("bl __rt_decref_mixed"), "{target:?} {name}");
                assert!(!assembly.contains("call __rt_decref_mixed"), "{target:?} {name}");
            }
        }
    }
}
