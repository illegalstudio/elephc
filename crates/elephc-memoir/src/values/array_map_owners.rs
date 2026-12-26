//! Purpose:
//! Stages the physical array and callback-result owners for native boxed array mapping.
//!
//! Called from:
//! - The compiler runtime traverses a snapshot and supplies the callback and insertion order.
//!
//! Key details:
//! - The source snapshot has its own box for COW isolation.
//! - A descriptor result transfers its owned Mixed cell directly.
//! - Boxing an owned direct string releases the original bytes after publication.

use super::mixed_boxing;
use crate::{abi, Arch, Emitter, FrameOffset, layout::emit_branch_if_null_container};

/// Physical spills used while adopting the callback result.
pub struct CallbackResultSlots {
    /// Preserves the raw return word, including owned string pointers.
    pub raw: FrameOffset,
    /// Holds the callback's declared physical result tag.
    pub tag: FrameOffset,
    /// Indicates whether a direct string result owns its bytes.
    pub kind: FrameOffset,
    /// Publishes the boxed result before retiring the raw owner.
    pub boxed: FrameOffset,
}

/// Validates the unboxed source and acquires a new box, not another reference to its mutable box.
pub fn emit_snapshot(emitter: &mut impl Emitter, layout: FrameOffset, payload: FrameOffset) {
    let invalid = "__rt_array_map_boxed_invalid";
    match emitter.arch() {
        Arch::AArch64 => {
            crate::emit_compare_value_tag_range(emitter, "x9", "x0", crate::ARRAY_VALUE_TAGS); // accept packed and hash tags only
            emitter.instruction(&format!("b.hi {invalid}"));                    // return no result before acquiring any owner
            emit_branch_if_null_container(emitter, "x1", "x9", invalid);
            abi::store_at_offset(emitter, "x0", layout.bytes());
            abi::store_at_offset(emitter, "x1", payload.bytes());
            emitter.instruction("mov x2, #0");                                  // array payloads have no high word
        }
        Arch::X86_64 => {
            crate::emit_compare_value_tag_range(emitter, "r10", "rax", crate::ARRAY_VALUE_TAGS); // validate before allocating a snapshot or result
            emitter.instruction(&format!("ja {invalid}"));                      // let the caller report a catchable argument TypeError
            emit_branch_if_null_container(emitter, "rdi", "r10", invalid);
            abi::store_at_offset(emitter, "rax", layout.bytes());
            abi::store_at_offset(emitter, "rdi", payload.bytes());
            emitter.instruction("xor esi, esi");                                // array payloads have no high word
        }
    }
    mixed_boxing::emit_prepared(emitter);
}

/// Acquires an existing Mixed input cell or boxes a raw entry without consuming the source owner.
pub fn emit_acquire_input(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::MIXED); // existing boxed cells need only another owner
            emitter.instruction("b.ne __rt_array_map_boxed_box_input");         // raw values must be boxed using their real tag
            emitter.instruction("mov x0, x1");                                  // retain the source's Mixed pointer
        }
        Arch::X86_64 => {
            crate::emit_compare_value_tag(emitter, "rdx", crate::ValueTag::MIXED); // distinguish boxed cells from raw values
            emitter.instruction("mov rax, rdx");                                // Mixed construction receives the element tag in rax
            emitter.instruction("jne __rt_array_map_boxed_box_input");          // construct a new box for raw entries
            emitter.instruction("mov rax, rdi");                                // the retain helper receives the Mixed pointer in rax
        }
    }
    abi::emit_call_label(emitter, "__rt_incref");
    abi::emit_jump(emitter, "__rt_array_map_boxed_input_ready");
    emitter.label("__rt_array_map_boxed_box_input");
    mixed_boxing::emit_prepared(emitter);
    emitter.label("__rt_array_map_boxed_input_ready");
}

/// Normalizes descriptor Mixed results or the existing direct scalar/string callback return ABI.
pub fn emit_box_result(emitter: &mut impl Emitter, slots: CallbackResultSlots) {
    let ready = "__rt_array_map_boxed_output_ready";
    let result = abi::int_result_reg(emitter);
    abi::store_at_offset(emitter, result, slots.raw.bytes());
    let tag = abi::secondary_scratch_reg(emitter);
    abi::load_at_offset(emitter, tag, slots.tag.bytes());
    match emitter.arch() {
        Arch::AArch64 => {
            crate::emit_compare_value_tag(emitter, "x10", crate::ValueTag::MIXED); // descriptor callbacks already return an owned Mixed cell
            emitter.instruction(&format!("b.eq {ready}"));                      // transfer that owner without nesting another box
            crate::emit_compare_value_tag(emitter, "x10", crate::ValueTag::STRING); // string callbacks return their payload in x1/x2
            emitter.instruction("b.eq __rt_array_map_boxed_box_output");        // preserve the existing string pair
            emitter.instruction("mov x1, x0");                                  // move an integer or boolean into the box payload
            emitter.instruction("mov x2, #0");                                  // scalar results have no high word
            emitter.label("__rt_array_map_boxed_box_output");
            emitter.instruction("mov x0, x10");                                 // use the direct callback's declared scalar or string tag
        }
        Arch::X86_64 => {
            crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::MIXED); // descriptor results already own their returned box
            emitter.instruction(&format!("je {ready}"));                        // preserve that exact Mixed result owner
            emitter.instruction("mov rdi, rax");                                // both scalars and strings use rax for their low word
            emitter.instruction("xor esi, esi");                                // scalar results have no high word
            crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::STRING); // strings also carry their length in rdx
            emitter.instruction("jne __rt_array_map_boxed_box_output");         // skip string-only return registers for scalar callbacks
            emitter.instruction("mov rsi, rdx");                                // preserve the returned string length
            emitter.label("__rt_array_map_boxed_box_output");
            emitter.instruction("mov rax, r10");                                // pass the scalar or string tag to Mixed construction
        }
    }
    let string_pointer = abi::string_result_regs(emitter).0;
    if emitter.arch() == Arch::AArch64 {
        abi::store_at_offset(emitter, string_pointer, slots.raw.bytes());
    }
    mixed_boxing::emit_prepared(emitter);
    abi::store_at_offset(emitter, result, slots.boxed.bytes());
    abi::load_at_offset(emitter, result, slots.kind.bytes());
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #2");                                  // owned direct strings must release their previous payload copy
            emitter.instruction("b.ne __rt_array_map_boxed_reload_output");     // borrowed strings and scalar values have no owner to release
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, 2");                                  // kind two denotes an owned direct string pair
            emitter.instruction("jne __rt_array_map_boxed_reload_output");      // borrowed strings and scalar results need no release
        }
    }
    abi::load_at_offset(emitter, result, slots.raw.bytes());
    abi::emit_call_label(emitter, "__rt_heap_free_safe");
    emitter.label("__rt_array_map_boxed_reload_output");
    abi::load_at_offset(emitter, result, slots.boxed.bytes());
    emitter.label(ready);
}

/// Transfers the mapped owner to its original source key, persisting string-key bytes in the hash.
pub fn emit_insert_result(emitter: &mut impl Emitter, hash: FrameOffset, key: [FrameOffset; 2], value: FrameOffset) {
    for (index, offset) in [hash, key[0], key[1], value].into_iter().enumerate() {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter, index), offset.bytes());
    }
    crate::frame_owners::emit_clear(emitter, value);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter, 4), 0);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter, 5), 7);
    abi::emit_call_label(emitter, "__rt_hash_set");
    abi::store_at_offset(emitter, abi::int_result_reg(emitter), hash.bytes());
}
