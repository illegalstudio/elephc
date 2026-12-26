//! Purpose:
//! Emits the `__rt_array_is_list` runtime helper assembly for array_is_list.
//! Determines whether a PHP array value has sequential integer keys 0..n-1 in insertion order.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Indexed arrays are always lists; hashes are walked through the insertion-order chain; boxed mixed cells are unwrapped once.

use crate::codegen_support::runtime::arrays::hash_layout;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::sentinels::emit_branch_if_null_container;

/// array_is_list: report whether a container is a PHP list (keys 0..n-1 in order).
/// Input:  x0 = container pointer (indexed array, hash, or boxed mixed cell)
/// Output: x0 = 1 when the value is a list, 0 otherwise
///
/// Indexed arrays are always lists. Hash tables are walked along the insertion-order
/// chain, requiring every key to be the integer matching its position. Boxed mixed
/// cells holding an array payload are unwrapped once and re-dispatched.
pub fn emit_array_is_list(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_is_list_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_is_list ---");
    emitter.label_global("__rt_array_is_list");
    elephc_memoir::heap_kind::emit_load_metadata(emitter, "x9", "x0");
    elephc_memoir::heap_kind::emit_extract_kind_byte(emitter, "x9", "x9");
    elephc_memoir::heap_kind::emit_compare_kind(emitter, "x9", elephc_memoir::layout::ARRAY_KIND);                                          // is the value an indexed array?
    emitter.instruction("b.eq __rt_array_is_list_one");                         // indexed arrays are always lists
    elephc_memoir::heap_kind::emit_compare_kind(emitter, "x9", elephc_memoir::layout::MIXED_KIND);                                          // is the value a boxed mixed cell?
    emitter.instruction("b.eq __rt_array_is_list_mixed");                       // mixed cells must be unwrapped before inspection
    elephc_memoir::heap_kind::emit_compare_kind(emitter, "x9", elephc_memoir::layout::HASH_KIND); // is the value an associative hash?
    emitter.instruction("b.ne __rt_array_is_list_zero");                        // any other kind is not a PHP array
    emitter.comment("-- walk the hash insertion-order chain checking keys 0,1,2,... --");
    emitter.instruction("mov x10, #0");                                         // expected next integer key starts at 0
    hash_layout::emit_load_header_field(emitter, "x11", "x0", hash_layout::HeaderField::Head);
    emitter.label("__rt_array_is_list_loop");
    emitter.instruction("cmn x11, #1");                                         // has the insertion chain reached its end (slot == -1)?
    emitter.instruction("b.eq __rt_array_is_list_one");                         // all keys matched 0..n-1 in order, including the empty hash
    hash_layout::emit_entry_address(emitter, "x12", "x0", "x11");
    hash_layout::emit_load_entry_field(emitter, "x13", "x12", hash_layout::EntryField::KeyHigh);
    emitter.instruction("cmn x13, #1");                                         // is this entry keyed by an integer?
    emitter.instruction("b.ne __rt_array_is_list_zero");                        // a string key cannot appear in a list
    hash_layout::emit_load_entry_field(emitter, "x14", "x12", hash_layout::EntryField::KeyLow);
    emitter.instruction("cmp x14, x10");                                        // does the key equal the expected position?
    emitter.instruction("b.ne __rt_array_is_list_zero");                        // a gap or reorder breaks list shape
    emitter.instruction("add x10, x10, #1");                                    // advance the expected position
    hash_layout::emit_load_entry_field(emitter, "x11", "x12", hash_layout::EntryField::Next);
    emitter.instruction("b __rt_array_is_list_loop");                           // continue checking the next entry
    emitter.label("__rt_array_is_list_mixed");
    elephc_memoir::layout::emit_load_mixed_tag(emitter, "x9", "x0");
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::INDEXED_ARRAY);
    emitter.instruction("b.eq __rt_array_is_list_unwrap");                      // unwrap indexed array payloads
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::ASSOC_ARRAY);
    emitter.instruction("b.eq __rt_array_is_list_unwrap");                      // unwrap associative array payloads
    emitter.instruction("b __rt_array_is_list_zero");                           // non-array mixed payloads are not lists
    emitter.label("__rt_array_is_list_unwrap");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emit_branch_if_null_container(emitter, "x0", "x9", "__rt_array_is_list_zero");
    emitter.instruction("b __rt_array_is_list");                                // re-dispatch on the unboxed container
    emitter.label("__rt_array_is_list_one");
    emitter.instruction("mov x0, #1");                                          // result: the value is a list
    emitter.instruction("ret");                                                 // return to caller
    emitter.label("__rt_array_is_list_zero");
    emitter.instruction("mov x0, #0");                                          // result: the value is not a list
    emitter.instruction("ret");                                                 // return to caller
}

/// x86_64 Linux implementation of `__rt_array_is_list`.
/// Input:  rdi = container pointer
/// Output: rax = 1 when the value is a list, 0 otherwise
fn emit_array_is_list_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_is_list ---");
    emitter.label_global("__rt_array_is_list");
    elephc_memoir::heap_kind::emit_load_kind_byte(emitter, "eax", "rdi");
    elephc_memoir::heap_kind::emit_compare_kind(emitter, "eax", elephc_memoir::layout::ARRAY_KIND);                                          // is the value an indexed array?
    emitter.instruction("je __rt_array_is_list_one");                           // indexed arrays are always lists
    elephc_memoir::heap_kind::emit_compare_kind(emitter, "eax", elephc_memoir::layout::MIXED_KIND);                                          // is the value a boxed mixed cell?
    emitter.instruction("je __rt_array_is_list_mixed");                         // mixed cells must be unwrapped before inspection
    elephc_memoir::heap_kind::emit_compare_kind(emitter, "eax", elephc_memoir::layout::HASH_KIND); // is the value an associative hash?
    emitter.instruction("jne __rt_array_is_list_zero");                         // any other kind is not a PHP array
    emitter.comment("-- walk the hash insertion-order chain checking keys 0,1,2,... --");
    emitter.instruction("xor r10, r10");                                        // expected next integer key starts at 0
    hash_layout::emit_load_header_field(emitter, "r11", "rdi", hash_layout::HeaderField::Head);
    emitter.label("__rt_array_is_list_loop");
    emitter.instruction("cmp r11, -1");                                         // has the insertion chain reached its end?
    emitter.instruction("je __rt_array_is_list_one");                           // all keys matched 0..n-1 in order, including the empty hash
    hash_layout::emit_entry_address(emitter, "rcx", "rdi", "r11");
    hash_layout::emit_load_entry_field(emitter, "r8", "rcx", hash_layout::EntryField::KeyHigh);
    emitter.instruction("cmp r8, -1");                                          // is this entry keyed by an integer?
    emitter.instruction("jne __rt_array_is_list_zero");                         // a string key cannot appear in a list
    hash_layout::emit_load_entry_field(emitter, "r9", "rcx", hash_layout::EntryField::KeyLow);
    emitter.instruction("cmp r9, r10");                                         // does the key equal the expected position?
    emitter.instruction("jne __rt_array_is_list_zero");                         // a gap or reorder breaks list shape
    emitter.instruction("add r10, 1");                                          // advance the expected position
    hash_layout::emit_load_entry_field(emitter, "r11", "rcx", hash_layout::EntryField::Next);
    emitter.instruction("jmp __rt_array_is_list_loop");                         // continue checking the next entry
    emitter.label("__rt_array_is_list_mixed");
    elephc_memoir::layout::emit_load_mixed_tag(emitter, "rax", "rdi");
    elephc_memoir::emit_compare_value_tag(emitter, "rax", elephc_memoir::ValueTag::INDEXED_ARRAY);
    emitter.instruction("je __rt_array_is_list_unwrap");                        // unwrap indexed array payloads
    elephc_memoir::emit_compare_value_tag(emitter, "rax", elephc_memoir::ValueTag::ASSOC_ARRAY);
    emitter.instruction("je __rt_array_is_list_unwrap");                        // unwrap associative array payloads
    emitter.instruction("jmp __rt_array_is_list_zero");                         // non-array mixed payloads are not lists
    emitter.label("__rt_array_is_list_unwrap");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rdi", "rdi");
    emit_branch_if_null_container(emitter, "rdi", "r10", "__rt_array_is_list_zero");
    emitter.instruction("jmp __rt_array_is_list");                              // re-dispatch on the unboxed container
    emitter.label("__rt_array_is_list_one");
    emitter.instruction("mov rax, 1");                                          // result: the value is a list
    emitter.instruction("ret");                                                 // return to caller
    emitter.label("__rt_array_is_list_zero");
    emitter.instruction("xor rax, rax");                                        // result: the value is not a list
    emitter.instruction("ret");                                                 // return to caller
}
