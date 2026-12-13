//! Purpose:
//! Emits the `__rt_array_fill_keys_mixed` runtime helper: `array_fill_keys()` and
//! `array_combine()` over a packed `array<mixed>` of keys.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - PHP turns every non-integer key into its string form and then applies the usual
//!   numeric-string normalization, so each boxed key goes through `__rt_mixed_cast_string`
//!   and `__rt_hash_normalize_key`: `1` and `"1"` and `true` all become key `1`, `false` and
//!   `null` become `""`, `1.5` becomes `"1.5"`, and an array warns and becomes `"Array"`.
//! - The cast result is released with `__rt_heap_free_safe` after the insert, which persists
//!   its own copy of a string key; scratch-buffer renderings are skipped by that helper.
//! - A refcounted fill payload is retained once per insert, as `__rt_array_fill_keys_refcounted`
//!   does, because every entry of the result owns it.
//! - In combine mode the payload argument is a values array of 8-byte slots, read at the key's
//!   index without a bound check: `lower_array_combine()` throws PHP's `ValueError` on a
//!   length mismatch before the call.
//! - The cast can run a throwing `__toString()`, so the loop runs as
//!   `__rt_array_fill_keys_mixed_body` under `super::cast_boundary`. The body publishes the
//!   result hash into the boundary's context block, which releases it before a throw propagates.

use super::cast_boundary::{self, CastBoundary};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const FRAME: usize = 112;
const CTX: usize = 88;
const KEYS: usize = 0;
const VALUE: usize = 8;
const TAG: usize = 16;
const RETAIN: usize = 24;
const HASH: usize = 32;
const INDEX: usize = 40;
const CAST_PTR: usize = 48;
const KEY_LO: usize = 56;
const KEY_HI: usize = 64;
const COMBINE: usize = 72;
const CURRENT: usize = 80;

/// Context fields shared with the boundary: the five inputs in argument order, then the hash.
const FIELD_HASH: usize = 5;

/// Emits one target instruction chosen by architecture.
fn ins(emitter: &mut Emitter, aarch64: &str, x86_64: &str) {
    emitter.instruction(if emitter.target.arch == Arch::AArch64 { aarch64 } else { x86_64 }); // emit the shared operation for the host ABI
}

/// Inputs: arg0 = packed `array<mixed>` of keys (borrowed), arg1 = fill payload word (or, in
/// combine mode, a borrowed values array of 8-byte slots), arg2 = result value_type tag,
/// arg3 = 1 to retain the payload per entry, arg4 = 1 for combine mode. Returns a new hash.
pub fn emit_array_fill_keys_mixed(emitter: &mut Emitter) {
    cast_boundary::emit_cast_boundary(emitter, &CastBoundary {
        name: "__rt_array_fill_keys_mixed",
        inputs: 5,
        fields: 6,
        owned: &[FIELD_HASH],
        result: FIELD_HASH,
        release_on_success: &[],
    });
    emit_body(emitter);
}

/// Input: the boundary's context block. Fills its hash field.
fn emit_body(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arg = |emitter: &Emitter, index| abi::int_arg_reg_name(emitter.target, index);
    emitter.blank();
    emitter.comment("--- runtime: array_fill_keys_mixed body ---");
    emitter.label_global("__rt_array_fill_keys_mixed_body");
    abi::emit_frame_prologue(emitter, FRAME);
    cast_boundary::emit_save_context(emitter, CTX);
    for (field, offset) in [(0, KEYS), (1, VALUE), (2, TAG), (3, RETAIN), (4, COMBINE)] {
        cast_boundary::emit_load_field(emitter, result, CTX, field);
        abi::emit_store_to_sp(emitter, result, offset);
    }

    // The hash grows on demand, so the key count plus headroom is only a starting capacity.
    let (arg0, arg1) = (arg(emitter, 0), arg(emitter, 1));
    abi::emit_load_temporary_stack_slot(emitter, arg0, KEYS);
    abi::emit_load_from_address(emitter, arg0, arg0, 0);
    ins(emitter, "add x0, x0, #16", "add rdi, 16");                             // start with room for every key plus the minimum bucket count
    abi::emit_load_temporary_stack_slot(emitter, arg1, TAG);
    abi::emit_call_label(emitter, "__rt_hash_new");
    abi::emit_store_to_sp(emitter, result, HASH);
    cast_boundary::emit_publish_result(emitter, CTX, FIELD_HASH);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_store_to_sp(emitter, result, INDEX);

    emitter.label("__rt_array_fill_keys_mixed_loop");
    abi::emit_load_temporary_stack_slot(emitter, result, KEYS);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x10, [sp, #40]");                          // reload the key index
            emitter.instruction("ldr x11, [x0]");                               // load the key count from the array header
            emitter.instruction("cmp x10, x11");                                // has every key been inserted?
            emitter.instruction("b.ge __rt_array_fill_keys_mixed_done");        // finish once the scan reaches the key count
            emitter.instruction("add x0, x0, #24");                             // skip the array header to the boxed key slots
            emitter.instruction("ldr x0, [x0, x10, lsl #3]");                   // borrow the current boxed key cell
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10, QWORD PTR [rsp + 40]");               // reload the key index
            emitter.instruction("cmp r10, QWORD PTR [rax]");                    // has every key been inserted?
            emitter.instruction("jge __rt_array_fill_keys_mixed_done");         // finish once the scan reaches the key count
            emitter.instruction("mov rax, QWORD PTR [rax + 24 + r10*8]");       // borrow the current boxed key cell
            emitter.instruction("mov rdi, rax");                                // pass the cell in both string-cast input registers
        }
    }
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");
    let (string, length) = abi::string_result_regs(emitter);
    abi::emit_store_to_sp(emitter, string, CAST_PTR);
    abi::emit_call_label(emitter, "__rt_hash_normalize_key");
    abi::emit_store_to_sp(emitter, string, KEY_LO);
    abi::emit_store_to_sp(emitter, length, KEY_HI);

    abi::emit_load_temporary_stack_slot(emitter, result, VALUE);
    abi::emit_store_to_sp(emitter, result, CURRENT);
    abi::emit_load_temporary_stack_slot(emitter, result, COMBINE);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_array_fill_keys_mixed_retain");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x0, [sp, #8]");                            // reload the borrowed values array
            emitter.instruction("ldr x10, [sp, #40]");                          // reload the key index, which selects the value
            emitter.instruction("add x0, x0, #24");                             // skip the values array header to its 8-byte slots
            emitter.instruction("ldr x0, [x0, x10, lsl #3]");                   // load the value paired with this key
        }
        Arch::X86_64 => {
            emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                // reload the borrowed values array
            emitter.instruction("mov r10, QWORD PTR [rsp + 40]");               // reload the key index, which selects the value
            emitter.instruction("mov rax, QWORD PTR [rax + 24 + r10*8]");       // load the value paired with this key
        }
    }
    abi::emit_store_to_sp(emitter, result, CURRENT);
    emitter.label("__rt_array_fill_keys_mixed_retain");
    abi::emit_load_temporary_stack_slot(emitter, result, RETAIN);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_array_fill_keys_mixed_insert");
    abi::emit_load_temporary_stack_slot(emitter, result, CURRENT);
    abi::emit_call_label(emitter, "__rt_incref");
    emitter.label("__rt_array_fill_keys_mixed_insert");
    for (index, offset) in [(1, KEY_LO), (2, KEY_HI), (3, CURRENT), (5, TAG), (0, HASH)] {
        let reg = arg(emitter, index);
        abi::emit_load_temporary_stack_slot(emitter, reg, offset);
    }
    let reg = arg(emitter, 4);
    abi::emit_load_int_immediate(emitter, reg, 0);
    abi::emit_call_label(emitter, "__rt_hash_set");
    abi::emit_store_to_sp(emitter, result, HASH);
    cast_boundary::emit_publish_result(emitter, CTX, FIELD_HASH);
    abi::emit_load_temporary_stack_slot(emitter, result, CAST_PTR);
    abi::emit_call_label(emitter, "__rt_heap_free_safe");
    abi::emit_load_temporary_stack_slot(emitter, result, INDEX);
    ins(emitter, "add x0, x0, #1", "add rax, 1");                               // advance to the next boxed key
    abi::emit_store_to_sp(emitter, result, INDEX);
    abi::emit_jump(emitter, "__rt_array_fill_keys_mixed_loop");

    emitter.label("__rt_array_fill_keys_mixed_done");
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target casts, normalizes, inserts and releases each boxed key.
    #[test]
    fn mixed_keys_go_through_string_cast_and_normalization_on_every_target() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit_array_fill_keys_mixed(&mut emitter);
            let asm = emitter.output();
            let (boundary, body) = asm.split_once("__rt_array_fill_keys_mixed_body:").unwrap();
            assert_eq!(boundary.matches("__rt_cleanup_invoke").count(), 2, "{target}: guarded body plus one guarded release per owned table");
            assert!(boundary.contains("__rt_throw_current"), "{target}");
            assert!(body.contains("__rt_mixed_cast_string"), "{target}");
            for helper in [
                "__rt_mixed_cast_string",
                "__rt_hash_normalize_key",
                "__rt_hash_set",
                "__rt_heap_free_safe",
                "__rt_incref",
            ] {
                assert!(asm.contains(helper), "{target}: {helper}");
            }
        }
    }
}
