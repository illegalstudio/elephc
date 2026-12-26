//! Purpose:
//! Emits the entry comparators of `uasort()` and `uksort()` for the `zend_sort()` schedule.
//!
//! Called from:
//! - `__rt_hash_sort_zend`, which sorts entry addresses with them.
//!
//! Key details:
//! - The comparator stays in `x19`/`r12` and its environment in `x20`/`r13`, set by the sort
//!   entry. Compiled code can clobber `r13` and `r14`, so both are saved around each call.
//! - A boxed-key comparison finds its two box slots through `x21` or `r14`.
//! - A comparator answering `false` is asked again with its operands swapped, as PHP does.
//! - Once a comparison has thrown, no user code runs: the boxes that comparison left behind
//!   are released and the original order decides.

use crate::codegen_support::runtime::arrays::float_sort::asm::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

use super::{MODE_USER_BOXED_KEYS, MODE_USER_KEY, MODE_USER_KEY_BOXED, MODE_USER_VALUE};

/// Emits the three user comparators: by value, by key and by boxed mixed key.
pub(super) fn emit(emitter: &mut Emitter) {
    let mut a = Asm { emitter };
    emit_comparator(&mut a, "__rt_hash_compare_slots_user_value", MODE_USER_VALUE);
    emit_comparator(&mut a, "__rt_hash_compare_slots_user_key", MODE_USER_KEY);
    emit_comparator(&mut a, "__rt_hash_compare_slots_user_key_boxed", MODE_USER_KEY_BOXED);
}

/// Emits one comparator over two entry addresses for the user comparison `mode` selects.
fn emit_comparator(a: &mut Asm<'_>, label: &str, mode: i64) {
    a.begin(label);
    a.save(8, 0);
    a.save(16, 1);
    let x86_64 = a.emitter.target.arch == Arch::X86_64;
    if x86_64 {
        // -- compiled code can clobber the environment and box slot registers --
        abi::store_at_offset(a.emitter, "r13", 24);
        abi::store_at_offset(a.emitter, "r14", 32);
    }
    let result = abi::int_result_reg(a.emitter);
    abi::emit_load_symbol_to_reg(a.emitter, result, "_rt_compare_skip_to_string", 0);
    abi::emit_branch_if_int_result_zero(a.emitter, &format!("{label}_call"));
    if mode & MODE_USER_BOXED_KEYS != 0 {
        // -- release the boxes the thrown comparison left behind --
        let boxes = if x86_64 { "r14" } else { "x21" };
        for offset in [0, 8] {
            abi::emit_load_from_address(a.emitter, result, boxes, offset);
            a.save_result(40);
            a.imm(1, 0);
            let base = a.reg(2);
            abi::emit_reg_move(a.emitter, base, boxes);
            a.write(1, 2, offset);
            abi::load_at_offset(a.emitter, result, 40);
            abi::emit_call_label(a.emitter, "__rt_decref_mixed");
        }
    }
    abi::emit_load_int_immediate(a.emitter, result, 0);
    a.jump(&format!("{label}_return"));
    a.label(&format!("{label}_call"));
    abi::emit_store_zero_to_symbol(a.emitter, "_rt_usort_bool_false", 0);
    call_entries(a, mode, 8, 16);
    a.save_result(40);
    abi::emit_load_symbol_to_reg(a.emitter, result, "_rt_usort_bool_false", 0);
    abi::emit_branch_if_int_result_zero(a.emitter, &format!("{label}_answered"));
    // -- `false` means "not greater": ask again with the operands swapped --
    abi::emit_store_zero_to_symbol(a.emitter, "_rt_usort_bool_false", 0);
    abi::emit_load_int_immediate(a.emitter, result, 1);
    abi::emit_store_reg_to_symbol(a.emitter, result, "_rt_usort_swapped_call", 0);
    call_entries(a, mode, 16, 8);
    a.save_result(40);
    // -- a sort running this one reads the same marker, so leave it clear --
    abi::emit_store_zero_to_symbol(a.emitter, "_rt_usort_bool_false", 0);
    abi::load_at_offset(a.emitter, result, 40);
    a.cmp_result(Cond::Gt, &format!("{label}_less"));
    a.cmp_result(Cond::Lt, &format!("{label}_greater"));
    abi::emit_load_int_immediate(a.emitter, result, 0);
    a.jump(&format!("{label}_return"));
    a.label(&format!("{label}_less"));
    abi::emit_load_int_immediate(a.emitter, result, -1);
    a.jump(&format!("{label}_return"));
    a.label(&format!("{label}_greater"));
    abi::emit_load_int_immediate(a.emitter, result, 1);
    a.jump(&format!("{label}_return"));
    a.label(&format!("{label}_answered"));
    abi::load_at_offset(a.emitter, result, 40);
    a.label(&format!("{label}_return"));
    if x86_64 {
        abi::load_at_offset(a.emitter, "r13", 24);
        abi::load_at_offset(a.emitter, "r14", 32);
    }
    a.ret();
}

/// Calls the shared entry comparison on the two entries held in the given frame slots.
fn call_entries(a: &mut Asm<'_>, mode: i64, left: usize, right: usize) {
    let x86_64 = a.emitter.target.arch == Arch::X86_64;
    if x86_64 {
        abi::load_at_offset(a.emitter, "r13", 24);
        abi::load_at_offset(a.emitter, "r14", 32);
        a.emitter.instruction("mov rcx, r14");                                  // pass the box slots, read by boxed-key modes
    }
    a.load(0, left);
    a.load(1, right);
    a.imm(2, mode);
    abi::emit_call_label(a.emitter, "__rt_hash_sort_compare_entries");
}
