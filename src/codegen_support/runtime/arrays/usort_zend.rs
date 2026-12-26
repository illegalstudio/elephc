//! Purpose:
//! Sorts indexed array slots through a user comparator with PHP's `zend_sort()` comparison
//! schedule: `usort()` over 8-byte payload slots and over 16-byte string slots.
//!
//! Called from:
//! - `__rt_usort` and `__rt_usort_str`, which pass the slot width and the thunk that reads it.
//!
//! Key details:
//! - The engine is the one behind `sort()`, so the pairs compared, and therefore the array a
//!   thrown or inconsistent comparator leaves behind, are PHP's.
//! - The engine sorts 8-byte words, so each element is represented by a record holding its slot
//!   address, the thunk, the comparator and its environment. Nothing is kept in globals or in
//!   callee-saved registers, so nested sorts and Fiber switches cannot disturb each other.
//! - A comparator answering `false` is asked again with its operands swapped, and the sign of
//!   that second answer is reversed, as PHP does.
//! - The first exception is deferred: the remaining comparisons run no user code and keep the
//!   original order, the slots are permuted, and `__rt_sort_rethrow` raises it afterwards.
//! - Slots are permuted once, after the sort, so the comparator sees the original array and
//!   payload ownership stays with the array.

use super::float_sort::asm::{Asm, Cond};
use crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;
use crate::codegen_support::{abi, emit::Emitter};

/// Emits `__rt_usort_zend` and the record comparator it sorts with.
pub fn emit_usort_zend(emitter: &mut Emitter) {
    let mut a = Asm { emitter };
    emit_sort(&mut a);
    emit_record_compare(&mut a);
}

/// Emits `(data, bytes, width, thunk, comparator, environment)`, the arguments of the sort.
fn emit_sort(a: &mut Asm<'_>) {
    a.begin("__rt_usort_zend");
    // -- keep the arguments, and leave arrays shorter than two elements alone --
    for (register, slot) in [8, 16, 24, 32, 40, 48].into_iter().enumerate() {
        a.save(slot, register);
    }
    a.cmp_imm(2, 8, Cond::Ne, "__rt_usort_zend_wide");
    a.shift(1, 3, false);
    a.jump("__rt_usort_zend_counted");
    a.label("__rt_usort_zend_wide");
    a.shift(1, 4, false);
    a.label("__rt_usort_zend_counted");
    a.save(56, 1);
    a.cmp_imm(1, 2, Cond::Lt, "__rt_usort_zend_done");
    // -- one block: an array of record pointers, the records, then room for the sorted slots --
    a.load(0, 56);
    a.shift(0, 3, true);
    a.load(1, 56);
    a.shift(1, 5, true);
    a.combine(0, 1, false);
    a.load(1, 16);
    a.combine(0, 1, false);
    a.offset(0, 24);
    a.emitter.bl_c("malloc");                                                   // allocate the sort's private records
    a.save_result(64);
    a.cmp_result(Cond::Ne, "__rt_usort_zend_allocated");
    a.jump("__rt_heap_allocation_failed");
    a.label("__rt_usort_zend_allocated");
    // -- a suspended Fiber can be destroyed mid-sort: let the unwinder free the block --
    abi::emit_reserve_temporary_stack(a.emitter, EXCEPTION_GUARD_SLOT_SIZE);
    let owner = abi::int_result_reg(a.emitter);
    abi::load_at_offset(a.emitter, owner, 64);
    abi::emit_guard_owned_at_stack(a.emitter, owner, "__rt_exception_free_sort_ordinals", 0);
    a.load(0, 64);
    a.load(1, 56);
    a.write(1, 0, 0);
    a.offset(0, 24);
    a.save(72, 0);
    a.load(1, 56);
    a.index(0, 0, 1);
    a.save(80, 0);
    // -- describe every element by one record, and point the sorted array at the records --
    a.save(96, 0);
    a.load(0, 8);
    a.save(104, 0);
    a.imm(0, 0);
    a.save(112, 0);
    a.label("__rt_usort_zend_records");
    a.load(0, 96);
    for (slot, offset) in [(104, 0), (32, 8), (40, 16), (48, 24)] {
        a.load(1, slot);
        a.write(1, 0, offset);
    }
    a.load(1, 72);
    a.load(2, 112);
    a.index(3, 1, 2);
    a.write(0, 3, 0);
    a.offset(0, 32);
    a.save(96, 0);
    a.load(0, 104);
    a.load(1, 24);
    a.combine(0, 1, false);
    a.save(104, 0);
    a.load(0, 112);
    a.offset(0, 1);
    a.save(112, 0);
    a.load(1, 56);
    a.cmp(0, 1, Cond::Lt, "__rt_usort_zend_records");
    // -- sort the records --
    a.load(0, 64);
    a.imm(1, 0);
    abi::emit_call_label(a.emitter, "__rt_sort_user_records");
    // -- gather the slots in their sorted order, after the records --
    a.load(0, 80);
    a.load(1, 56);
    a.shift(1, 5, true);
    a.combine(0, 1, false);
    a.save(88, 0);
    a.save(96, 0);
    a.imm(0, 0);
    a.save(112, 0);
    a.label("__rt_usort_zend_gather");
    a.load(0, 72);
    a.load(1, 112);
    a.index(2, 0, 1);
    a.read(0, 2, 0);
    a.read(0, 0, 0);
    a.load(1, 96);
    a.read(2, 0, 0);
    a.write(2, 1, 0);
    a.load(3, 24);
    a.cmp_imm(3, 8, Cond::Eq, "__rt_usort_zend_gathered");
    a.read(2, 0, 8);
    a.write(2, 1, 8);
    a.label("__rt_usort_zend_gathered");
    a.combine(1, 3, false);
    a.save(96, 1);
    a.load(0, 112);
    a.offset(0, 1);
    a.save(112, 0);
    a.load(1, 56);
    a.cmp(0, 1, Cond::Lt, "__rt_usort_zend_gather");
    // -- copy the permuted slots back over the array payload --
    a.load(0, 8);
    a.load(1, 88);
    a.load(2, 16);
    a.shift(2, 3, false);
    a.imm(3, 0);
    a.label("__rt_usort_zend_publish");
    a.index(4, 1, 3);
    a.read(5, 4, 0);
    a.index(4, 0, 3);
    a.write(5, 4, 0);
    a.offset(3, 1);
    a.cmp(3, 2, Cond::Lt, "__rt_usort_zend_publish");
    abi::emit_unguard_owned_at_stack(a.emitter, 0);
    abi::emit_release_temporary_stack(a.emitter, EXCEPTION_GUARD_SLOT_SIZE);
    a.load(0, 64);
    a.emitter.bl_c("free");                                                     // release the sort's private records
    a.label("__rt_usort_zend_done");
    a.ret();
}

/// Emits the comparison of two records through the thunk that reads their slots.
fn emit_record_compare(a: &mut Asm<'_>) {
    a.begin("__rt_usort_record_compare");
    a.save(8, 0);
    a.save(16, 1);
    // -- once a comparison has thrown, no user code runs and the original order decides --
    let result = abi::int_result_reg(a.emitter);
    abi::emit_load_symbol_to_reg(a.emitter, result, "_rt_compare_skip_to_string", 0);
    abi::emit_branch_if_int_result_zero(a.emitter, "__rt_usort_record_call");
    abi::emit_load_int_immediate(a.emitter, result, 0);
    a.jump("__rt_usort_record_return");
    a.label("__rt_usort_record_call");
    abi::emit_store_zero_to_symbol(a.emitter, "_rt_usort_bool_false", 0);
    call_thunk(a, 8, 16);
    a.save_result(24);
    abi::emit_load_symbol_to_reg(a.emitter, result, "_rt_usort_bool_false", 0);
    abi::emit_branch_if_int_result_zero(a.emitter, "__rt_usort_record_answered");
    // -- `false` means "not greater": ask again with the operands swapped --
    abi::emit_store_zero_to_symbol(a.emitter, "_rt_usort_bool_false", 0);
    mark_swapped_call(a);
    call_thunk(a, 16, 8);
    a.save_result(24);
    // -- a sort running this one reads the same marker, so leave it clear --
    abi::emit_store_zero_to_symbol(a.emitter, "_rt_usort_bool_false", 0);
    abi::load_at_offset(a.emitter, result, 24);
    a.cmp_result(Cond::Gt, "__rt_usort_record_less");
    a.cmp_result(Cond::Lt, "__rt_usort_record_greater");
    abi::emit_load_int_immediate(a.emitter, result, 0);
    a.jump("__rt_usort_record_return");
    a.label("__rt_usort_record_less");
    abi::emit_load_int_immediate(a.emitter, result, -1);
    a.jump("__rt_usort_record_return");
    a.label("__rt_usort_record_greater");
    abi::emit_load_int_immediate(a.emitter, result, 1);
    a.jump("__rt_usort_record_return");
    a.label("__rt_usort_record_answered");
    abi::load_at_offset(a.emitter, result, 24);
    a.label("__rt_usort_record_return");
    a.ret();
}

/// Tells the comparator's adapter that the next call is the swapped one.
fn mark_swapped_call(a: &mut Asm<'_>) {
    let result = abi::int_result_reg(a.emitter);
    abi::emit_load_int_immediate(a.emitter, result, 1);
    abi::emit_store_reg_to_symbol(a.emitter, result, "_rt_usort_swapped_call", 0);
}

/// Calls the record's thunk as `thunk(left_slot, right_slot, comparator, environment)`.
fn call_thunk(a: &mut Asm<'_>, left: usize, right: usize) {
    a.load(4, left);
    a.load(5, right);
    a.read(0, 4, 0);
    a.read(1, 5, 0);
    a.read(2, 4, 16);
    a.read(3, 4, 24);
    a.read(4, 4, 8);
    let thunk = a.reg(4);
    abi::emit_call_reg(a.emitter, thunk);
}
