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
//! - The rendering can run a throwing `__toString()`, so the loop runs as
//!   `__rt_array_unique_mixed_body` under `super::cast_boundary`. The body publishes the result
//!   and seen tables into the boundary's context block, which releases both before a throw
//!   propagates.

use super::cast_boundary::{self, CastBoundary};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const FRAME: usize = 96;
const SOURCE: usize = 0;
const RESULT: usize = 8;
const SEEN: usize = 16;
const INDEX: usize = 24;
const CELL: usize = 32;
const RENDER_LO: usize = 40;
const RENDER_HI: usize = 48;
const CTX: usize = 56;

/// Context fields shared with the boundary: the borrowed source, then the two owned tables.
const FIELD_SOURCE: usize = 0;
const FIELD_RESULT: usize = 1;
const FIELD_SEEN: usize = 2;

/// Runtime value tag of a boxed Mixed cell stored in a hash entry.
const MIXED_TAG: i64 = 7;

/// Input: arg0 = packed `array<mixed>` (borrowed). Returns an owned `hash<int, mixed>`.
pub fn emit_array_unique_mixed(emitter: &mut Emitter) {
    cast_boundary::emit_cast_boundary(emitter, &CastBoundary {
        name: "__rt_array_unique_mixed",
        inputs: 1,
        fields: 3,
        owned: &[FIELD_RESULT, FIELD_SEEN],
        result: FIELD_RESULT,
        release_on_success: &[(FIELD_SEEN, "__rt_decref_hash")],
    });
    emit_body(emitter);
}

/// Input: the boundary's context block. Fills its result and seen fields.
fn emit_body(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arg = |emitter: &Emitter, index| abi::int_arg_reg_name(emitter.target, index);
    emitter.blank();
    emitter.comment("--- runtime: array_unique_mixed body ---");
    emitter.label_global("__rt_array_unique_mixed_body");
    abi::emit_frame_prologue(emitter, FRAME);
    cast_boundary::emit_save_context(emitter, CTX);
    cast_boundary::emit_load_field(emitter, result, CTX, FIELD_SOURCE);
    abi::emit_store_to_sp(emitter, result, SOURCE);

    for (slot, field, value_type) in [(RESULT, FIELD_RESULT, MIXED_TAG), (SEEN, FIELD_SEEN, 0)] {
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
        cast_boundary::emit_publish_result(emitter, CTX, field);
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
    cast_boundary::emit_publish_result(emitter, CTX, FIELD_SEEN);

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
    cast_boundary::emit_publish_result(emitter, CTX, FIELD_RESULT);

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
            let (boundary, body) = asm.split_once("__rt_array_unique_mixed_body:").unwrap();
            assert_eq!(boundary.matches("__rt_cleanup_invoke").count(), 3, "{target}: guarded body plus one guarded release per owned table");
            assert!(boundary.contains("__rt_throw_current"), "{target}");
            assert!(body.contains("__rt_mixed_cast_string"), "{target}");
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
