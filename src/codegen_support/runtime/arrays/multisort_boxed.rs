//! Purpose:
//! Emits `__rt_array_multisort_boxed`, which orders two arrays of boxed Mixed cells as rows
//! through PHP's sort engine, and the row comparator it sorts with.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`; the `array_multisort()`
//!   lowering calls the sorter.
//!
//! Key details:
//! - The engine is the one behind `sort()`, so the rows compared, and therefore the order of
//!   rows PHP cannot compare, are PHP's.
//! - One private block holds the sorted array of row pointers and the two-cell rows. The
//!   columns are written back once, after the sort, and cell ownership does not move.
//! - Comparisons run through `__rt_sort_guarded_compare`: after a throw the sort finishes,
//!   neither array is written, as in PHP, and `__rt_sort_rethrow` raises the exception.

use super::float_sort::asm::{Asm, Cond};
use crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;
use crate::codegen_support::{abi, emit::Emitter};

/// Emits the boxed tandem sorter and its row comparator.
pub fn emit_array_multisort_boxed(emitter: &mut Emitter) {
    let mut a = Asm { emitter };
    emit_sort(&mut a);
    emit_compare_rows(&mut a);
}

/// Sorts `(primary, secondary)` payloads in tandem; returns zero when their lengths differ.
fn emit_sort(a: &mut Asm<'_>) {
    a.begin("__rt_array_multisort_boxed");
    // -- reject unequal lengths before moving a cell, and leave short arrays alone --
    a.save(8, 0);
    a.save(16, 1);
    a.read(2, 0, 0);
    a.read(3, 1, 0);
    a.cmp(2, 3, Cond::Ne, "__rt_array_multisort_boxed_mismatch");
    a.save(24, 2);
    a.cmp_imm(2, 2, Cond::Lt, "__rt_array_multisort_boxed_done");
    // -- one block: an array header, one row pointer per row, then the rows --
    a.load(0, 24);
    a.shift(0, 3, true);
    a.load(1, 24);
    a.shift(1, 4, true);
    a.combine(0, 1, false);
    a.offset(0, 24);
    a.emitter.bl_c("malloc");                                                   // allocate the sort's private rows
    a.save_result(32);
    a.cmp_result(Cond::Ne, "__rt_array_multisort_boxed_allocated");
    a.jump("__rt_heap_allocation_failed");
    a.label("__rt_array_multisort_boxed_allocated");
    // -- a suspended Fiber can be destroyed mid-sort: let the unwinder free the block --
    abi::emit_reserve_temporary_stack(a.emitter, EXCEPTION_GUARD_SLOT_SIZE);
    let owner = abi::int_result_reg(a.emitter);
    abi::load_at_offset(a.emitter, owner, 32);
    abi::emit_guard_owned_at_stack(a.emitter, owner, "__rt_exception_free_sort_ordinals", 0);
    a.load(0, 32);
    a.load(1, 24);
    a.write(1, 0, 0);
    a.offset(0, 24);
    a.save(40, 0);
    a.load(1, 24);
    a.index(0, 0, 1);
    a.save(48, 0);
    // -- copy each row's two cells and point the sorted array at the rows --
    a.imm(0, 0);
    a.save(56, 0);
    a.label("__rt_array_multisort_boxed_rows");
    emit_row_address(a);
    a.load(1, 40);
    a.load(2, 56);
    a.index(3, 1, 2);
    a.write(0, 3, 0);
    for (column, offset) in [(8, 0), (16, 8)] {
        emit_cell_address(a, column);
        a.read(4, 1, 0);
        a.write(4, 0, offset);
    }
    emit_next_row(a, "__rt_array_multisort_boxed_rows");
    // -- sort the row pointers in ascending order --
    a.load(0, 32);
    a.imm(1, 0);
    abi::emit_call_label(a.emitter, "__rt_sort_multisort_rows");
    // -- PHP writes nothing back when a comparison threw --
    let result = abi::int_result_reg(a.emitter);
    abi::emit_load_symbol_to_reg(a.emitter, result, "_rt_sort_pending", 0);
    abi::emit_branch_if_int_result_nonzero(a.emitter, "__rt_array_multisort_boxed_release");
    // -- write both columns back in their sorted order --
    a.imm(0, 0);
    a.save(56, 0);
    a.label("__rt_array_multisort_boxed_publish");
    for (column, offset) in [(8, 0), (16, 8)] {
        a.load(1, 40);
        a.load(2, 56);
        a.index(3, 1, 2);
        a.read(0, 3, 0);
        emit_cell_address(a, column);
        a.read(4, 0, offset);
        a.write(4, 1, 0);
    }
    emit_next_row(a, "__rt_array_multisort_boxed_publish");
    a.label("__rt_array_multisort_boxed_release");
    abi::emit_unguard_owned_at_stack(a.emitter, 0);
    abi::emit_release_temporary_stack(a.emitter, EXCEPTION_GUARD_SLOT_SIZE);
    a.load(0, 32);
    a.emitter.bl_c("free");                                                     // release the sort's private rows
    // -- raise what a comparison threw --
    abi::emit_call_label(a.emitter, "__rt_sort_rethrow");
    a.label("__rt_array_multisort_boxed_done");
    abi::emit_load_int_immediate(a.emitter, abi::int_result_reg(a.emitter), 1);
    a.ret();
    a.label("__rt_array_multisort_boxed_mismatch");
    abi::emit_load_int_immediate(a.emitter, abi::int_result_reg(a.emitter), 0);
    a.ret();
}

/// Leaves the address of the current row, `rows + 16 * index`, in argument register 0.
fn emit_row_address(a: &mut Asm<'_>) {
    a.load(0, 48);
    a.load(1, 56);
    a.shift(1, 4, true);
    a.combine(0, 1, false);
}

/// Leaves the address of the current row's slot in the array held in `column` in argument
/// register 1, without touching registers 0 and 4.
fn emit_cell_address(a: &mut Asm<'_>, column: usize) {
    a.load(2, column);
    a.offset(2, 24);
    a.load(3, 56);
    a.index(1, 2, 3);
}

/// Advances the row index and branches back to `label` while rows remain.
fn emit_next_row(a: &mut Asm<'_>, label: &str) {
    a.load(0, 56);
    a.offset(0, 1);
    a.save(56, 0);
    a.load(1, 24);
    a.cmp(0, 1, Cond::Lt, label);
}

/// Compares two rows, the second column deciding when the first compares equal.
fn emit_compare_rows(a: &mut Asm<'_>) {
    a.begin("__rt_multisort_compare_rows");
    a.save(8, 0);
    a.save(16, 1);
    for offset in [0, 8] {
        a.load(2, 8);
        a.read(0, 2, offset);
        a.load(2, 16);
        a.read(1, 2, offset);
        abi::emit_call_label(a.emitter, "__rt_php_compare_slots"); // apply PHP ordering to one column
        a.cmp_result(Cond::Ne, "__rt_multisort_compare_rows_done");
    }
    a.label("__rt_multisort_compare_rows_done");
    a.ret();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target rejects unequal lengths, sorts rows through PHP's engine and
    /// writes neither column back when a comparison threw.
    #[test]
    fn boxed_multisort_sorts_rows_with_the_sort_engine_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_array_multisort_boxed(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_array_multisort_boxed_mismatch"), "{name}");
            assert!(asm.contains("__rt_sort_multisort_rows"), "{name}");
            assert_eq!(asm.matches("__rt_php_compare_slots").count(), 2, "{name}");
            assert!(asm.contains("_rt_sort_pending"), "{name}");
            assert!(asm.contains("__rt_sort_rethrow"), "{name}");
        }
    }
}
