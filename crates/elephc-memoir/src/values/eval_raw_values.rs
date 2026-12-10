//! Purpose:
//! Emits the raw value ownership ABI used by native reference staging.
//!
//! Called from:
//! - The compiler's eval bridge before the PHP cast adapters.
//!
//! Key details:
//! - The C wrappers lend payload words and retain independent owners when requested.
//! - Managed heap kinds select the matching Mixed layout before boxing.
//! - Borrowed byte views are copied by their caller before the backing storage can change.
//! - PHP casting and reference-binding semantics remain with the host.

use crate::{Arch, Emitter};

/// Emits raw value export, retain, box and release entries for this target.
pub fn emit(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the borrowed byte view of a Mixed cell into optional C pointer and length slots.
pub fn emit_borrowed_string_bytes(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emit_borrowed_string_bytes_aarch64(emitter),
        Arch::X86_64 => emit_borrowed_string_bytes_x86_64(emitter),
    }
}

/// Writes optional caller byte-view outputs on ARM64.
fn emit_borrowed_string_bytes_aarch64(emitter: &mut impl Emitter) {
    emitter.instruction("sub sp, sp, #48");                                     // allocate a wrapper frame for output pointers
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address across string casting
    emitter.instruction("add x29, sp, #32");                                    // establish a stable wrapper frame pointer
    emitter.instruction("str x1, [sp, #0]");                                    // save the caller's out_ptr storage address
    emitter.instruction("str x2, [sp, #8]");                                    // save the caller's out_len storage address
    emitter.instruction("str x0, [sp, #16]");                                   // preserve the source cell for non-string conversion
    emit_borrowed_pair_aarch64(emitter, "[sp, #16]", "__elephc_eval_value_string_bytes_store");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the optional out_ptr storage address
    emitter.instruction("cbz x9, __elephc_eval_value_string_bytes_len");        // skip pointer storage when the caller passed null
    emitter.instruction("str x1, [x9]");                                        // store the string pointer for Rust to copy immediately
    emitter.label("__elephc_eval_value_string_bytes_len");
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the optional out_len storage address
    emitter.instruction("cbz x10, __elephc_eval_value_string_bytes_done");      // skip length storage when the caller passed null
    emitter.instruction("str x2, [x10]");                                       // store the string byte length for Rust
    emitter.label("__elephc_eval_value_string_bytes_done");
    emitter.instruction("mov x0, #1");                                          // report successful string conversion to Rust
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the string-bytes wrapper frame
    emitter.instruction("ret");                                                 // return the success flag to Rust
}

/// Writes optional caller byte-view outputs on x86-64.
fn emit_borrowed_string_bytes_x86_64(emitter: &mut impl Emitter) {
    emitter.instruction("push rbp");                                            // preserve the Rust caller frame pointer across string casting
    emitter.instruction("mov rbp, rsp");                                        // establish a stable wrapper frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve slots for output pointers and the borrowed source cell
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // save the caller's out_ptr storage address
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the caller's out_len storage address
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // preserve the source cell for non-string conversion
    emit_borrowed_pair_x86_64(
        emitter, "[rbp - 24]", "__elephc_eval_value_string_bytes_convert",
        "__elephc_eval_value_string_bytes_store",
    );
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the optional out_ptr storage address
    emitter.instruction("test r10, r10");                                       // did the caller request the string pointer?
    emitter.instruction("jz __elephc_eval_value_string_bytes_len");             // skip pointer storage when the caller passed null
    emitter.instruction("mov QWORD PTR [r10], rax");                            // store the string pointer for Rust to copy immediately
    emitter.label("__elephc_eval_value_string_bytes_len");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the optional out_len storage address
    emitter.instruction("test r10, r10");                                       // did the caller request the string length?
    emitter.instruction("jz __elephc_eval_value_string_bytes_done");            // skip length storage when the caller passed null
    emitter.instruction("mov QWORD PTR [r10], rdx");                            // store the string byte length for Rust
    emitter.label("__elephc_eval_value_string_bytes_done");
    emitter.instruction("mov rax, 1");                                          // report successful string conversion to Rust
    emitter.instruction("add rsp, 32");                                         // release the string-bytes wrapper slots
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the success flag to Rust
}

/// Lends a boxed string to the native byte reversal and publishes an independent Mixed result.
pub fn emit_reversed_string_cell(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emit_reversed_string_cell_aarch64(emitter),
        Arch::X86_64 => emit_reversed_string_cell_x86_64(emitter),
    }
}

/// Lends and boxes the transform result on ARM64.
fn emit_reversed_string_cell_aarch64(emitter: &mut impl Emitter) {
    emitter.instruction("sub sp, sp, #32");                                     // reserve the borrowed input across tag inspection
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address across helper calls
    emitter.instruction("add x29, sp, #16");                                    // establish a stable wrapper frame pointer
    emitter.instruction("str x0, [sp]");                                        // preserve the source cell for non-string coercion
    emit_borrowed_pair_aarch64(emitter, "[sp]", "__elephc_eval_value_strrev_reverse");
    emitter.instruction("bl __rt_strrev");                                      // reverse the PHP byte string into concat storage
    crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the reversed string for Rust
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the strrev wrapper frame
    emitter.instruction("ret");                                                 // return the boxed reversed string to Rust
}

/// Lends and boxes the transform result on x86-64.
fn emit_reversed_string_cell_x86_64(emitter: &mut impl Emitter) {
    emitter.instruction("push rbp");                                            // align the stack and preserve the Rust caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable wrapper frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve the borrowed input across tag inspection
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the source cell for non-string coercion
    emit_borrowed_pair_x86_64(
        emitter, "[rbp - 8]", "__elephc_eval_value_strrev_convert",
        "__elephc_eval_value_strrev_reverse",
    );
    emitter.instruction("call __rt_strrev");                                    // reverse the PHP byte string into concat storage
    emitter.instruction("mov rdi, rax");                                        // move the reversed string pointer into mixed value_lo
    emitter.instruction("mov rsi, rdx");                                        // move the reversed string length into mixed value_hi
    crate::emit_load_value_tag(emitter, "eax", crate::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("call __rt_mixed_from_value");                          // persist and box the reversed string for Rust
    emitter.instruction("add rsp, 16");                                         // retire the borrowed input spill without releasing its owner
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the boxed reversed string to Rust
}

/// Selects existing bytes or borrowed scalar formatting on ARM64.
fn emit_borrowed_pair_aarch64(emitter: &mut impl Emitter, source: &str, ready: &str) {
    emitter.instruction("bl __rt_mixed_unbox");                                 // inspect the final tag and borrow existing string payloads
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::STRING);
    emitter.instruction(&format!("b.eq {ready}"));                              // skip the allocating cast for existing strings
    emitter.instruction(&format!("ldr x0, {source}"));                          // reload the cell for scalar formatting
    emitter.instruction("bl __rt_mixed_cast_string");                           // obtain the borrowed scalar byte pair
    emitter.label(ready);
}

/// Selects existing bytes or borrowed scalar formatting on x86-64.
fn emit_borrowed_pair_x86_64(emitter: &mut impl Emitter, source: &str, convert: &str, ready: &str) {
    emitter.instruction("mov rax, rdi");                                        // pass the borrowed cell to canonical unboxing
    emitter.instruction("call __rt_mixed_unbox");                               // inspect the tag and borrow existing string payloads
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::STRING);
    emitter.instruction(&format!("jne {convert}"));                             // format only non-string values
    emitter.instruction("mov rax, rdi");                                        // expose the existing pointer while keeping the length in rdx
    emitter.instruction(&format!("jmp {ready}"));                               // skip the allocating cast for existing strings
    emitter.label(convert);
    emitter.instruction(&format!("mov rax, QWORD PTR {source}"));               // reload the cell for scalar formatting
    emitter.instruction("call __rt_mixed_cast_string");                         // obtain the borrowed scalar byte pair
    emitter.label(ready);
}

/// Publishes the platform spelling of a stable C ABI symbol.
fn label_c_global(emitter: &mut impl Emitter, label: &str) {
    emitter.label_global_c_entry(&emitter.extern_symbol(label), 0);
}

/// Emits the native reference staging entries on ARM64.
fn emit_aarch64(emitter: &mut impl Emitter) {
    label_c_global(emitter, "__elephc_eval_value_raw_word");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while unboxing the scalar cell
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across mixed_unbox
    emitter.instruction("mov x29, sp");                                         // establish a frame pointer for the wrapper call
    emitter.instruction("bl __rt_mixed_unbox");                                 // expose the boxed scalar payload words
    emitter.instruction("mov x0, x1");                                          // return the scalar low payload word to Rust
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore caller frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the wrapper frame
    emitter.instruction("ret");                                                 // return the raw payload word

    label_c_global(emitter, "__elephc_eval_value_raw_high_word");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while unboxing the string cell
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across mixed_unbox
    emitter.instruction("mov x29, sp");                                         // establish a frame pointer for the wrapper call
    emitter.instruction("bl __rt_mixed_unbox");                                 // expose the boxed payload words
    emitter.instruction("mov x0, x2");                                          // return the high payload word to Rust
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore caller frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the wrapper frame
    emitter.instruction("ret");                                                 // return the raw high payload word

    label_c_global(emitter, "__elephc_eval_value_retain_raw_string");
    emitter.instruction("sub sp, sp, #48");                                     // reserve a wrapper frame while persisting the raw string
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address across str_persist
    emitter.instruction("add x29, sp, #32");                                    // establish a stable frame pointer
    emitter.instruction("str x2, [sp, #0]");                                    // save the Rust out-len pointer across string persistence
    emitter.instruction("mov x2, x1");                                          // move the raw string length into str_persist input
    emitter.instruction("mov x1, x0");                                          // move the raw string pointer into str_persist input
    emitter.instruction("bl __rt_str_persist");                                 // duplicate the string for staged by-ref ownership
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the Rust out-len pointer
    emitter.instruction("str x2, [x9]");                                        // report the persisted string length to Rust
    emitter.instruction("mov x0, x1");                                          // return the persisted string pointer to Rust
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the string retain wrapper frame
    emitter.instruction("ret");                                                 // return the retained raw string pointer

    label_c_global(emitter, "__elephc_eval_value_from_raw_string");
    emitter.instruction("mov x2, x1");                                          // move the raw string length into the Mixed high word
    emitter.instruction("mov x1, x0");                                          // move the raw string pointer into the Mixed low word
    crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("b __rt_mixed_from_value");                             // persist and box the raw string payload for eval

    label_c_global(emitter, "__elephc_eval_value_release_raw_string");
    emitter.instruction("b __rt_heap_free_safe");                               // release the staged raw string owner

    label_c_global(emitter, "__elephc_eval_value_retain_raw_heap_word");
    emitter.instruction("sub sp, sp, #32");                                     // reserve a wrapper frame while retaining the raw heap word
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address across incref
    emitter.instruction("add x29, sp, #16");                                    // establish a stable frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the raw heap word for the C return value
    emitter.instruction("bl __rt_incref");                                      // retain the heap payload for the staged by-ref slot
    emitter.instruction("ldr x0, [sp, #0]");                                    // return the original raw heap word to Rust
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the retain wrapper frame
    emitter.instruction("ret");                                                 // return the retained raw heap word

    label_c_global(emitter, "__elephc_eval_value_from_raw_word");
    emitter.instruction("mov x2, xzr");                                         // raw one-word scalar payloads have no high payload word
    emitter.instruction("b __rt_mixed_from_value");                             // box the raw scalar payload and return it to Rust

    label_c_global(emitter, "__elephc_eval_value_from_raw_heap_word");
    emitter.instruction("cbz x0, __elephc_eval_value_from_raw_heap_word_miss"); // null raw heap words cannot be boxed
    crate::heap_kind::emit_load_metadata(emitter, "x9", "x0");
    crate::heap_kind::emit_extract_kind_byte(emitter, "x9", "x9");
    crate::heap_kind::emit_compare_kind(emitter, "x9", crate::layout::ARRAY_KIND);                                          // heap kind 2 stores indexed-array payloads
    emitter.instruction("b.eq __elephc_eval_value_from_raw_heap_word_array");   // box indexed arrays with runtime tag 4
    crate::heap_kind::emit_compare_kind(emitter, "x9", crate::layout::HASH_KIND);                                          // heap kind 3 stores associative hash payloads
    emitter.instruction("b.eq __elephc_eval_value_from_raw_heap_word_hash");    // box hashes with runtime tag 5
    crate::heap_kind::emit_compare_kind(emitter, "x9", crate::layout::OBJECT_KIND);                                          // heap kind 4 stores object payloads
    emitter.instruction("b.eq __elephc_eval_value_from_raw_heap_word_object");  // box objects with runtime tag 6
    crate::heap_kind::emit_compare_kind(emitter, "x9", crate::layout::MIXED_KIND);                                          // heap kind 5 stores boxed Mixed payloads
    emitter.instruction("b.eq __elephc_eval_value_from_raw_heap_word_mixed");   // box nested Mixed cells with runtime tag 7
    emitter.label("__elephc_eval_value_from_raw_heap_word_miss");
    emitter.instruction("mov x0, xzr");                                         // report malformed raw heap words as a null Rust handle
    emitter.instruction("ret");                                                 // return the failed boxing sentinel
    emitter.label("__elephc_eval_value_from_raw_heap_word_array");
    emitter.instruction("mov x1, x0");                                          // move the indexed-array payload into the boxing low word
    crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::INDEXED_ARRAY);                                          // runtime tag 4 = indexed array
    emitter.instruction("b __elephc_eval_value_from_raw_heap_word_box");        // share the one-word heap boxing tail
    emitter.label("__elephc_eval_value_from_raw_heap_word_hash");
    emitter.instruction("mov x1, x0");                                          // move the hash payload into the boxing low word
    crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::ASSOC_ARRAY);                                          // runtime tag 5 = associative array
    emitter.instruction("b __elephc_eval_value_from_raw_heap_word_box");        // share the one-word heap boxing tail
    emitter.label("__elephc_eval_value_from_raw_heap_word_object");
    emitter.instruction("mov x1, x0");                                          // move the object payload into the boxing low word
    crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::OBJECT);                                          // runtime tag 6 = object
    emitter.instruction("b __elephc_eval_value_from_raw_heap_word_box");        // share the one-word heap boxing tail
    emitter.label("__elephc_eval_value_from_raw_heap_word_mixed");
    emitter.instruction("mov x1, x0");                                          // move the boxed Mixed payload into the boxing low word
    crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::MIXED);                                          // runtime tag 7 = Mixed
    emitter.label("__elephc_eval_value_from_raw_heap_word_box");
    emitter.instruction("mov x2, xzr");                                         // one-word heap payloads do not use a high word
    emitter.instruction("b __rt_mixed_from_value");                             // retain and box the raw heap payload for eval

    label_c_global(emitter, "__elephc_eval_value_release_raw_heap_word");
    emitter.instruction("b __rt_decref_any");                                   // release the staged raw heap slot owner
}

/// Emits the native reference staging entries on x86_64.
fn emit_x86_64(emitter: &mut impl Emitter) {
    label_c_global(emitter, "__elephc_eval_value_raw_word");
    emitter.instruction("push rbp");                                            // align the stack and preserve the Rust caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable wrapper frame pointer
    emitter.instruction("mov rax, rdi");                                        // move the boxed scalar cell into mixed_unbox input
    emitter.instruction("call __rt_mixed_unbox");                               // expose the boxed scalar payload words
    emitter.instruction("mov rax, rdi");                                        // return the scalar low payload word to Rust
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the raw payload word

    label_c_global(emitter, "__elephc_eval_value_raw_high_word");
    emitter.instruction("push rbp");                                            // align the stack and preserve the Rust caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable wrapper frame pointer
    emitter.instruction("mov rax, rdi");                                        // move the boxed cell into mixed_unbox input
    emitter.instruction("call __rt_mixed_unbox");                               // expose the boxed payload words
    emitter.instruction("mov rax, rdx");                                        // return the high payload word to Rust
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the raw high payload word

    label_c_global(emitter, "__elephc_eval_value_retain_raw_string");
    emitter.instruction("push rbp");                                            // preserve the Rust caller frame pointer while persisting a raw string
    emitter.instruction("mov rbp, rsp");                                        // establish a stable wrapper frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve space for the Rust out-len pointer
    emitter.instruction("mov QWORD PTR [rbp - 8], rdx");                        // save the Rust out-len pointer across str_persist
    emitter.instruction("mov rax, rdi");                                        // move the raw string pointer into str_persist input
    emitter.instruction("mov rdx, rsi");                                        // move the raw string length into str_persist input
    emitter.instruction("call __rt_str_persist");                               // duplicate the string for staged by-ref ownership
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the Rust out-len pointer
    emitter.instruction("mov QWORD PTR [r10], rdx");                            // report the persisted string length to Rust
    emitter.instruction("add rsp, 16");                                         // release the string retain wrapper spill slot
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the retained raw string pointer

    label_c_global(emitter, "__elephc_eval_value_from_raw_string");
    crate::emit_load_value_tag(emitter, "rax", crate::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("mov rdx, rsi");                                        // move the raw string length into the Mixed high word
    emitter.instruction("jmp __rt_mixed_from_value");                           // persist and box the raw string payload for eval

    label_c_global(emitter, "__elephc_eval_value_release_raw_string");
    emitter.instruction("mov rax, rdi");                                        // move the raw string pointer into the runtime release input register
    emitter.instruction("jmp __rt_heap_free_safe");                             // release the staged raw string owner

    label_c_global(emitter, "__elephc_eval_value_retain_raw_heap_word");
    emitter.instruction("push rbp");                                            // preserve the Rust caller frame pointer while retaining a raw heap word
    emitter.instruction("mov rbp, rsp");                                        // establish a stable wrapper frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve space for the raw heap word return value
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the raw heap word across incref
    emitter.instruction("mov rax, rdi");                                        // move the raw heap word into the runtime incref input register
    emitter.instruction("call __rt_incref");                                    // retain the heap payload for the staged by-ref slot
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // return the original raw heap word to Rust
    emitter.instruction("add rsp, 16");                                         // release the retain wrapper spill slot
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the retained raw heap word

    label_c_global(emitter, "__elephc_eval_value_from_raw_word");
    emitter.instruction("mov rax, rdi");                                        // move the runtime tag into the mixed boxing tag register
    emitter.instruction("mov rdi, rsi");                                        // move the raw scalar word into the low payload register
    emitter.instruction("xor esi, esi");                                        // raw one-word scalar payloads have no high payload word
    emitter.instruction("jmp __rt_mixed_from_value");                           // box the raw scalar payload and return it to Rust

    label_c_global(emitter, "__elephc_eval_value_from_raw_heap_word");
    emitter.instruction("test rdi, rdi");                                       // reject null raw heap words before reading their header
    emitter.instruction("jz __elephc_eval_value_from_raw_heap_word_miss_x86");  // null raw heap words cannot be boxed
    crate::heap_kind::emit_load_metadata(emitter, "r10", "rdi");
    crate::heap_kind::emit_extract_kind_byte(emitter, "r10", "r10");
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::ARRAY_KIND);                                          // heap kind 2 stores indexed-array payloads
    emitter.instruction("je __elephc_eval_value_from_raw_heap_word_array_x86"); // box indexed arrays with runtime tag 4
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::HASH_KIND);                                          // heap kind 3 stores associative hash payloads
    emitter.instruction("je __elephc_eval_value_from_raw_heap_word_hash_x86");  // box hashes with runtime tag 5
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::OBJECT_KIND);                                          // heap kind 4 stores object payloads
    emitter.instruction("je __elephc_eval_value_from_raw_heap_word_object_x86"); // box objects with runtime tag 6
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::MIXED_KIND);                                          // heap kind 5 stores boxed Mixed payloads
    emitter.instruction("je __elephc_eval_value_from_raw_heap_word_mixed_x86"); // box nested Mixed cells with runtime tag 7
    emitter.label("__elephc_eval_value_from_raw_heap_word_miss_x86");
    emitter.instruction("xor eax, eax");                                        // report malformed raw heap words as a null Rust handle
    emitter.instruction("ret");                                                 // return the failed boxing sentinel
    emitter.label("__elephc_eval_value_from_raw_heap_word_array_x86");
    crate::emit_load_value_tag(emitter, "rax", crate::ValueTag::INDEXED_ARRAY);                                          // runtime tag 4 = indexed array
    emitter.instruction("jmp __elephc_eval_value_from_raw_heap_word_box_x86");  // share the one-word heap boxing tail
    emitter.label("__elephc_eval_value_from_raw_heap_word_hash_x86");
    crate::emit_load_value_tag(emitter, "rax", crate::ValueTag::ASSOC_ARRAY);                                          // runtime tag 5 = associative array
    emitter.instruction("jmp __elephc_eval_value_from_raw_heap_word_box_x86");  // share the one-word heap boxing tail
    emitter.label("__elephc_eval_value_from_raw_heap_word_object_x86");
    crate::emit_load_value_tag(emitter, "rax", crate::ValueTag::OBJECT);                                          // runtime tag 6 = object
    emitter.instruction("jmp __elephc_eval_value_from_raw_heap_word_box_x86");  // share the one-word heap boxing tail
    emitter.label("__elephc_eval_value_from_raw_heap_word_mixed_x86");
    crate::emit_load_value_tag(emitter, "rax", crate::ValueTag::MIXED);                                          // runtime tag 7 = Mixed
    emitter.label("__elephc_eval_value_from_raw_heap_word_box_x86");
    emitter.instruction("xor esi, esi");                                        // one-word heap payloads do not use a high word
    emitter.instruction("jmp __rt_mixed_from_value");                           // retain and box the raw heap payload for eval

    label_c_global(emitter, "__elephc_eval_value_release_raw_heap_word");
    emitter.instruction("mov rax, rdi");                                        // move the raw heap word into the runtime release input register
    emitter.instruction("jmp __rt_decref_any");                                 // release the staged raw heap slot owner
}
