//! Purpose:
//! Emits the `__rt_incref`, `__rt_incref_skip` runtime helper assembly for incref.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `elephc::codegen_support::runtime::emitters::emit_runtime()` via `elephc::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Increment helpers must recognize runtime heap kinds and avoid touching persistent or null-like values.

use crate::{Emitter, TargetAbi};
use crate::Arch;

/// Acquires an independent lease on the pointer in the native result register.
pub fn emit_retain_result(emitter: &mut impl TargetAbi) {
    let result = emitter.int_result_reg();
    emitter.emit_push_reg(result);
    emitter.emit_call_label("__rt_incref");
    emitter.emit_pop_reg(result);
}

/// Acquires an owner from a borrowed pointer without preserving caller scratch registers.
pub fn emit_retain_pointer(emitter: &mut impl TargetAbi, source: &str) {
    let result = emitter.int_result_reg();
    if result != source {
        emitter.emit_reg_move(result, source);
    }
    emitter.emit_call_label("__rt_incref");
}

/// Returns a retained pointer through the existing caller linkage of a leaf helper.
pub fn emit_tail_retain_pointer(emitter: &mut impl TargetAbi, source: &str) {
    let result = emitter.int_result_reg();
    if source != result {
        emitter.emit_reg_move(result, source);
    }
    emitter.emit_jump("__rt_incref");
}

/// Acquires the borrowed owner saved in the native runtime frame.
pub fn emit_retain_staged_pointer(emitter: &mut impl Emitter, slot: usize) {
    load_staged_pointer(emitter, slot);
    let result = emitter.int_result_reg();
    emit_retain_pointer(emitter, result);
}

/// Saves the borrowed pointer and acquires an owner while keeping the pointer available for storage.
pub fn emit_stage_retained_pointer(emitter: &mut impl Emitter, pointer: &str, slot: usize) {
    crate::frame_owners::emit_store_runtime_slot(emitter, pointer, slot);
    emit_retain_pointer(emitter, pointer);
}

/// Acquires an independent pointer owner and saves its address in a frame-pointer-relative slot.
pub fn emit_stage_retained_frame_pointer(
    emitter: &mut impl TargetAbi,
    pointer: &str,
    slot: crate::FrameOffset,
) {
    emitter.store_at_offset(pointer, slot.bytes());
    emit_retain_pointer(emitter, pointer);
}

/// Reads a staged owner from the native runtime frame into the result register.
pub(crate) fn load_staged_pointer(emitter: &mut impl Emitter, slot: usize) {
    let result = emitter.int_result_reg();
    crate::frame_owners::emit_load_runtime_slot(emitter, result, slot);
}

/// Emits the `__rt_incref` runtime helper.
///
/// Increments the refcount of a heap-allocated value passed in `x0`/`rax`.
/// Guards against null pointers, non-heap pointers, persistent storage, and freed blocks
/// (when heap-debug is enabled). Skips all validation for values outside the managed heap.
///
/// On ARM64: range-checks the pointer against `_heap_buf`/`_heap_off`, optionally calls
/// `__rt_heap_debug_check_live`, then loads the 32-bit refcount from `[x0, #-12]`, increments it,
/// and stores it back.
///
/// On x86_64 Linux: delegates to `emit_incref_linux_x86_64`.
pub fn emit_incref(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emit_incref_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: incref ---");
    emitter.label_global("__rt_incref");

    // -- null check --
    emitter.instruction("cbz x0, __rt_incref_skip");                            // skip if null pointer

    // -- heap range check: x0 >= _heap_buf --
    crate::abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("cmp x0, x9");                                          // is pointer below heap start?
    emitter.instruction("b.lo __rt_incref_skip");                               // yes - not a heap pointer, skip

    // -- heap range check: x0 < _heap_buf + _heap_off --
    crate::abi::emit_symbol_address(emitter, "x10", "_heap_off");
    emitter.instruction("ldr x10, [x10]");                                      // x10 = current heap offset
    emitter.instruction("add x10, x9, x10");                                    // x10 = heap_buf + heap_off = heap end
    emitter.instruction("cmp x0, x10");                                         // is pointer at or beyond heap end?
    emitter.instruction("b.hs __rt_incref_skip");                               // yes - not a valid heap pointer, skip

    // -- debug mode: reject incref on freed storage --
    crate::abi::emit_symbol_address(emitter, "x9", "_heap_debug_enabled");
    emitter.instruction("ldr x9, [x9]");                                        // load the heap-debug enabled flag
    emitter.instruction("cbz x9, __rt_incref_checked");                         // skip debug validation when heap-debug mode is disabled
    emitter.instruction("str x30, [sp, #-16]!");                                // preserve the caller return address before nested validation
    emitter.instruction("bl __rt_heap_debug_check_live");                       // ensure the referenced heap block still has a live refcount
    emitter.instruction("ldr x30, [sp], #16");                                  // restore the caller return address after validation
    emitter.label("__rt_incref_checked");

    // -- increment refcount --
    emitter.instruction("ldr w9, [x0, #-12]");                                  // load 32-bit refcount from the uniform heap header
    emitter.instruction("add w9, w9, #1");                                      // increment refcount
    emitter.instruction("str w9, [x0, #-12]");                                  // store incremented refcount

    emitter.label("__rt_incref_skip");
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the x86_64 Linux variant of the `__rt_incref` runtime helper.
fn emit_incref_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: incref ---");
    emitter.label_global("__rt_incref");
    emitter.instruction("test rax, rax");                                       // ignore null pointers so borrowed non-values do not participate in refcount traffic
    emitter.instruction("jz __rt_incref_skip");                                 // null payloads do not own heap storage and therefore need no refcount update
    crate::abi::emit_symbol_address(emitter, "r10", "_heap_buf");
    emitter.instruction("cmp rax, r10");                                        // reject values below the managed x86_64 heap before reading a header word
    emitter.instruction("jb __rt_incref_skip");                                 // scalar integers and static data below the heap are not refcounted
    crate::abi::emit_symbol_address(emitter, "r11", "_heap_off");
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // load the current x86_64 heap bump extent
    emitter.instruction("add r11, r10");                                        // compute the managed heap end address
    emitter.instruction("cmp rax, r11");                                        // is the candidate pointer outside the live heap window?
    emitter.instruction("jae __rt_incref_skip");                                // non-heap values above the managed heap are not refcounted
    emitter.instruction("mov r10, QWORD PTR [rax - 8]");                        // load the stamped x86_64 heap kind word from the uniform header
    emitter.instruction("shr r10, 32");                                         // isolate the high-word heap marker used by the x86_64 heap wrapper
    emitter.instruction(&format!("cmp r10d, 0x{:x}", crate::layout::X86_64_HEAP_MAGIC_HI32)); // verify that the payload is owned by the x86_64 heap wrapper before mutating refcount state
    emitter.instruction("jne __rt_incref_skip");                                // skip static strings or foreign pointers that do not carry elephc heap headers
    crate::abi::emit_symbol_address(emitter, "r11", "_heap_debug_enabled");
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // load the heap-debug enabled flag before mutating the x86_64 refcount
    emitter.instruction("test r11, r11");                                       // is heap-debug live validation enabled for incref?
    emitter.instruction("jz __rt_incref_checked");                              // skip the nested live-check helper when heap-debug mode is disabled
    emitter.instruction("call __rt_heap_debug_check_live");                     // ensure the referenced heap block still looks live before incrementing its refcount
    emitter.label("__rt_incref_checked");
    emitter.instruction("mov r10d, DWORD PTR [rax - 12]");                      // load the 32-bit refcount stored in the uniform heap header
    emitter.instruction("add r10d, 1");                                         // increment the refcount for the additional x86_64 heap owner
    emitter.instruction("mov DWORD PTR [rax - 12], r10d");                      // store the incremented refcount back into the uniform heap header
    emitter.label("__rt_incref_skip");
    emitter.instruction("ret");                                                 // return to the caller after the optional refcount increment
}
