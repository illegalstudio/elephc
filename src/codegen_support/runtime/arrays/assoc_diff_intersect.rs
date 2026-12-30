//! Purpose:
//! Emits key/value membership filtering for array_diff_assoc and array_intersect_assoc.
//!
//! Called from:
//! - The managed native runtime emitter.
//!
//! Key details:
//! - Matching values use PHP string conversion.
//! - Memoir keeps both inputs, each conversion and the partial result alive across callbacks.

use elephc_memoir::values::mixed_boxing;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use elephc_memoir::{
    TargetAbi,
    hash_layout::{self, HeaderField},
    values::hash_comparison::HashComparisonOwners,
};

const INPUTS: [usize; 2] = [HashComparisonOwners::BYTES, HashComparisonOwners::BYTES + 8];
const FLAGS: usize = HashComparisonOwners::BYTES + 16;
const CURSOR: usize = FLAGS + 8;
const KEY: [usize; 2] = [CURSOR + 8, CURSOR + 16];
const LEFT: [usize; 3] = [CURSOR + 24, CURSOR + 32, CURSOR + 40];
const RIGHT: [usize; 3] = [CURSOR + 48, CURSOR + 56, CURSOR + 64];
const LENGTHS: [usize; 2] = [CURSOR + 72, CURSOR + 80];
const EQUAL: usize = CURSOR + 88;
const FRAME_BYTES: usize = (EQUAL + 8 + 16).next_multiple_of(16);
const OWNERS: HashComparisonOwners = HashComparisonOwners::new(FRAME_BYTES);

const LOOP: &str = "__rt_assoc_diff_intersect_loop";
const DONE: &str = "__rt_assoc_diff_intersect_done";
const MISSING: &str = "__rt_assoc_diff_intersect_nomatch";
const DECIDE: &str = "__rt_assoc_diff_intersect_decide";

/// Emits the shared two-array operation and returns one owned hash.
pub fn emit_assoc_diff_intersect(emitter: &mut Emitter) {
    let args: [_; 6] = std::array::from_fn(|index| abi::int_arg_reg_name(emitter.target, index));
    let result = abi::int_result_reg(emitter);
    let scratch = emitter.secondary_scratch_reg();
    emitter.blank();
    emitter.label_global("__rt_assoc_diff_intersect");
    abi::emit_frame_prologue(emitter, FRAME_BYTES);
    for (reg, offset) in args.into_iter().zip([INPUTS[0], INPUTS[1], FLAGS]) {
        emitter.emit_store_to_sp(reg, offset);
    }
    OWNERS.emit_begin(emitter);
    for (operand, input) in INPUTS.into_iter().enumerate() {
        OWNERS.emit_acquire_input(emitter, operand, input, FLAGS);
    }
    OWNERS.emit_load_input(emitter, 0, scratch);
    hash_layout::emit_load_header_field(emitter, args[0], scratch, HeaderField::Capacity);
    hash_layout::emit_load_header_field(emitter, args[1], scratch, HeaderField::ValueType);
    abi::emit_call_label(emitter, "__rt_hash_new");
    OWNERS.emit_save_output(emitter);
    abi::emit_load_int_immediate(emitter, result, 0);
    emitter.emit_store_to_sp(result, CURSOR);

    emitter.label(LOOP);
    OWNERS.emit_load_input(emitter, 0, args[0]);
    emitter.emit_load_temporary_stack_slot(args[1], CURSOR);
    abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
    let (iteration_registers, lookup_registers) = match emitter.target.arch {
        Arch::AArch64 => (["x1", "x2", "x3", "x4", "x5"], ["x1", "x2", "x3"]),
        Arch::X86_64 => (["rdi", "rdx", "rcx", "r8", "r9"], ["rdi", "rsi", "rcx"]),
    };
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("cmn x0, #1"),                    // the cursor is -1 at the end of iteration
        Arch::X86_64 => emitter.instruction("cmp rax, -1"),                     // the cursor is -1 at the end of iteration
    }
    abi::emit_branch_if_equal_wide(emitter, DONE);
    emitter.emit_store_to_sp(result, CURSOR);
    for (reg, offset) in iteration_registers.into_iter().zip(KEY.into_iter().chain(LEFT)) {
        emitter.emit_store_to_sp(reg, offset);
    }
    OWNERS.emit_load_input(emitter, 1, args[0]);
    emitter.emit_load_temporary_stack_slot(args[1], KEY[0]);
    emitter.emit_load_temporary_stack_slot(args[2], KEY[1]);
    abi::emit_call_label(emitter, "__rt_hash_get");
    abi::emit_branch_if_int_result_zero(emitter, MISSING);
    for (reg, offset) in lookup_registers.into_iter().zip(RIGHT) {
        emitter.emit_store_to_sp(reg, offset);
    }
    let payload_registers = match emitter.target.arch {
        Arch::AArch64 => ["x1", "x2", "x0"],
        Arch::X86_64 => ["rdi", "rsi", "rax"],
    };
    for (operand, slots) in [LEFT, RIGHT].into_iter().enumerate() {
        for (reg, offset) in payload_registers.into_iter().zip(slots) {
            emitter.emit_load_temporary_stack_slot(reg, offset);
        }
        mixed_boxing::emit_prepared(emitter);
        OWNERS.emit_cast_operand(emitter, operand, LENGTHS[operand]);
    }
    OWNERS.emit_compare(emitter, LENGTHS, EQUAL);
    abi::emit_jump(emitter, DECIDE);

    emitter.label(MISSING);
    abi::emit_load_int_immediate(emitter, result, 0);
    emitter.label(DECIDE);
    emitter.emit_load_temporary_stack_slot(scratch, FLAGS);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("and x10, x10, #1");                            // extract the expected match bit
            emitter.instruction("cmp x0, x10");                                 // keep matching pairs for intersect, absent pairs for diff
        }
        Arch::X86_64 => {
            emitter.instruction("and r10d, 1");                                 // extract the expected match bit
            emitter.instruction("cmp rax, r10");                                // keep matching pairs for intersect, absent pairs for diff
        }
    }
    abi::emit_branch_if_not_equal_wide(emitter, LOOP);
    OWNERS.emit_insert_selected(emitter, KEY, LEFT);
    abi::emit_jump(emitter, LOOP);

    emitter.label(DONE);
    OWNERS.emit_finish(emitter, EQUAL);
    abi::emit_frame_restore(emitter, FRAME_BYTES);
    abi::emit_return(emitter);
}
