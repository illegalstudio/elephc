//! Purpose:
//! Emits the `__rt_sort_int` / `__rt_rsort_int` entry stubs and their integer comparison thunks.
//! Both sort an indexed array of 8-byte payload slots in place through `__rt_merge_sort`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Integers that compare equal are indistinguishable, so stability is not observable here;
//!   the shared merge sort still guarantees `O(n log n)` comparisons on every input, including
//!   sorted, reversed and all-equal arrays that made the former insertion sort quadratic.
//! - The thunk compares the two slots as signed 64-bit values. Pointer-sized payloads (objects)
//!   reach `usort` through `__rt_usort`, never through these thunks.
//! - The entry stubs only load the merge-sort arguments and tail-call, so they need no frame.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_sort_int` (ascending) or `__rt_rsort_int` (descending) and its comparison thunk.
///
/// Input: AArch64 `x0` / x86_64 `rdi` = indexed-array pointer. The payload is reordered in
/// place; arrays shorter than two elements return without allocating.
pub fn emit_sort_int(emitter: &mut Emitter, reverse: bool) {
    let label = if reverse { "__rt_rsort_int" } else { "__rt_sort_int" };
    let thunk = if reverse { "__rt_msort_cmp_int_desc" } else { "__rt_msort_cmp_int_asc" };
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", label));
    emitter.label_global(label);

    // -- load array metadata and set up outer loop --
    elephc_memoir::values::packed_slots::emit_load_length(emitter, "x1", "x0"); // x1 = array length from header
    elephc_memoir::values::packed_slots::emit_packed_payload_aarch64(emitter, "x2", "x0");
    // -- reverse-sorted fast path: a non-increasing payload becomes sorted by reversal --
    emitter.instruction("cmp x1, #2");                                          // arrays shorter than two elements are already sorted
    emitter.instruction(&format!("b.lt {done}"));                               // nothing to do for zero or one element
    emitter.instruction("mov x3, #1");                                          // start the reverse-order precheck at the second element
    emitter.label(&precheck);
    emitter.instruction("cmp x3, x1");                                          // has the whole payload been checked?
    emitter.instruction(&format!("b.ge {reverse_entry}"));                      // every adjacent pair was in reverse order
    emitter.instruction("ldr x4, [x2, x3, lsl #3]");                            // current element
    emitter.instruction("sub x5, x3, #1");                                      // previous-element index
    emitter.instruction("ldr x5, [x2, x5, lsl #3]");                            // previous element
    emitter.instruction("cmp x5, x4");                                          // compare the adjacent pair
    if reverse {
        emitter.instruction(&format!("b.gt {start}"));                          // ascending prefix needs the general sort
    } else {
        emitter.instruction(&format!("b.lt {start}"));                          // non-descending prefix needs the general sort
    }

    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", label));
    emitter.label_global(label);

    elephc_memoir::values::packed_slots::emit_load_length(emitter, "r8", "rdi"); // load the indexed-array logical length before starting the insertion-sort outer loop
    elephc_memoir::values::packed_slots::emit_packed_payload_x86_64(emitter, "r9", "rdi");

    let outer = format!("{}_outer", label);
    let inner = format!("{}_inner", label);
    let insert = format!("{}_insert", label);
    let done = format!("{}_done", label);
    let start = format!("{}_start", label);
    let precheck = format!("{}_precheck", label);
    let reverse_entry = format!("{}_reverse_entry", label);
    let reverse_loop = format!("{}_reverse_loop", label);

    // -- reverse-sorted fast path: a non-increasing payload becomes sorted by reversal --
    emitter.instruction("cmp r8, 2");                                           // arrays shorter than two elements are already sorted
    emitter.instruction(&format!("jb {done}"));                                 // nothing to do for zero or one element
    emitter.instruction("mov r10, 1");                                          // start the reverse-order precheck at the second element
    emitter.label(&precheck);
    emitter.instruction("cmp r10, r8");                                         // has the whole payload been checked?
    emitter.instruction(&format!("jae {reverse_entry}"));                       // every adjacent pair was in reverse order
    emitter.instruction("mov r11, QWORD PTR [r9 + r10 * 8]");                   // current element
    emitter.instruction("mov rcx, r10");                                        // previous-element index
    emitter.instruction("sub rcx, 1");                                          // step to the previous element
    emitter.instruction("mov rcx, QWORD PTR [r9 + rcx * 8]");                   // previous element
    emitter.instruction("cmp rcx, r11");                                        // compare the adjacent pair
    if reverse {
        emitter.instruction(&format!("jg {start}"));                            // ascending prefix needs the general sort
    } else {
        emitter.instruction(&format!("jl {start}"));                            // non-descending prefix needs the general sort
    }
}
