//! Purpose:
//! Emits `__rt_array_unique_mixed`, backing `array_unique()` over a packed `array<mixed>`.
//! Keeps each value's FIRST index, which is what PHP returns.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - PHP's default `SORT_STRING` mode treats two elements as duplicates when their STRING forms
//!   are equal, so `1`, `"1"` and `true` collapse while `"1"` and `"01"` stay apart. Each boxed
//!   element is rendered through `__rt_mixed_cast_string` and the rendering keys a second "seen"
//!   hash (the same design as `__rt_hash_to_hash_unique`); comparing the cell words instead would
//!   dedupe by cell identity.
//! - The rendering is released with `__rt_heap_free_safe` once the seen hash has its own copy;
//!   scratch-buffer renderings are skipped by that helper.
//! - Kept cells are retained and stored under their original integer index with the Mixed tag,
//!   so the result owns what it holds and the source is only borrowed.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const FRAME: usize = 96;
const SOURCE: usize = 0;
const RESULT: usize = 8;
const SEEN: usize = 16;
const INDEX: usize = 24;
const CELL: usize = 32;
const RENDER_LO: usize = 40;
const RENDER_HI: usize = 48;

/// Runtime value tag of a boxed Mixed cell stored in a hash entry.
const MIXED_TAG: i64 = 7;

/// Input: arg0 = packed `array<mixed>` (borrowed). Returns an owned `hash<int, mixed>`.
pub fn emit_array_unique_mixed(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arg = |emitter: &Emitter, index| abi::int_arg_reg_name(emitter.target, index);
    emitter.blank();
    emitter.comment("--- runtime: array_unique_mixed ---");
    emitter.label_global("__rt_array_unique_mixed");
    abi::emit_frame_prologue(emitter, FRAME);
    let arg0 = arg(emitter, 0);
    abi::emit_store_to_sp(emitter, arg0, SOURCE);

    for (slot, value_type) in [(RESULT, MIXED_TAG), (SEEN, 0)] {
        let (arg0, arg1) = (arg(emitter, 0), arg(emitter, 1));
        abi::emit_load_temporary_stack_slot(emitter, arg0, SOURCE);
        abi::emit_load_from_address(emitter, arg0, arg0, 0);
        match emitter.target.arch {
            Arch::AArch64 => emitter.instruction("add x0, x0, #8"),             // size the table for every element plus headroom
            Arch::X86_64 => emitter.instruction("add rdi, 8"),                  // size the table for every element plus headroom
        }
        abi::emit_load_int_immediate(emitter, arg1, value_type);
        abi::emit_call_label(emitter, "__rt_hash_new");
        abi::emit_store_to_sp(emitter, result, slot);
    }
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_store_to_sp(emitter, result, INDEX);

    emitter.label("__rt_array_unique_mixed_loop");
    abi::emit_load_temporary_stack_slot(emitter, result, SOURCE);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x10, [sp, #24]");                          // reload the element index
            emitter.instruction("ldr x11, [x0]");                               // load the element count from the array header
            emitter.instruction("cmp x10, x11");                                // has every element been visited?
            emitter.instruction("b.ge __rt_array_unique_mixed_done");           // finish once the scan reaches the element count
            emitter.instruction("add x0, x0, #24");                             // skip the array header to the boxed element slots
            emitter.instruction("ldr x0, [x0, x10, lsl #3]");                   // borrow the current boxed element cell
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10, QWORD PTR [rsp + 24]");               // reload the element index
            emitter.instruction("cmp r10, QWORD PTR [rax]");                    // has every element been visited?
            emitter.instruction("jge __rt_array_unique_mixed_done");            // finish once the scan reaches the element count
            emitter.instruction("mov rax, QWORD PTR [rax + 24 + r10*8]");       // borrow the current boxed element cell
            emitter.instruction("mov rdi, rax");                                // pass the cell in both string-cast input registers
        }
    }
    abi::emit_store_to_sp(emitter, result, CELL);
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");
    let (string, length) = abi::string_result_regs(emitter);
    abi::emit_store_to_sp(emitter, string, RENDER_LO);
    abi::emit_store_to_sp(emitter, length, RENDER_HI);

    // The rendering is the seen key; a string key never collides with an integer one.
    for (index, offset) in [(1, RENDER_LO), (2, RENDER_HI), (0, SEEN)] {
        let reg = arg(emitter, index);
        abi::emit_load_temporary_stack_slot(emitter, reg, offset);
    }
    abi::emit_call_label(emitter, "__rt_hash_get");
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_array_unique_mixed_next");

    for (index, offset) in [(1, RENDER_LO), (2, RENDER_HI), (0, SEEN)] {
        let reg = arg(emitter, index);
        abi::emit_load_temporary_stack_slot(emitter, reg, offset);
    }
    for (index, value) in [(3, 1), (4, 0), (5, 0)] {
        let reg = arg(emitter, index);
        abi::emit_load_int_immediate(emitter, reg, value);
    }
    abi::emit_call_label(emitter, "__rt_hash_set");
    abi::emit_store_to_sp(emitter, result, SEEN);

    abi::emit_load_temporary_stack_slot(emitter, result, CELL);
    abi::emit_call_label(emitter, "__rt_incref");
    for (index, offset) in [(1, INDEX), (3, CELL), (0, RESULT)] {
        let reg = arg(emitter, index);
        abi::emit_load_temporary_stack_slot(emitter, reg, offset);
    }
    for (index, value) in [(2, -1), (4, 0), (5, MIXED_TAG)] {
        let reg = arg(emitter, index);
        abi::emit_load_int_immediate(emitter, reg, value);
    }
    abi::emit_call_label(emitter, "__rt_hash_set");
    abi::emit_store_to_sp(emitter, result, RESULT);

    emitter.label("__rt_array_unique_mixed_next");
    abi::emit_load_temporary_stack_slot(emitter, result, RENDER_LO);
    abi::emit_call_label(emitter, "__rt_heap_free_safe");
    abi::emit_load_temporary_stack_slot(emitter, result, INDEX);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("add x0, x0, #1"),                 // advance to the next boxed element
        Arch::X86_64 => emitter.instruction("add rax, 1"),                      // advance to the next boxed element
    }
    abi::emit_store_to_sp(emitter, result, INDEX);
    abi::emit_jump(emitter, "__rt_array_unique_mixed_loop");

    emitter.label("__rt_array_unique_mixed_done");
    abi::emit_load_temporary_stack_slot(emitter, result, SEEN);
    abi::emit_call_label(emitter, "__rt_decref_hash");
    abi::emit_load_temporary_stack_slot(emitter, result, RESULT);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target dedupes by string rendering and releases its scratch table.
    #[test]
    fn boxed_unique_keys_on_string_renderings_on_every_target() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit_array_unique_mixed(&mut emitter);
            let asm = emitter.output();
            for helper in [
                "__rt_mixed_cast_string",
                "__rt_hash_get",
                "__rt_hash_set",
                "__rt_incref",
                "__rt_heap_free_safe",
                "__rt_decref_hash",
            ] {
                assert!(asm.contains(helper), "{target}: {helper}");
            }
        }
    }
}
