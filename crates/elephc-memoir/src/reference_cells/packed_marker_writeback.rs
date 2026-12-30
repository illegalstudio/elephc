//! Purpose:
//! Publishes packed variadic reference-marker writes into the caller's storage.
//!
//! Called from:
//! - The compiler lowers a boxed Mixed array assignment through an invoker marker.
//!
//! Key details:
//! - A retained input detaches only on the marker path.
//! - Raw inline words and boxed owners have distinct retirement protocols.

use super::invoker_marker::{self, HighWord, INVOKER_ARG_REF_CELL_TAG, INVOKER_ARG_TAGGED_SCALAR_SOURCE};
use crate::{Arch, Emitter, ValueTag};

/// Host-selected labels for one packed marker write.
pub struct Labels<'a> {
    /// Updates an ordinary element through the shared runtime setter.
    pub runtime_label: &'a str,
    /// Publishes an owned box into the caller cell.
    pub mixed_cell_label: &'a str,
    /// Returns the updated array.
    pub done_label: &'a str,
    /// Validates an incoming tagged scalar.
    pub tagged_label: &'a str,
    /// Continues after transferring raw or tagged words.
    pub published_label: &'a str,
    /// Releases a concrete previous occupant.
    pub release_occupant: &'a str,
    /// Publishes raw words after any necessary retirement.
    pub keep_occupant: &'a str,
    /// Publishes the validated scalar.
    pub scalar_valid: &'a str,
    /// Reports the incompatible assignment.
    pub scalar_invalid: &'a str,
    /// Continues with the stable Mixed destination.
    pub payload: &'a str,
}

/// Writes an existing packed invoker marker or delegates an ordinary array slot update.
///
/// The host validates nullable scalar assignment using its PHP diagnostic path.
pub fn emit_write<E: Emitter>(
    emitter: &mut E,
    retained_value: bool,
    labels: Labels<'_>,
    tagged_guard: impl FnOnce(&mut E, &str, &str, &str, &str),
) {
    match emitter.arch() {
        Arch::AArch64 => emit_aarch64(emitter, retained_value, labels, tagged_guard),
        Arch::X86_64 => emit_x86_64(emitter, retained_value, labels, tagged_guard),
    }
}

/// Emits packed invoker marker publication and retirement on AArch64.
fn emit_aarch64<E: Emitter>(
    emitter: &mut E,
    retained_value: bool,
    labels: Labels<'_>,
    tagged_guard: impl FnOnce(&mut E, &str, &str, &str, &str),
) {
    let Labels {
        runtime_label, mixed_cell_label, done_label, tagged_label, published_label, release_occupant, keep_occupant, scalar_valid, scalar_invalid, payload,
    } = labels;

    emitter.instruction("cmp x1, #0");                                          // reject negative indexes before checking for by-reference markers
    emitter.instruction(&format!("b.lt {}", runtime_label));                    // let the runtime setter drop ignored negative-index writes
    crate::values::packed_slots::emit_load_length(emitter, "x9", "x0");
    emitter.instruction("cmp x1, x9");                                          // only existing slots can hold by-reference marker cells
    emitter.instruction(&format!("b.hs {}", runtime_label));                    // delegate appends and gap writes to the runtime setter
    crate::values::packed_slots::emit_load_indexed_word(emitter, "x0", "x1", "x11", "x10");
    emitter.instruction(&format!("cbz x11, {}", runtime_label));                // null gap slots are ordinary array writes
    crate::layout::emit_load_mixed_tag(emitter, "x12", "x11");
    emitter.instruction(&format!("cmp x12, #{}", INVOKER_ARG_REF_CELL_TAG));    // check whether the slot aliases caller storage
    emitter.instruction(&format!("b.ne {}", runtime_label));                    // ordinary boxed Mixed slots are replaced by the runtime setter
    if retained_value {
        emitter.instruction("stp x0, x11, [sp, #-16]!");                        // preserve the array result and the marker across the detach
        emitter.instruction("str x2, [sp, #-16]!");                             // preserve the retained Mixed operand
        emitter.instruction("mov x0, x2");                                      // detach the retained operand into a fresh unshared box
        emitter.emit_call_label("__rt_mixed_clone");
        emitter.instruction("ldr x12, [sp]");                                   // reload the retained operand
        emitter.instruction("str x0, [sp]");                                    // keep the fresh box for the marker write
        emitter.instruction("mov x0, x12");                                     // drop the reference this write retained
        emitter.emit_call_label("__rt_decref_mixed");
        emitter.instruction("ldr x2, [sp], #16");                               // the fresh box is the value the marker paths consume
        emitter.instruction("ldp x0, x11, [sp], #16");                          // restore the array result and the marker
    }
    invoker_marker::emit_project(emitter, "x11", "x12", "x10");
    crate::emit_compare_value_tag(
        emitter,
        "x12",
        ValueTag::MIXED,
    );                                                                          // check whether the caller ref-cell stores a boxed Mixed handle
    emitter.instruction(&format!("b.eq {}", mixed_cell_label));                 // transfer boxed Mixed replacements as handles rather than payload words
    emitter.instruction(&format!("cmp x12, #{INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // source shape12 stores an inline nullable integer
    emitter.instruction(&format!("b.eq {tagged_label}"));                       // write the replacement PHP tag into its second word
    // Release the concrete occupant this write replaces. The caller ref-cell holds a raw
    // pointer for an array, hash, object or string, and overwriting it orphans that occupant.
    // `__rt_decref_any` validates the pointer against the managed heap window, so a `.rodata`
    // string the ownership analysis must not free is skipped; a scalar source tag carries no
    // pointer and is left alone. A callable source tag (10) is heap-backed but is not released
    // here: the eval bridge cannot stage a concrete callable ref-cell today.
    for tag in [
        crate::ValueTag::STRING,
        crate::ValueTag::INDEXED_ARRAY,
        crate::ValueTag::ASSOC_ARRAY,
        crate::ValueTag::OBJECT,
    ] {
        crate::emit_compare_value_tag(emitter, "x12", tag);                     // heap-backed concrete occupant?
        emitter.instruction(&format!("b.eq {}", release_occupant));             // release it before the overwrite
    }
    emitter.instruction(&format!("b {}", keep_occupant));                       // a scalar word has no occupant to release
    emitter.label(release_occupant);
    emitter.instruction("stp x0, x10, [sp, #-16]!");                            // preserve the array result and ref-cell address
    emitter.instruction("str x2, [sp, #-16]!");                                 // preserve the fresh wrapper across the release
    emitter.instruction("ldr x0, [x10]");                                       // the old occupant pointer
    emitter.emit_call_label("__rt_decref_any");
    emitter.instruction("ldr x2, [sp], #16");                                   // restore the fresh wrapper
    emitter.instruction("ldp x0, x10, [sp], #16");                              // restore the array result and ref-cell address
    emitter.label(keep_occupant);
    invoker_marker::emit_publish_box_payload(emitter, "x10", "x2", "x12", HighWord::Payload);
    emitter.instruction(&format!("b {published_label}"));                       // ordinary raw pairs already published their high word
    emitter.label(tagged_label);
    crate::layout::emit_load_mixed_tag(emitter, "x12", "x2");
    tagged_guard(emitter, "x12", "x2", scalar_valid, scalar_invalid);
    emitter.label(scalar_valid);
    invoker_marker::emit_publish_box_payload(emitter, "x10", "x2", "x12", HighWord::Tag);
    emitter.label(published_label);
    emitter.instruction("str x0, [sp, #-16]!");                                 // preserve the array result while freeing only the Mixed wrapper
    invoker_marker::emit_retire_moved_box(emitter, "x2");
    emitter.instruction("ldr x0, [sp], #16");                                   // restore the array pointer as the ArraySet result
    emitter.instruction(&format!("b {}", done_label));                          // skip the runtime setter after marker write-through

    emitter.label(mixed_cell_label);
    super::mixed_payload::follow_mixed_reference_slot(
        emitter, "x10", "x12", "x13", payload,
    );
    // The cell is the caller variable's storage and OWNS the box it holds, so overwriting it
    // has to release the old one exactly as `__rt_array_set_mixed` does for an ordinary slot.
    // Without this the caller's previous box and its pinned payload are orphaned at
    // refcount 1 on every write-back, which is the leak reported in issue #1062.
    //
    // Safe to release AFTER the store and not before: this whole emitter runs only when the
    // incoming value was freshly boxed here (`fresh_boxed_value`), so the handle in `x2` is a
    // refcount-1 cell allocated at this store and can never be the occupant being released,
    // not even for `$items[0] = $items[0]`.
    invoker_marker::emit_swap_box(emitter, "x10", "x2", "x11");
    emitter.instruction("str x0, [sp, #-16]!");                                 // preserve the array result across the replaced-box release
    emitter.instruction("mov x0, x11");                                         // pass the replaced boxed Mixed to the release helper
    emitter.emit_call_label("__rt_decref_mixed");
    emitter.instruction("ldr x0, [sp], #16");                                   // restore the array pointer as the ArraySet result
    emitter.instruction(&format!("b {}", done_label));                          // skip the runtime setter after handle transfer

    emitter.label(runtime_label);
    emitter.emit_call_label("__rt_array_set_mixed");
    emitter.label(done_label);
}

/// Emits packed invoker marker publication and retirement on x86_64.
fn emit_x86_64<E: Emitter>(
    emitter: &mut E,
    retained_value: bool,
    labels: Labels<'_>,
    tagged_guard: impl FnOnce(&mut E, &str, &str, &str, &str),
) {
    let Labels {
        runtime_label, mixed_cell_label, done_label, tagged_label, published_label, release_occupant, keep_occupant, scalar_valid, scalar_invalid, payload,
    } = labels;

    emitter.instruction("cmp rsi, 0");                                          // reject negative indexes before checking for by-reference markers
    emitter.instruction(&format!("jl {}", runtime_label));                      // let the runtime setter drop ignored negative-index writes
    crate::values::packed_slots::emit_load_length(emitter, "r9", "rdi");
    emitter.instruction("cmp rsi, r9");                                         // only existing slots can hold by-reference marker cells
    emitter.instruction(&format!("jae {}", runtime_label));                     // delegate appends and gap writes to the runtime setter
    crate::values::packed_slots::emit_load_indexed_word(emitter, "rdi", "rsi", "r10", "r9");
    emitter.instruction("test r10, r10");                                       // check whether the existing slot is a null gap
    emitter.instruction(&format!("jz {}", runtime_label));                      // null gap slots are ordinary array writes
    crate::layout::emit_load_mixed_tag(emitter, "r11", "r10");
    emitter.instruction(&format!("cmp r11, {}", INVOKER_ARG_REF_CELL_TAG));     // check whether the slot aliases caller storage
    emitter.instruction(&format!("jne {}", runtime_label));                     // ordinary boxed Mixed slots are replaced by the runtime setter
    if retained_value {
        emitter.emit_push_reg("rdi");
        emitter.emit_push_reg("r10");
        emitter.emit_push_reg("rdx");
        emitter.instruction("mov rax, rdx");                                    // detach the retained operand into a fresh unshared box
        emitter.emit_call_label("__rt_mixed_clone");
        emitter.instruction("mov r11, QWORD PTR [rsp]");                        // reload the retained operand
        emitter.instruction("mov QWORD PTR [rsp], rax");                        // keep the fresh box for the marker write
        emitter.instruction("mov rax, r11");                                    // drop the reference this write retained
        emitter.emit_call_label("__rt_decref_mixed");
        emitter.emit_pop_reg("rdx");
        emitter.emit_pop_reg("r10");
        emitter.emit_pop_reg("rdi");
    }
    invoker_marker::emit_project(emitter, "r10", "r11", "r10");
    crate::emit_compare_value_tag(
        emitter,
        "r11",
        ValueTag::MIXED,
    );                                                                          // check whether the caller ref-cell stores a boxed Mixed handle
    emitter.instruction(&format!("je {}", mixed_cell_label));                   // transfer boxed Mixed replacements as handles rather than payload words
    emitter.instruction(&format!("cmp r11, {INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // source shape12 stores an inline nullable integer
    emitter.instruction(&format!("je {tagged_label}"));                         // write the replacement PHP tag into its second word
    // See the AArch64 arm: release the replaced concrete occupant, range-checked so a
    // `.rodata` string the ownership analysis must not free is skipped.
    for tag in [
        crate::ValueTag::STRING,
        crate::ValueTag::INDEXED_ARRAY,
        crate::ValueTag::ASSOC_ARRAY,
        crate::ValueTag::OBJECT,
    ] {
        crate::emit_compare_value_tag(emitter, "r11", tag);                     // heap-backed concrete occupant?
        emitter.instruction(&format!("je {}", release_occupant));               // release it before the overwrite
    }
    emitter.instruction(&format!("jmp {}", keep_occupant));                     // a scalar word has no occupant to release
    emitter.label(release_occupant);
    emitter.instruction("sub rsp, 32");                                         // reserve an aligned spill for the result, ref-cell and wrapper
    emitter.instruction("mov QWORD PTR [rsp], rdi");                            // preserve the array result
    emitter.instruction("mov QWORD PTR [rsp + 8], r10");                        // preserve the ref-cell address
    emitter.instruction("mov QWORD PTR [rsp + 16], rdx");                       // preserve the fresh wrapper
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // the old occupant pointer
    emitter.emit_call_label("__rt_decref_any");
    emitter.instruction("mov rdi, QWORD PTR [rsp]");                            // restore the array result
    emitter.instruction("mov r10, QWORD PTR [rsp + 8]");                        // restore the ref-cell address
    emitter.instruction("mov rdx, QWORD PTR [rsp + 16]");                       // restore the fresh wrapper
    emitter.instruction("add rsp, 32");                                         // release the aligned spill
    emitter.label(keep_occupant);
    invoker_marker::emit_publish_box_payload(emitter, "r10", "rdx", "r11", HighWord::Payload);
    emitter.instruction(&format!("jmp {published_label}"));                     // ordinary raw pairs already published their high word
    emitter.label(tagged_label);
    crate::layout::emit_load_mixed_tag(emitter, "r11", "rdx");
    tagged_guard(emitter, "r11", "rdx", scalar_valid, scalar_invalid);
    emitter.label(scalar_valid);
    invoker_marker::emit_publish_box_payload(emitter, "r10", "rdx", "r11", HighWord::Tag);
    emitter.label(published_label);
    emitter.emit_push_reg("rdi");
    invoker_marker::emit_retire_moved_box(emitter, "rdx");
    emitter.emit_pop_reg("rax");
    emitter.instruction(&format!("jmp {}", done_label));                        // skip the runtime setter after marker write-through

    emitter.label(mixed_cell_label);
    super::mixed_payload::follow_mixed_reference_slot(
        emitter, "r10", "r11", "r8", payload,
    );
    // The cell owns its current box. Publish the new owner before releasing the old one.
    invoker_marker::emit_swap_box(emitter, "r10", "rdx", "r11");
    emitter.emit_push_reg("rdi");
    emitter.instruction("mov rax, r11");                                        // pass the replaced boxed Mixed to the release helper
    emitter.emit_call_label("__rt_decref_mixed");
    emitter.emit_pop_reg("rax");
    emitter.instruction(&format!("jmp {}", done_label));                        // skip the runtime setter after handle transfer

    emitter.label(runtime_label);
    emitter.emit_call_label("__rt_array_set_mixed");
    emitter.label(done_label);
}

/// Consumes a nullable scalar replacement without consuming or relocating its destination array.
pub fn emit_tagged_mixed_key_write<E: Emitter>(
    emitter: &mut E,
    guard: impl FnOnce(&mut E, &str, &str, &str),
    reject: impl FnOnce(&mut E),
) {
    let valid = "__rt_array_set_mixed_key_tagged_valid";
    let invalid = "__rt_array_set_mixed_key_tagged_invalid";
    let result = emitter.int_result_reg();
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr x11, [x10, #16]");                         // inspect the physical shape before promotion consumes the source array
            emitter.instruction(&format!("cmp x11, #{}", INVOKER_ARG_TAGGED_SCALAR_SOURCE)); // recognize inline nullable-integer storage
            emitter.instruction("b.ne __rt_array_set_mixed_key_int_promote");   // other markers retain the existing hash-based writer
            emitter.instruction("ldr x10, [x10, #8]");                          // address the caller's two-word nullable-integer slot
            emitter.instruction("str x10, [sp, #24]");                          // preserve its address across replacement dereferencing
            emitter.instruction("ldr x0, [sp, #16]");                           // borrow the consumed replacement box while decoding its PHP value
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp QWORD PTR [r10 + 16], {}", INVOKER_ARG_TAGGED_SCALAR_SOURCE)); // recognize inline nullable-integer storage
            emitter.instruction("jne __rt_array_set_mixed_key_int_promote");    // other markers retain the existing hash-based writer
            emitter.instruction("mov r10, QWORD PTR [r10 + 8]");                // address the caller's two-word nullable-integer slot
            emitter.instruction("mov QWORD PTR [rbp - 32], r10");               // preserve its address across replacement dereferencing
            emitter.instruction("mov rax, QWORD PTR [rbp - 24]");               // borrow the consumed replacement box while decoding its PHP value
        }
    }
    emitter.emit_call_label("__rt_mixed_unbox");
    guard(emitter, result, valid, invalid);
    emitter.label(invalid);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction("ldr x0, [sp, #16]"),              // consume the rejected box while the original array owner is still intact
        Arch::X86_64 => emitter.instruction("mov rax, QWORD PTR [rbp - 24]"),   // consume the rejected box while the original array owner is still intact
    }
    reject(emitter);
    emitter.label(valid);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr x10, [sp, #24]");                          // reload the selected caller slot without touching the marker array
            emitter.instruction("str x1, [x10]");                               // publish the decoded scalar payload
            emitter.instruction("str x0, [x10, #8]");                           // publish its actual integer or null tag
            emitter.instruction("ldr x0, [sp, #16]");                           // retire the complete box, including any persistent reference wrapper
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10, QWORD PTR [rbp - 32]");               // reload the selected caller slot without touching the marker array
            emitter.instruction("mov QWORD PTR [r10], rdi");                    // publish the decoded scalar payload
            emitter.instruction("mov QWORD PTR [r10 + 8], rax");                // publish its actual integer or null tag
            emitter.instruction("mov rax, QWORD PTR [rbp - 24]");               // retire the complete box, including any persistent reference wrapper
        }
    }
    emitter.emit_call_label("__rt_decref_mixed");
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction("ldr x0, [sp]"),                   // transfer the unchanged destination owner back to its caller
        Arch::X86_64 => emitter.instruction("mov rax, QWORD PTR [rbp - 8]"),    // transfer the unchanged destination owner back to its caller
    }
    emitter.emit_jump("__rt_array_set_mixed_key_done");
}
