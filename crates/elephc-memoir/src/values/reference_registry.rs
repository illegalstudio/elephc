//! Purpose:
//! Publishes a retained Mixed cell into bounded indexed storage.
//!
//! Called from:
//! - The native deserializer through its existing deferred-owner chain.
//!
//! Key details:
//! - Memoir owns the storage geometry; the caller supplies the reserved ordinal and cleanup entry.
//! - Out-of-range ordinals publish nothing. The incoming owner remains with the caller.

use crate::{Arch, Emitter};

/// Number of live entries in the native unserialize reference registry.
const COUNT: &str = "_unser_count";
/// Backing table of stable Mixed boxes indexed by native unserialize ordinals.
const VALUES: &str = "_unser_values";
/// Number of reference slots shared by native unserialize scopes and their snapshots.
const UNSERIALIZE_CAPACITY: usize = 65_536;

/// Builds the linked snapshot facade for one nested native unserialize operation.
pub const fn snapshot_storage() -> super::reference_snapshot::Storage<'static> {
    use crate::scoped_owners::UnserializeStateField as State;
    super::reference_snapshot::Storage {
        label_prefix: "__rt_unserialize",
        head: State::Context.symbol(),
        mode: State::AllowedMode.symbol(),
        owner: State::AllowedList.symbol(),
        owner_repr: State::AllowedListMixed.symbol(),
        count: COUNT,
        depth: State::Depth.symbol(),
        slots: VALUES,
        capacity: UNSERIALIZE_CAPACITY,
    }
}

/// Declares the count and backing slots of the native unserialize reference registry.
pub fn append_unserialize_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    out.push_str(&target.common(COUNT, 8));
    out.push_str(&target.common(VALUES, UNSERIALIZE_CAPACITY * 8));
}

/// Clears the live unserialize reference count without exposing its storage symbol.
pub fn emit_clear_count(emitter: &mut impl Emitter) {
    emitter.emit_store_zero_to_symbol(COUNT, 0);
}

/// Reserves the next zero-based unserialize slot and leaves its index in `index`.
pub fn emit_reserve_slot(emitter: &mut impl Emitter, index: &str, address: &str) {
    debug_assert_ne!(index, address);
    emitter.emit_symbol_address(address, COUNT);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {index}, [{address}]"));          // load the next physical registry index
            emitter.instruction(&format!("add {index}, {index}, #1"));         // advance the published count
            emitter.instruction(&format!("str {index}, [{address}]"));         // publish the advanced count
            emitter.instruction(&format!("sub {index}, {index}, #1"));         // return the reserved zero-based slot
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {index}, QWORD PTR [{address}]")); // load the next physical registry index
            emitter.instruction(&format!("add {index}, 1"));                   // advance the published count
            emitter.instruction(&format!("mov QWORD PTR [{address}], {index}")); // publish the advanced count
            emitter.instruction(&format!("sub {index}, 1"));                   // return the reserved zero-based slot
        }
    }
}

/// Branches when a zero-based unserialize slot exceeds the fixed backing table.
pub fn emit_branch_if_slot_out_of_range(
    emitter: &mut impl Emitter, index: &str, scratch: &str, label: &str,
) {
    debug_assert_ne!(index, scratch);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov {scratch}, #{UNSERIALIZE_CAPACITY}")); // materialize the physical registry capacity
            emitter.instruction(&format!("cmp {index}, {scratch}"));           // compare the requested slot with its backing table
            emitter.instruction(&format!("b.hs {label}"));                     // reject indexes outside the fixed table
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {index}, {UNSERIALIZE_CAPACITY}")); // compare the requested slot with its backing table
            emitter.instruction(&format!("jae {label}"));                      // reject indexes outside the fixed table
        }
    }
}

/// Clears one in-range unserialize reference slot before parsing or after failure.
pub fn emit_clear_slot(emitter: &mut impl Emitter, index: &str, table: &str) {
    debug_assert_ne!(index, table);
    emitter.emit_symbol_address(table, VALUES);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("str xzr, [{table}, {index}, lsl #3]")), // clear one stale stable-box pointer
        Arch::X86_64 => emitter.instruction(&format!("mov QWORD PTR [{table} + {index}*8], 0")), // clear one stale stable-box pointer
    }
}

/// Publishes one stable Mixed box into an in-range unserialize reference slot.
pub fn emit_store_slot(
    emitter: &mut impl Emitter, index: &str, value: &str, table: &str,
) {
    debug_assert!(![index, value].contains(&table));
    emitter.emit_symbol_address(table, VALUES);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("str {value}, [{table}, {index}, lsl #3]")), // publish the stable box for self-references
        Arch::X86_64 => emitter.instruction(&format!("mov QWORD PTR [{table} + {index}*8], {value}")), // publish the stable box for self-references
    }
}

/// Loads the number of logical values consumed by the active unserialize parser.
pub fn emit_load_count(emitter: &mut impl Emitter, output: &str) {
    emitter.emit_load_symbol_to_reg(output, COUNT, 0);
}

/// Loads one in-range stable Mixed box from the unserialize reference table.
pub fn emit_load_slot(
    emitter: &mut impl Emitter, output: &str, index: &str, table: &str,
) {
    debug_assert_ne!(index, table);
    emitter.emit_symbol_address(table, VALUES);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("ldr {output}, [{table}, {index}, lsl #3]")), // recover the stable box for one reference
        Arch::X86_64 => emitter.instruction(&format!("mov {output}, QWORD PTR [{table} + {index}*8]")), // recover the stable box for one reference
    }
}

/// Emits a two-argument C entry that registers a borrowed cell and gives its scope a lease.
/// The fixed table capacity must fit a single immediate on both native architectures.
pub fn emit_register_cell(
    emitter: &mut impl Emitter,
    entry: &str,
    table: &str,
    capacity: usize,
    defer_owner: &str,
) {
    assert!((1..=65_536).contains(&capacity));
    let done = format!("{entry}_done");
    let result = emitter.int_result_reg();
    emitter.blank();
    emitter.label_global(entry);
    emitter.emit_frame_prologue(32);
    emitter.store_at_offset(emitter.int_arg_reg_name(0), 8);
    emitter.store_at_offset(emitter.int_arg_reg_name(1), 16);
    emitter.load_at_offset(emitter.secondary_scratch_reg(), 16);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x11, #{capacity}"));              // bound publication to the physical registry capacity
            emitter.instruction("cmp x10, x11");                                // test the reserved index before computing an address
            emitter.instruction(&format!("b.hs {done}"));                       // overflow values have no registry lease
            emitter.emit_symbol_address("x11", table);
            emitter.load_at_offset(result, 8);
            emitter.instruction("str x0, [x11, x10, lsl #3]");                  // publish the stable Mixed box for subsequent references
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp r10, {capacity}"));               // test the reserved index before computing an address
            emitter.instruction(&format!("jae {done}"));                        // overflow values have no registry lease
            emitter.emit_symbol_address("r11", table);
            emitter.load_at_offset(result, 8);
            emitter.instruction("mov QWORD PTR [r11 + r10*8], rax");            // publish the stable Mixed box for subsequent references
        }
    }
    emitter.emit_call_label("__rt_incref");
    emitter.load_at_offset(result, 8);
    emitter.emit_call_label(defer_owner);
    emitter.label(&done);
    emitter.load_at_offset(result, 8);
    emitter.emit_frame_restore(32);
    emitter.emit_return();
}

/// Emits the native unserialize entry that registers a borrowed cell in Memoir storage.
pub fn emit_register_unserialize_cell(
    emitter: &mut impl Emitter, entry: &str, defer_owner: &str,
) {
    emit_register_cell(emitter, entry, VALUES, UNSERIALIZE_CAPACITY, defer_owner);
}
