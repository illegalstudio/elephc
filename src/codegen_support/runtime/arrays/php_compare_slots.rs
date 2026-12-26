//! Purpose:
//! Emits the comparator callbacks that order two array slots by PHP's own rules:
//! `__rt_php_compare_slots[_desc]` for boxed `Mixed` cells and
//! `__rt_heap_compare_slots[_desc]` for statically typed object and array elements.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Uses `(a, b)` in the first two argument registers and ordering in the result
//!   register. The stable slot sorter consumes these adapters without duplicating
//!   the shared PHP ordering table.
//! - A validation pass rejects resources before sorting: `__rt_php_compare` reports
//!   any two of them equal, which PHP does not.
//! - The ordering itself is `__rt_php_compare`, which is what `<` and `<=>`
//!   already use for runtime-tagged operands. Reimplementing PHP's cross-type
//!   comparison here would be a second answer to a question the runtime already
//!   answers, and the two would drift.
//! - PHP's sorting functions add one rule to it: an enum case on the right of an
//!   unordered pair sorts after the left operand, and two cases group by identity.
//! - The descending variant negates the result rather than swapping the operands.
//!   NAN comparisons are not antisymmetric, so swapping operands would give a
//!   different result from reversing the PHP comparison result.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::runtime::data::MIXED_SORT_RESOURCE_MSG;

/// Emits the Mixed-sort resource guard and the comparator callbacks for the current target.
pub fn emit_php_compare_slots(emitter: &mut Emitter) {
    emit_sort_compare(emitter);
    emit_mixed_sort_orderable_guard(emitter);
    emit_one(emitter, "__rt_php_compare_slots", Slots::Boxed, false);
    emit_one(emitter, "__rt_php_compare_slots_desc", Slots::Boxed, true);
    emit_one(emitter, "__rt_heap_compare_slots", Slots::Heap, false);
    emit_one(emitter, "__rt_heap_compare_slots_desc", Slots::Heap, true);
}

/// What the 8-byte slots of the sorted array hold.
#[derive(Clone, Copy)]
enum Slots {
    /// Boxed `Mixed` cells.
    Boxed,
    /// Heap pointers of statically typed object or array elements.
    Heap,
}

/// Emits a target-specific guard that rejects resources in a Mixed array before sorting.
///
/// The helper receives an indexed-array pointer in the first integer argument
/// register and returns the same pointer in the integer result register. A
/// resource (tag 9) reports the unsupported value and terminates before anything
/// is reordered.
fn emit_mixed_sort_orderable_guard(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_sort_require_orderable ---");
    emitter.label_global("__rt_mixed_sort_require_orderable");

    match emitter.target.arch {
        Arch::AArch64 => {
            // -- scan every boxed Mixed slot before the sorter can mutate the array --
            emitter.instruction("ldr x9, [x0]");                                // load the indexed-array element count
            emitter.instruction("mov x10, #0");                                 // start at the first Mixed slot
            emitter.instruction("add x11, x0, #24");                            // point past the indexed-array header to its slots
            emitter.label("__rt_mixed_sort_orderable_scan");
            emitter.instruction("cmp x10, x9");                                 // have all live Mixed slots been validated?
            emitter.instruction("b.hs __rt_mixed_sort_orderable_done");         // return once every slot is orderable
            emitter.instruction("ldr x12, [x11, x10, lsl #3]");                 // load the boxed Mixed cell pointer for this slot
            emitter.instruction("ldr x12, [x12]");                              // read the cell's runtime value tag
            emitter.instruction("cmp x12, #9");                                 // is this value a resource?
            emitter.instruction("b.eq __rt_mixed_sort_resource");               // resources have no faithful ordering yet
            emitter.label("__rt_mixed_sort_orderable_next");
            emitter.instruction("add x10, x10, #1");                            // advance to the next Mixed slot
            emitter.instruction("b __rt_mixed_sort_orderable_scan");            // continue checking runtime tags
            emitter.label("__rt_mixed_sort_orderable_done");
            emitter.instruction("ret");                                         // return the unchanged array pointer in x0

            // -- local conditional target that reaches the shared fatal helper --
            emitter.label("__rt_mixed_sort_resource");
            abi::emit_jump(emitter, "__rt_mixed_sort_reject_resource");
            // -- report an unsupported runtime value before terminating --
            emitter.label_global("__rt_mixed_sort_reject_resource");
            if emitter.phpext_output { abi::emit_cdylib_exit_escape(emitter); }
            // -- report the resource operand and stop --
            emitter.instruction("mov x0, #2");                                  // select stderr for the explicit Mixed-sort diagnostic
            abi::emit_symbol_address(emitter, "x1", "_mixed_sort_resource_msg");
            emitter.instruction(&format!("mov x2, #{}", MIXED_SORT_RESOURCE_MSG.len())); // pass the diagnostic byte length to write()
            emitter.syscall(4);
            abi::emit_exit(emitter, 1);
        }
        Arch::X86_64 => {
            // -- scan every boxed Mixed slot before the sorter can mutate the array --
            emitter.instruction("sub rsp, 8");                                  // align the stack for the fatal path's output-buffer flush
            emitter.instruction("mov rax, rdi");                                // preserve the array pointer as the helper result
            emitter.instruction("mov rcx, QWORD PTR [rax]");                    // load the indexed-array element count
            emitter.instruction("xor edx, edx");                                // start at the first Mixed slot
            emitter.instruction("lea r8, [rax + 24]");                          // point past the indexed-array header to its slots
            emitter.label("__rt_mixed_sort_orderable_scan_x86");
            emitter.instruction("cmp rdx, rcx");                                // have all live Mixed slots been validated?
            emitter.instruction("jae __rt_mixed_sort_orderable_done_x86");      // return once every slot is orderable
            emitter.instruction("mov r9, QWORD PTR [r8 + rdx * 8]");            // load the boxed Mixed cell pointer for this slot
            emitter.instruction("mov r9, QWORD PTR [r9]");                      // read the cell's runtime value tag
            emitter.instruction("cmp r9, 9");                                   // is this value a resource?
            emitter.instruction("je __rt_mixed_sort_resource_x86");             // resources have no faithful ordering yet
            emitter.label("__rt_mixed_sort_orderable_next_x86");
            emitter.instruction("add rdx, 1");                                  // advance to the next Mixed slot
            emitter.instruction("jmp __rt_mixed_sort_orderable_scan_x86");      // continue checking runtime tags
            emitter.label("__rt_mixed_sort_orderable_done_x86");
            // -- restore the frame and return --
            emitter.instruction("add rsp, 8");                                  // release the alignment slot before returning
            emitter.instruction("ret");                                         // return the unchanged array pointer in rax

            // -- local conditional target that reaches the shared fatal helper --
            emitter.label("__rt_mixed_sort_resource_x86");
            abi::emit_jump(emitter, "__rt_mixed_sort_reject_resource_x86");
            // -- report an unsupported runtime value before terminating --
            emitter.label_global("__rt_mixed_sort_reject_resource_x86");
            // -- report the resource operand and stop --
            emitter.instruction("and rsp, -16");                                // realign any caller path before the output flush call
            if emitter.phpext_output { abi::emit_cdylib_exit_escape(emitter); }
            emitter.instruction("mov edi, 2");                                  // select stderr for the explicit Mixed-sort diagnostic
            abi::emit_symbol_address(emitter, "rsi", "_mixed_sort_resource_msg");
            emitter.instruction(&format!("mov edx, {}", MIXED_SORT_RESOURCE_MSG.len())); // pass the diagnostic byte length to write()
            emitter.instruction("mov eax, 1");                                  // select the Linux x86_64 write syscall
            emitter.instruction("syscall");                                     // write the explicit Mixed-sort diagnostic
            abi::emit_cdylib_exit_escape(emitter);
            emitter.instruction("call __rt_ob_flush_all");                      // flush buffered output from the aligned helper frame
            emitter.instruction("mov edi, 1");                                  // select process failure status
            emitter.instruction("mov eax, 231");                                // Linux x86_64 syscall 231 is exit_group
            emitter.instruction("syscall");                                     // terminate after reporting the unsupported value
        }
    }
}

/// Emits one target-specific slot comparator in the requested direction.
///
/// `slots` selects what an array slot holds: a boxed `Mixed` cell, or the heap pointer of an
/// object or array element. Both end in `__rt_php_sort_compare`.
fn emit_one(emitter: &mut Emitter, label: &str, slots: Slots, descending: bool) {
    emitter.blank();
    emitter.comment(&format!("--- runtime: {label} ---"));
    emitter.label_global(label);

    match emitter.target.arch {
        Arch::AArch64 => emit_one_aarch64(emitter, label, slots, descending),
        Arch::X86_64 => emit_one_x86_64(emitter, label, slots, descending),
    }
}

/// Emits `__rt_php_sort_compare`, the ordering PHP's sorting functions apply to two values.
///
/// It takes and returns what `__rt_php_compare` does for the order, and adds the sorting
/// functions' one rule: an enum case moves behind everything it cannot be compared with.
/// `__rt_php_sort_compare_refs` is the same rule over `__rt_php_compare_refs`, for operands
/// whose storage a `__toString()` can rewrite.
fn emit_sort_compare(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: __rt_php_sort_compare ---");
    emitter.label_global("__rt_php_sort_compare");
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_sort_compare_aarch64(emitter, "__rt_php_sort_compare", "__rt_php_compare")
        }
        Arch::X86_64 => {
            emit_sort_compare_x86_64(emitter, "__rt_php_sort_compare", "__rt_php_compare")
        }
    }

    // The same rule for operands that may live in rewritable storage.
    emitter.blank();
    emitter.comment("--- runtime: __rt_php_sort_compare_refs ---");
    emitter.label_global("__rt_php_sort_compare_refs");
    let label = "__rt_php_sort_compare_refs";
    match emitter.target.arch {
        Arch::AArch64 => emit_sort_compare_aarch64(emitter, label, "__rt_php_compare_refs"),
        Arch::X86_64 => emit_sort_compare_x86_64(emitter, label, "__rt_php_compare_refs"),
    }
}

/// Emits the AArch64 body of `__rt_php_sort_compare`.
///
/// Frame: `[sp,#0]` a's tag and low word, `[sp,#16]` b's tag and low word, `[sp,#32]` the
/// saved frame record.
fn emit_sort_compare_aarch64(emitter: &mut Emitter, label: &str, compare: &str) {
    // -- set up the frame --
    emitter.instruction("sub sp, sp, #48");                                     // reserve both operands and the saved frame record
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save the frame record across the nested calls
    emitter.instruction("add x29, sp, #32");                                    // establish a stable comparator frame pointer
    emitter.instruction("stp x0, x1, [sp, #0]");                                // keep a's tag and low word for the enum rule
    emitter.instruction("stp x3, x4, [sp, #16]");                               // keep b's tag and low word for the enum rule
    abi::emit_call_label(emitter, compare);                                      // return ordering as x0 = -1, 0, or 1 and x1 = unordered

    // -- an enum case on the right of an unordered pair moves to the end of the array --
    let done = format!("{label}_ordered");
    let greater = format!("{label}_greater");
    let less = format!("{label}_less");
    emitter.instruction(&format!("cbz x1, {done}"));                            // an ordered pair keeps PHP's answer
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload b's tag
    emitter.instruction("cmp x9, #6");                                          // only an object can be an enum case
    emitter.instruction(&format!("b.ne {done}"));                               // other unordered pairs keep their answer
    emitter.instruction("ldr x0, [sp, #24]");                                   // borrow b's object for its class enum kind
    abi::emit_call_label(emitter, "__rt_obj_is_enum");                          // x0 = non-zero for a native or eval enum case
    emitter.instruction(&format!("cbz x0, {greater}"));                         // b is not an enum case, so the answer stands
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload a's tag
    emitter.instruction("cmp x9, #6");                                          // is a an object too?
    emitter.instruction(&format!("b.ne {less}"));                               // a sorts before the enum case
    emitter.instruction("ldr x0, [sp, #8]");                                    // borrow a's object for its class enum kind
    abi::emit_call_label(emitter, "__rt_obj_is_enum");                          // x0 = non-zero for a native or eval enum case
    emitter.instruction(&format!("cbz x0, {less}"));                            // a sorts before the enum case
    emitter.instruction("ldr x9, [sp, #8]");                                    // two enum cases group by identity
    emitter.instruction("ldr x10, [sp, #24]");                                  // load the other case
    emitter.instruction("cmp x9, x10");                                         // compare the two case objects by address
    emitter.instruction(&format!("b.lo {less}"));                               // the lower address sorts first
    emitter.label(&greater);
    emitter.instruction("mov x0, #1");                                          // report a greater than b
    emitter.instruction(&format!("b {done}"));                                  // join the direction step
    emitter.label(&less);
    emitter.instruction("mov x0, #-1");                                         // report a smaller than b
    emitter.label(&done);
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the caller frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the operand slots
    emitter.instruction("ret");                                                 // return the PHP sorting order
}

/// Emits the x86_64 body of `__rt_php_sort_compare`.
///
/// Frame: `[rbp-16]` a's tag, `[rbp-24]` a's low word, `[rbp-40]` b's tag and `[rbp-48]` b's
/// low word.
fn emit_sort_compare_x86_64(emitter: &mut Emitter, label: &str, compare: &str) {
    // -- set up the frame and keep both operands --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable comparator frame
    emitter.instruction("sub rsp, 48");                                         // locals, and rsp stays 16-byte aligned for the nested calls
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // keep a's tag for the enum rule
    emitter.instruction("mov QWORD PTR [rbp - 24], rsi");                       // keep a's low word for the enum rule
    emitter.instruction("mov QWORD PTR [rbp - 40], rcx");                       // keep b's tag for the enum rule
    emitter.instruction("mov QWORD PTR [rbp - 48], r8");                        // keep b's low word for the enum rule
    abi::emit_call_label(emitter, compare);                                      // return ordering as rax = -1, 0, or 1 and rdx = unordered

    // -- an enum case on the right of an unordered pair moves to the end of the array --
    let done = format!("{label}_ordered");
    let greater = format!("{label}_greater");
    let less = format!("{label}_less");
    emitter.instruction("test rdx, rdx");                                       // was the pair unordered?
    emitter.instruction(&format!("jz {done}"));                                 // an ordered pair keeps PHP's answer
    emitter.instruction("cmp QWORD PTR [rbp - 40], 6");                         // only an object can be an enum case
    emitter.instruction(&format!("jne {done}"));                                // other unordered pairs keep their answer
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // borrow b's object for its class enum kind
    abi::emit_call_label(emitter, "__rt_obj_is_enum");                          // rax = non-zero for a native or eval enum case
    emitter.instruction("test rax, rax");                                       // is b an enum case?
    emitter.instruction(&format!("jz {greater}"));                              // b is not an enum case, so the answer stands
    emitter.instruction("cmp QWORD PTR [rbp - 16], 6");                         // is a an object too?
    emitter.instruction(&format!("jne {less}"));                                // a sorts before the enum case
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // borrow a's object for its class enum kind
    abi::emit_call_label(emitter, "__rt_obj_is_enum");                          // rax = non-zero for a native or eval enum case
    emitter.instruction("test rax, rax");                                       // is a an enum case?
    emitter.instruction(&format!("jz {less}"));                                 // a sorts before the enum case
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // two enum cases group by identity
    emitter.instruction("cmp r10, QWORD PTR [rbp - 48]");                       // compare the two case objects by address
    emitter.instruction(&format!("jb {less}"));                                 // the lower address sorts first
    emitter.label(&greater);
    emitter.instruction("mov eax, 1");                                          // report a greater than b
    emitter.instruction(&format!("jmp {done}"));                                // join the direction step
    emitter.label(&less);
    emitter.instruction("mov rax, -1");                                         // report a smaller than b
    emitter.label(&done);
    // -- restore the frame and return --
    emitter.instruction("add rsp, 48");                                         // release comparator locals
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the PHP sorting order
}

/// Emits the AArch64 comparator body.
///
/// Frame: `[sp,#0]` b's slot, `[sp,#8..#24]` a's tag/lo/hi, `[sp,#48]` the saved frame record.
fn emit_one_aarch64(emitter: &mut Emitter, label: &str, slots: Slots, descending: bool) {
    // -- set up the frame and keep the second slot --
    emitter.instruction("sub sp, sp, #64");                                     // reserve comparator locals and the saved frame record
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save the frame record across the nested calls
    emitter.instruction("add x29, sp, #48");                                    // establish a stable comparator frame pointer
    emitter.instruction("str x1, [sp, #0]");                                    // keep b's slot: unboxing a clobbers the argument registers
    emit_load_triple_aarch64(emitter, label, slots, "left");                    // a becomes x0=tag, x1=lo, x2=hi
    emitter.instruction("stp x0, x1, [sp, #8]");                                // stash a's tag and low word
    emitter.instruction("str x2, [sp, #24]");                                   // stash a's high word
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload b's slot
    emit_load_triple_aarch64(emitter, label, slots, "right");                   // b becomes x0=tag, x1=lo, x2=hi
    emitter.instruction("mov x3, x0");                                          // right tag
    emitter.instruction("mov x4, x1");                                          // right low word
    emitter.instruction("mov x5, x2");                                          // right high word
    emitter.instruction("ldp x0, x1, [sp, #8]");                                // left tag and low word
    emitter.instruction("ldr x2, [sp, #24]");                                   // left high word
    abi::emit_call_label(emitter, "__rt_php_sort_compare");                     // x0 = PHP's sorting order of the two values
    if descending {
        emitter.instruction("neg x0, x0");                                      // reverse the order without reversing equal elements
    }
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore the caller frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release comparator locals
    emitter.instruction("ret");                                                 // return the PHP ordering result
}

/// Turns the slot word in `x0` into the value triple `x0`/`x1`/`x2`.
fn emit_load_triple_aarch64(emitter: &mut Emitter, label: &str, slots: Slots, side: &str) {
    // -- unbox the cell, or describe the heap value --
    match slots {
        Slots::Boxed => abi::emit_call_label(emitter, "__rt_mixed_unbox"),
        Slots::Heap => {
            let null = format!("{label}_{side}_null");
            let ready = format!("{label}_{side}_ready");
            emitter.instruction(&format!("cbz x0, {null}"));                    // an empty slot holds PHP null
            emitter.instruction("str x0, [sp, #-16]!");                         // keep the pointer across the classification
            abi::emit_call_label(emitter, "__rt_heap_kind");                    // 2 = list, 3 = hash, 4 = object
            emitter.instruction("add x0, x0, #2");                              // heap kinds 2/3/4 are value tags 4/5/6
            emitter.instruction("ldr x1, [sp], #16");                           // the pointer is the low payload word
            emitter.instruction("mov x2, #0");                                  // containers and objects have no high word
            emitter.instruction(&format!("b {ready}"));                         // the triple is complete
            emitter.label(&null);
            emitter.instruction("mov x0, #8");                                  // the null tag
            emitter.instruction("mov x1, #0");                                  // null has no payload
            emitter.instruction("mov x2, #0");                                  // null has no high word
            emitter.label(&ready);
        }
    }
}

/// Emits the x86_64 comparator body.
///
/// Frame: `[rbp-8]` b's slot and `[rbp-16..-32]` a's tag/lo/hi.
fn emit_one_x86_64(emitter: &mut Emitter, label: &str, slots: Slots, descending: bool) {
    // -- set up the frame and keep the second slot --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable comparator frame
    emitter.instruction("sub rsp, 48");                                         // locals, and rsp stays 16-byte aligned for the nested calls
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // keep b's slot before unboxing a clobbers it
    emitter.instruction("mov rax, rdi");                                        // both unboxing paths read the slot from rax
    emit_load_triple_x86_64(emitter, label, slots, "left");                     // a becomes rax=tag, rdi=lo, rdx=hi
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save a's runtime value tag
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // save a's low payload word
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // save a's high payload word
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload b's slot
    emit_load_triple_x86_64(emitter, label, slots, "right");                    // b becomes rax=tag, rdi=lo, rdx=hi
    emitter.instruction("mov rcx, rax");                                        // right tag
    emitter.instruction("mov r8, rdi");                                         // right low word
    emitter.instruction("mov r9, rdx");                                         // right high word
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // left tag
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // left low word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // left high word
    abi::emit_call_label(emitter, "__rt_php_sort_compare");                     // rax = PHP's sorting order of the two values
    if descending {
        emitter.instruction("neg rax");                                         // reverse the order without reversing equal elements
    }
    // -- restore the frame and return --
    emitter.instruction("add rsp, 48");                                         // release comparator locals
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the PHP ordering result
}

/// Turns the slot word in `rax` into the value triple `rax`/`rdi`/`rdx`.
fn emit_load_triple_x86_64(emitter: &mut Emitter, label: &str, slots: Slots, side: &str) {
    // -- unbox the cell, or describe the heap value --
    match slots {
        Slots::Boxed => abi::emit_call_label(emitter, "__rt_mixed_unbox"),
        Slots::Heap => {
            let null = format!("{label}_{side}_null");
            let ready = format!("{label}_{side}_ready");
            emitter.instruction("test rax, rax");                               // an empty slot holds PHP null
            emitter.instruction(&format!("jz {null}"));                         // report it without reading a header
            emitter.instruction("sub rsp, 16");                                 // keep the call boundary aligned
            emitter.instruction("mov QWORD PTR [rsp], rax");                    // keep the pointer across the classification
            abi::emit_call_label(emitter, "__rt_heap_kind");                    // 2 = list, 3 = hash, 4 = object
            emitter.instruction("add rax, 2");                                  // heap kinds 2/3/4 are value tags 4/5/6
            emitter.instruction("mov rdi, QWORD PTR [rsp]");                    // the pointer is the low payload word
            // -- restore the frame and return --
            emitter.instruction("add rsp, 16");                                 // release the temporary pointer
            emitter.instruction("xor edx, edx");                                // containers and objects have no high word
            emitter.instruction(&format!("jmp {ready}"));                       // the triple is complete
            emitter.label(&null);
            emitter.instruction("mov eax, 8");                                  // the null tag
            emitter.instruction("xor edi, edi");                                // null has no payload
            emitter.instruction("xor edx, edx");                                // null has no high word
            emitter.label(&ready);
        }
    }
}

/// Emits `__rt_hash_sort_require_orderable`, the hash-backed sibling of the packed guard.
///
/// Hash entries store one runtime tag per entry: a boxed `Mixed` cell (tag 7) or a managed
/// reference cell (tag 11) hides the comparable tag one level down. The guard walks every
/// occupied slot, normalizes those two shapes to the value they own, and joins the shared
/// `__rt_mixed_sort_resource` diagnostic for resources. Input/output: the hash table in
/// `x0` / `rdi`; the helper returns it unchanged so the caller can tail into the value sorter.
pub fn emit_hash_sort_require_orderable(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_require_orderable ---");
    emitter.label_global("__rt_hash_sort_require_orderable");

    match emitter.target.arch {
        Arch::AArch64 => {
            // -- skip a missing table, then look at its values --
            emitter.instruction("cbz x0, __rt_hash_sort_orderable_done");       // a null table has no entries to validate
            emitter.instruction("ldr x9, [x0]");                                // load the live entry count
            emitter.instruction("cbz x9, __rt_hash_sort_orderable_done");       // an empty hash is trivially sortable
            emitter.instruction("ldr x10, [x0, #8]");                           // load the entry-slot capacity
            emitter.instruction("ldr x11, [x0, #40]");                          // borrow the separate entry storage
            emitter.instruction("mov x12, #0");                                 // start at the first occupied slot
            emitter.label("__rt_hash_sort_orderable_scan");
            emitter.instruction("cmp x12, x10");                                // have all entry slots been inspected?
            emitter.instruction("b.hs __rt_hash_sort_orderable_done");          // return once every live value is supported
            emitter.instruction("lsl x13, x12, #6");                            // scale the slot index to the 64-byte entry size
            emitter.instruction("add x13, x11, x13");                           // address the current entry
            emitter.instruction("ldr x14, [x13]");                              // load the occupied marker
            emitter.instruction("cmp x14, #1");                                 // only live entries carry a value to compare
            emitter.instruction("b.ne __rt_hash_sort_orderable_next");          // skip empty and tombstone slots
            emitter.instruction("ldr x15, [x13, #40]");                         // load the entry runtime value tag
            emitter.instruction("cmp x15, #11");                                // does this entry belong to a PHP reference set?
            emitter.instruction("b.eq __rt_hash_sort_orderable_reference");     // the managed cell owns the comparable value
            emitter.instruction("cmp x15, #7");                                 // does this entry hold a boxed Mixed cell?
            emitter.instruction("b.eq __rt_hash_sort_orderable_boxed");         // the box carries the comparable tag
            emitter.instruction("b __rt_hash_sort_orderable_classify");         // inline scalar and object payloads are ready
            emitter.label("__rt_hash_sort_orderable_reference");
            emitter.instruction("ldr x16, [x13, #24]");                         // load the managed reference cell
            emitter.instruction("ldr x16, [x16]");                              // read the boxed Mixed value the cell owns
            emitter.instruction("ldr x15, [x16]");                              // read the comparable runtime tag
            emitter.instruction("b __rt_hash_sort_orderable_classify");         // classify the dereferenced value
            emitter.label("__rt_hash_sort_orderable_boxed");
            emitter.instruction("ldr x16, [x13, #24]");                         // load the boxed Mixed cell pointer
            emitter.instruction("ldr x15, [x16]");                              // read the comparison tag from the cell
            emitter.label("__rt_hash_sort_orderable_classify");
            emitter.instruction("cmp x15, #9");                                 // is this value a resource?
            emitter.instruction("b.eq __rt_hash_sort_orderable_resource");      // resources have no faithful ordering yet
            emitter.label("__rt_hash_sort_orderable_next");
            emitter.instruction("add x12, x12, #1");                            // advance to the next entry slot
            emitter.instruction("b __rt_hash_sort_orderable_scan");             // continue checking runtime tags
            emitter.label("__rt_hash_sort_orderable_done");
            emitter.instruction("ret");                                         // return the unchanged table pointer in x0
            emitter.label("__rt_hash_sort_orderable_resource");
            abi::emit_jump(emitter, "__rt_mixed_sort_reject_resource");       // share the explicit Mixed-sort fatal helper
        }
        Arch::X86_64 => {
            emitter.instruction("test rdi, rdi");                               // a null table has no entries to validate
            emitter.instruction("jz __rt_hash_sort_orderable_done_x86");        // return without touching a null table
            emitter.instruction("cmp QWORD PTR [rdi], 0");                      // does the hash hold any live entries?
            emitter.instruction("je __rt_hash_sort_orderable_done_x86");        // an empty hash is trivially sortable
            emitter.instruction("mov rcx, QWORD PTR [rdi + 8]");                // load the entry-slot capacity
            emitter.instruction("mov r8, QWORD PTR [rdi + 40]");                // borrow the separate entry storage
            emitter.instruction("xor r9d, r9d");                                // start at the first occupied slot
            emitter.label("__rt_hash_sort_orderable_scan_x86");
            emitter.instruction("cmp r9, rcx");                                 // have all entry slots been inspected?
            emitter.instruction("jae __rt_hash_sort_orderable_done_x86");       // return once every live value is supported
            emitter.instruction("mov r10, r9");                                 // copy the slot index before scaling
            emitter.instruction("shl r10, 6");                                  // scale the slot index to the 64-byte entry size
            emitter.instruction("add r10, r8");                                 // address the current entry
            emitter.instruction("cmp QWORD PTR [r10], 1");                      // only live entries carry a value to compare
            emitter.instruction("jne __rt_hash_sort_orderable_next_x86");       // skip empty and tombstone slots
            emitter.instruction("mov r11, QWORD PTR [r10 + 40]");               // load the entry runtime value tag
            emitter.instruction("cmp r11, 11");                                 // does this entry belong to a PHP reference set?
            emitter.instruction("je __rt_hash_sort_orderable_reference_x86");   // the managed cell owns the comparable value
            emitter.instruction("cmp r11, 7");                                  // does this entry hold a boxed Mixed cell?
            emitter.instruction("je __rt_hash_sort_orderable_boxed_x86");       // the box carries the comparable tag
            emitter.instruction("jmp __rt_hash_sort_orderable_classify_x86");   // inline scalar and object payloads are ready
            emitter.label("__rt_hash_sort_orderable_reference_x86");
            emitter.instruction("mov rdx, QWORD PTR [r10 + 24]");               // load the managed reference cell
            emitter.instruction("mov rdx, QWORD PTR [rdx]");                    // read the boxed Mixed value the cell owns
            emitter.instruction("mov r11, QWORD PTR [rdx]");                    // read the comparable runtime tag
            emitter.instruction("jmp __rt_hash_sort_orderable_classify_x86");   // classify the dereferenced value
            emitter.label("__rt_hash_sort_orderable_boxed_x86");
            emitter.instruction("mov rdx, QWORD PTR [r10 + 24]");               // load the boxed Mixed cell pointer
            emitter.instruction("mov r11, QWORD PTR [rdx]");                    // read the comparison tag from the cell
            emitter.label("__rt_hash_sort_orderable_classify_x86");
            emitter.instruction("cmp r11, 9");                                  // is this value a resource?
            emitter.instruction("je __rt_hash_sort_orderable_resource_x86");    // resources have no faithful ordering yet
            emitter.label("__rt_hash_sort_orderable_next_x86");
            emitter.instruction("add r9, 1");                                   // advance to the next entry slot
            emitter.instruction("jmp __rt_hash_sort_orderable_scan_x86");       // continue checking runtime tags
            emitter.label("__rt_hash_sort_orderable_done_x86");
            emitter.instruction("ret");                                         // return the unchanged table pointer in rax
            emitter.label("__rt_hash_sort_orderable_resource_x86");
            abi::emit_jump(emitter, "__rt_mixed_sort_reject_resource_x86");   // share the explicit Mixed-sort fatal helper
        }
    }
}
