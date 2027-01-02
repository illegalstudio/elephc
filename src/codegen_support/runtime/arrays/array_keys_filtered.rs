//! Purpose:
//! Collects the keys of every element equal to a value, for `array_keys()` with a filter.
//!
//! Called from:
//! - The typed ArrayKeys backend when the call carries `$filter_value`.
//!
//! Key details:
//! - Input cells and element payloads stay borrowed, including during nested comparisons.
//! - The logical iterator reads packed arrays and hashes without moving PHP's internal cursor.
//! - Elements are compared exactly as `in_array()` and `array_search()` compare them.
//! - A callable wrapper that received no filter passes `OMITTED_ARGUMENT_NAN_BITS`: every key is
//!   returned then, as in the one-argument call.
//! - A comparison can throw (a recursive structure, a stack limit) and abandon this frame: an
//!   owner guard releases the keys collected so far.
//! - The result owns one fresh Mixed cell per key; `__rt_mixed_from_value` copies string keys.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, sentinels};
use crate::codegen_support::try_handlers::EXCEPTION_GUARD_OWNER_OFFSET;

// The top 16 bytes hold the frame footer, so every slot ends at FRAME - 16.
const FRAME: usize = 128;
const NEEDLE: usize = 0;
const STRICT: usize = 8;
const CURSOR: usize = 16;
const SOURCE: usize = 24;
const CELL: usize = 32;
const KEY_LO: usize = 56;
const KEY_HI: usize = 64;
const MATCH_ALL: usize = 72;
const GUARD: usize = 80;
/// The result lives in the guard's owner word, so a grown array is guarded without a second store.
const OUTPUT: usize = GUARD + EXCEPTION_GUARD_OWNER_OFFSET;

/// Emits one equivalent instruction for the selected native ABI.
fn ins(emitter: &mut Emitter, arm: &str, x86: &str) {
    emitter.instruction(if emitter.target.arch == Arch::AArch64 { arm } else { x86 }); // keep the same operation on both native architectures
}

/// Borrows needle/source cells in ABI args 0/1 and strictness in arg 2; returns an owned
/// `array<mixed>` of keys, or zero when the source cell holds no array.
pub fn emit_array_keys_filtered(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(emitter.target, 1);
    let arg2 = abi::int_arg_reg_name(emitter.target, 2);
    let arm = emitter.target.arch == Arch::AArch64;

    emitter.blank();
    emitter.comment("--- runtime: array_keys_filtered ---");
    emitter.label_global("__rt_array_keys_filtered");
    abi::emit_frame_prologue(emitter, FRAME);
    abi::emit_store_to_sp(emitter, arg0, NEEDLE);
    abi::emit_store_to_sp(emitter, arg2, STRICT);

    // -- a wrapper called without the filter asks for every key --
    abi::emit_store_to_sp(emitter, arg1, SOURCE);
    abi::emit_reg_move(emitter, result, arg0);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    ins(emitter, "eor x9, x0, #2", "xor rax, 2");
    abi::emit_load_int_immediate(emitter, if arm { "x10" } else { "r10" }, sentinels::OMITTED_ARGUMENT_NAN_BITS);
    ins(emitter, "eor x10, x1, x10", "xor r10, rdi");
    ins(emitter, "orr x9, x9, x10", "or rax, r10");
    ins(emitter, "cmp x9, #0", "test rax, rax");
    ins(emitter, "cset x0, eq", "sete al");
    if !arm {
        emitter.instruction("movzx eax, al");                                   // widen the flag to the full result register
    }
    abi::emit_store_to_sp(emitter, result, MATCH_ALL);

    // -- open the source cell and refuse anything that is not an array --
    abi::emit_load_temporary_stack_slot(emitter, result, SOURCE);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    ins(emitter, "sub x9, x0, #4", "lea r10, [rax - 4]");
    ins(emitter, "cmp x9, #1", "cmp r10, 1");
    ins(emitter, "b.hi __rt_array_keys_filtered_invalid", "ja __rt_array_keys_filtered_invalid");
    abi::emit_store_to_sp(emitter, if arm { "x1" } else { "rdi" }, SOURCE);

    // -- allocate the result and mark its slots as owned Mixed cells --
    abi::emit_load_int_immediate(emitter, arg0, 8);
    abi::emit_load_int_immediate(emitter, arg1, 8);
    abi::emit_call_label(emitter, "__rt_array_new");
    ins(emitter, "ldr x9, [x0, #-8]", "mov r10, QWORD PTR [rax - 8]");
    ins(emitter, "mov x10, #0x80ff", "mov r11, 0xffffffff000080ff");
    ins(emitter, "and x9, x9, x10", "and r10, r11");
    ins(emitter, "orr x9, x9, #0x700", "or r10, 0x700");
    ins(emitter, "str x9, [x0, #-8]", "mov QWORD PTR [rax - 8], r10");
    // -- guard the result while the comparisons can throw --
    abi::emit_guard_owned_at_stack(emitter, result, "__rt_exception_release_owned", GUARD);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_store_to_sp(emitter, result, CURSOR);

    // -- describe the next element in a borrowed stack cell --
    emitter.label("__rt_array_keys_filtered_loop");
    abi::emit_load_temporary_stack_slot(emitter, arg0, SOURCE);
    abi::emit_load_temporary_stack_slot(emitter, arg1, CURSOR);
    abi::emit_call_label(emitter, "__rt_array_iter_next");
    ins(emitter, "cmn x0, #1", "cmp rax, -1");
    ins(emitter, "b.eq __rt_array_keys_filtered_done", "je __rt_array_keys_filtered_done");
    abi::emit_store_to_sp(emitter, result, CURSOR);
    let fields = if arm { ["x1", "x2", "x3", "x4", "x5"] } else { ["rcx", "rdx", "r8", "r9", "r10"] };
    for (reg, slot) in fields.into_iter().zip([KEY_LO, KEY_HI, CELL, CELL + 8, CELL + 16]) {
        abi::emit_store_to_sp(emitter, reg, slot);
    }

    // -- compare it with the filter value as === or == --
    abi::emit_load_temporary_stack_slot(emitter, result, MATCH_ALL);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_array_keys_filtered_match");
    abi::emit_load_temporary_stack_slot(emitter, result, STRICT);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_array_keys_filtered_loose");
    load_comparison_operands(emitter);
    abi::emit_call_label(emitter, "__rt_mixed_strict_eq");
    abi::emit_jump(emitter, "__rt_array_keys_filtered_compared");
    emitter.label("__rt_array_keys_filtered_loose");
    load_comparison_operands(emitter);
    abi::emit_call_label(emitter, "__rt_mixed_loose_eq");
    emitter.label("__rt_array_keys_filtered_compared");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_array_keys_filtered_loop");

    // -- box the matching key: a high word of -1 marks an integer key --
    emitter.label("__rt_array_keys_filtered_match");
    let (key_lo, key_hi, tag) = if arm { ("x1", "x2", "x0") } else { ("rdi", "rsi", "rax") };
    abi::emit_load_temporary_stack_slot(emitter, key_lo, KEY_LO);
    abi::emit_load_temporary_stack_slot(emitter, key_hi, KEY_HI);
    abi::emit_load_int_immediate(emitter, tag, 1);
    ins(emitter, "cmn x2, #1", "cmp rsi, -1");
    ins(emitter, "b.ne __rt_array_keys_filtered_box", "jne __rt_array_keys_filtered_box");
    abi::emit_load_int_immediate(emitter, tag, 0);
    abi::emit_load_int_immediate(emitter, key_hi, 0);
    emitter.label("__rt_array_keys_filtered_box");
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    abi::emit_reg_move(emitter, arg1, result);
    abi::emit_load_temporary_stack_slot(emitter, arg0, OUTPUT);
    abi::emit_call_label(emitter, "__rt_array_push_int");
    abi::emit_store_to_sp(emitter, result, OUTPUT);
    abi::emit_jump(emitter, "__rt_array_keys_filtered_loop");

    emitter.label("__rt_array_keys_filtered_invalid");
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_jump(emitter, "__rt_array_keys_filtered_return");
    emitter.label("__rt_array_keys_filtered_done");
    // -- hand the result to the caller: removing the guard clears its owner word --
    abi::emit_load_temporary_stack_slot(emitter, result, OUTPUT);
    abi::emit_store_to_sp(emitter, result, KEY_LO);
    abi::emit_unguard_owned_at_stack(emitter, GUARD);
    abi::emit_load_temporary_stack_slot(emitter, result, KEY_LO);
    emitter.label("__rt_array_keys_filtered_return");
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Passes the filter cell and the borrowed element cell to the shared comparison helpers.
fn load_comparison_operands(emitter: &mut Emitter) {
    abi::emit_load_temporary_stack_slot(emitter, abi::int_arg_reg_name(emitter.target, 0), NEEDLE);
    abi::emit_temporary_stack_address(emitter, abi::int_arg_reg_name(emitter.target, 1), CELL);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target compares before boxing a key and appends each fresh cell exactly once.
    #[test]
    fn filtered_keys_box_only_matches_on_every_target() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit_array_keys_filtered(&mut emitter);
            let asm = emitter.output();
            let compare = asm.find("__rt_mixed_loose_eq").unwrap();
            let boxed = asm.find("__rt_mixed_from_value").unwrap();
            let append = asm.find("__rt_array_push_int").unwrap();
            assert!(compare < boxed && boxed < append, "{target}");
            assert!(asm.contains("__rt_mixed_strict_eq"), "{target}");
            let guard = asm.find("__rt_exception_guard_owned").unwrap();
            let unguard = asm.find("__rt_exception_unguard_owned").unwrap();
            assert!(guard < compare && append < unguard, "{target}: comparisons run guarded");
            assert!(!asm.contains("__rt_incref"), "{target}: the source stays borrowed");
            assert!(!asm.contains("__rt_decref"), "{target}: result slots adopt the boxed keys");
        }
    }
}
