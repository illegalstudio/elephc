//! Purpose:
//! Tracks hash entry owners transferred to a protected construction-time release.
//!
//! Called from:
//! - Managed runtime emission, capture construction, and hash set/unset/conversion helpers.
//!
//! Key details:
//! - Records borrow the stable hash and key while the releasing caller retains their lifetime.
//! - A matching mutation invalidates the record and skips the already-transferred old owner.
//! - Ownership inspection leaves records unchanged when an existing Mixed slot needs no rewrite.
//! - Records are caller-owned; unlinking tolerates a newer guard above the completed scope.

use crate::{
    Arch, Emitter, abi,
    data::{DataTarget, StaticStorage},
};

const TOP: StaticStorage = StaticStorage {
    symbol: "_hash_write_guard_top",
    bytes: 8,
};

mod entry_store;
mod nested_cursor;

pub use entry_store::emit_pinned_entry_store;
pub use nested_cursor::{emit_open_nested_cursor, emit_pin_and_publish_cursor, emit_release_cursor};

/// Declares the active hash-write guard chain head.
pub(crate) fn append_storage(out: &mut String, target: &impl DataTarget) {
    TOP.append(out, target);
}

/// Clears an abandoned request's hash-write guard chain.
pub fn emit_clear_top(emitter: &mut impl Emitter) {
    emitter.emit_store_zero_to_symbol(TOP.symbol, 0);
}

/// Emits five-word caller records, read-only ownership inspection, and claims for normalized hash keys.
pub fn emit_hash_write_guards(emitter: &mut impl Emitter) {
    push_pop(emitter);
    claim(emitter);
}

/// Claims the previous entry owner in the hash-set frame, branching away if it is borrowed.
/// On AArch64 a claim can clobber the selected bucket address, so it is projected again.
pub fn emit_claim_hash_set_update(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("mov x0, x5");                                      // inspect ownership in the separated hash
        emitter.instruction("ldr x1, [sp, #8]");                                // recover the normalized key low word
        emitter.instruction("ldr x2, [sp, #16]");                               // recover the normalized key high word
        abi::emit_call_label(emitter, "__rt_hash_write_guard_claim");
        emitter.instruction("ldr x5, [sp, #0]");                                // reload the same hash after key comparison
        emitter.instruction("ldr x9, [sp, #48]");                               // reload the selected slot index
        crate::hash_layout::emit_entry_address(emitter, "x12", "x5", "x9");
        emitter.instruction("cbz x0, __rt_hash_set_write_value");               // update a borrowed entry without releasing it twice
    } else {
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // inspect ownership in the separated hash
        emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                   // recover the normalized key low word
        emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                   // recover the normalized key high word
        abi::emit_call_label(emitter, "__rt_hash_write_guard_claim");
        emitter.instruction("test rax, rax");                                   // check whether the entry still owns the old payload
        emitter.instruction("jz __rt_hash_set_write_value_x");                  // skip release while retaining the callee-saved slot
    }
}

/// Links records containing next/hash/key-low/key-high/changed and unlinks an exact record.
fn push_pop(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    emitter.label_global("__rt_hash_write_guard_push");
    if arm {
        abi::emit_load_symbol_to_reg(emitter, "x9", TOP.symbol, 0);
        emitter.instruction("stp x9, x1, [x0]");                                // retain the preceding guard and selected hash identity
        emitter.instruction("stp x2, x3, [x0, #16]");                           // borrow the selected normalized key for callback duration
        emitter.instruction("str xzr, [x0, #32]");                              // mark the current entry as borrowing its transferred owner
        abi::emit_store_reg_to_symbol(emitter, "x0", TOP.symbol, 0);
    } else {
        abi::emit_load_symbol_to_reg(emitter, "r10", TOP.symbol, 0);
        emitter.instruction("mov QWORD PTR [rdi], r10");                        // retain the preceding active guard
        emitter.instruction("mov QWORD PTR [rdi + 8], rsi");                    // retain the selected stable hash identity
        emitter.instruction("mov QWORD PTR [rdi + 16], rdx");                   // borrow the key payload until the callback returns
        emitter.instruction("mov QWORD PTR [rdi + 24], rcx");                   // retain integer identity or binary string length
        emitter.instruction("mov QWORD PTR [rdi + 32], 0");                     // mark the entry's old owner as already transferred
        abi::emit_store_reg_to_symbol(emitter, "rdi", TOP.symbol, 0);
    }
    emitter.instruction("ret");                                                 // leave ownership with the releasing caller
    emitter.label_global("__rt_hash_write_guard_pop");
    abi::emit_symbol_address(emitter, if arm { "x9" } else { "r10" }, TOP.symbol);
    emitter.label("__rt_hash_write_guard_pop_loop");
    emitter.instruction(if arm { "ldr x10, [x9]" } else { "mov r11, QWORD PTR [r10]" }); // inspect the record reached through the current link
    emitter.instruction(if arm { "cmp x10, #0" } else { "test r11, r11" });     // recognize an already-unlinked record
    emitter.instruction(if arm { "b.eq __rt_hash_write_guard_pop_done" } else { "je __rt_hash_write_guard_pop_done" }); // preserve newer guards when this scope is absent
    emitter.instruction(if arm { "cmp x10, x0" } else { "cmp r11, rdi" });      // find the exact completing construction scope
    emitter.instruction(if arm { "b.eq __rt_hash_write_guard_pop_found" } else { "je __rt_hash_write_guard_pop_found" }); // unlink only the requested record
    emitter.instruction(if arm { "mov x9, x10" } else { "mov r10, r11" });      // follow the preceding-record field as the next link
    emitter.instruction(if arm { "b __rt_hash_write_guard_pop_loop" } else { "jmp __rt_hash_write_guard_pop_loop" }); // scan older scopes without changing their state
    emitter.label("__rt_hash_write_guard_pop_found");
    emitter.instruction(if arm { "ldr x10, [x0]" } else { "mov r11, QWORD PTR [rdi]" }); // recover the completing scope's predecessor
    emitter.instruction(if arm { "str x10, [x9]" } else { "mov QWORD PTR [r10], r11" }); // preserve the chain around the removed record
    emitter.label("__rt_hash_write_guard_pop_done");
    emitter.instruction(if arm { "ldr x0, [x0, #32]" } else { "mov rax, QWORD PTR [rdi + 32]" }); // report whether a callback changed ownership of this key
    emitter.instruction("ret");                                                 // let the caller either finish or consume a newly installed owner
}

/// Inspects or claims an entry owner, returning zero when protected release already owns the payload.
fn claim(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    emitter.label_global("__rt_hash_write_guard_claim");
    emitter.instruction(if arm { "mov x12, #1" } else { "mov r9d, 1" });        // mark matching records after inspecting their previous ownership
    emitter.instruction(if arm { "b __rt_hash_write_guard_inspect" } else { "jmp __rt_hash_write_guard_inspect" }); // share key matching between claims and read-only inspections
    emitter.label_global("__rt_hash_write_guard_owns");
    emitter.instruction(if arm { "mov x12, #0" } else { "xor r9d, r9d" });      // inspect ownership without invalidating an unchanged slot
    emitter.label_shared("__rt_hash_write_guard_inspect");
    abi::emit_load_symbol_to_reg(emitter, if arm { "x9" } else { "r10" }, TOP.symbol, 0);
    emitter.instruction(if arm { "cmp x9, #0" } else { "test r10, r10" });      // ordinary writes usually have no active construction scopes
    emitter.instruction(if arm { "b.eq __rt_hash_write_guard_claim_ordinary" } else { "je __rt_hash_write_guard_claim_ordinary" }); // return an ordinary owner without allocating a frame
    if arm {
        emitter.instruction("sub sp, sp, #64");                                 // reserve key identity, iteration state, and linkage
        emitter.instruction("stp x29, x30, [sp, #48]");                         // preserve the mutator across key equality calls
        emitter.instruction("add x29, sp, #48");                                // establish an aligned guard scan frame
        emitter.instruction("stp x0, x1, [sp]");                                // retain hash identity and incoming key payload
        emitter.instruction("stp x2, x9, [sp, #16]");                           // retain normalized key length and the first record
        emitter.instruction("mov x10, #1");                                     // start with the assumption that the entry owns its value
        emitter.instruction("str x10, [sp, #32]");                              // retain ownership across each matching scope
        emitter.instruction("str x12, [sp, #40]");                              // preserve whether this lookup also claims matching owners
    } else {
        emitter.instruction("push rbp");                                        // preserve linkage and align key-comparison calls
        emitter.instruction("mov rbp, rsp");                                    // establish a stable guard scan frame
        emitter.instruction("sub rsp, 48");                                     // retain the input identity and scan state
        emitter.instruction("mov QWORD PTR [rsp], rdi");                        // retain the mutating hash identity
        emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                    // retain the incoming normalized key payload
        emitter.instruction("mov QWORD PTR [rsp + 16], rdx");                   // retain the key high word
        emitter.instruction("mov QWORD PTR [rsp + 24], r10");                   // start with the newest active scope
        emitter.instruction("mov QWORD PTR [rsp + 32], 1");                     // assume ordinary ownership until a borrowing scope matches
        emitter.instruction("mov QWORD PTR [rsp + 40], r9");                    // preserve whether this lookup also claims matching owners
    }
    emitter.label("__rt_hash_write_guard_claim_loop");
    emitter.instruction(if arm { "ldr x9, [sp, #24]" } else { "mov r10, QWORD PTR [rsp + 24]" }); // recover the current scope after any comparison
    emitter.instruction(if arm { "cmp x9, #0" } else { "test r10, r10" });      // recognize the end of active scopes
    emitter.instruction(if arm { "b.eq __rt_hash_write_guard_claim_done" } else { "je __rt_hash_write_guard_claim_done" }); // return the accumulated ownership decision
    emitter.instruction(if arm { "ldr x10, [x9, #8]" } else { "mov r11, QWORD PTR [r10 + 8]" }); // read the scope's stable hash identity
    emitter.instruction(if arm { "ldr x11, [sp]" } else { "cmp r11, QWORD PTR [rsp]" }); // compare the actual mutating container with the scoped container
    if arm { emitter.instruction("cmp x10, x11"); }                             // distinguish a COW clone from the original scoped hash
    emitter.instruction(if arm { "b.ne __rt_hash_write_guard_claim_next" } else { "jne __rt_hash_write_guard_claim_next" }); // a different container has independent entry ownership
    if arm {
        emitter.instruction("ldp x1, x2, [sp, #8]");                            // pass the mutator's normalized key
        emitter.instruction("ldp x3, x4, [x9, #16]");                           // pass the scoped key without copying bytes
    } else {
        emitter.instruction("mov rdi, QWORD PTR [rsp + 8]");                    // pass the mutator's key payload
        emitter.instruction("mov rsi, QWORD PTR [rsp + 16]");                   // pass its normalized high word
        emitter.instruction("mov rdx, QWORD PTR [r10 + 16]");                   // borrow the scoped key payload
        emitter.instruction("mov rcx, QWORD PTR [r10 + 24]");                   // borrow the scoped normalized high word
    }
    abi::emit_call_label(emitter, "__rt_hash_key_eq");
    emitter.instruction(if arm { "cmp x0, #0" } else { "test rax, rax" });      // recognize an unrelated key in the same hash
    emitter.instruction(if arm { "b.eq __rt_hash_write_guard_claim_next" } else { "je __rt_hash_write_guard_claim_next" }); // leave other entries' ownership unchanged
    if arm {
        emitter.instruction("ldr x9, [sp, #24]");                               // recover the matching scope after equality
        emitter.instruction("ldr x10, [x9, #32]");                              // zero means its current value is already being released
        emitter.instruction("ldr x11, [sp, #32]");                              // recover the accumulated ownership decision
        emitter.instruction("and x11, x11, x10");                               // reject a second release of any borrowed old owner
        emitter.instruction("str x11, [sp, #32]");                              // retain that decision while scanning outer scopes
        emitter.instruction("ldr x12, [sp, #40]");                              // read whether ownership inspection should mutate the record
        emitter.instruction("cbz x12, __rt_hash_write_guard_claim_next");       // leave ownership unchanged during a read-only probe
        emitter.instruction("mov x10, #1");                                     // subsequent writes own whatever this mutation publishes
        emitter.instruction("str x10, [x9, #32]");                              // tell the releasing caller to inspect the new entry owner
    } else {
        emitter.instruction("mov r10, QWORD PTR [rsp + 24]");                   // recover the matching scope after equality
        emitter.instruction("mov r11, QWORD PTR [r10 + 32]");                   // zero identifies an already-transferred old owner
        emitter.instruction("and QWORD PTR [rsp + 32], r11");                   // suppress duplicate release of that borrowed value
        emitter.instruction("cmp QWORD PTR [rsp + 40], 0");                     // read whether ownership inspection should mutate the record
        emitter.instruction("je __rt_hash_write_guard_claim_next");             // leave ownership unchanged during a read-only probe
        emitter.instruction("mov QWORD PTR [r10 + 32], 1");                     // notify the releasing caller that this key is being replaced or removed
    }
    emitter.label("__rt_hash_write_guard_claim_next");
    emitter.instruction(if arm { "ldr x9, [sp, #24]" } else { "mov r10, QWORD PTR [rsp + 24]" }); // recover the current record without retaining comparison scratch registers
    emitter.instruction(if arm { "ldr x9, [x9]" } else { "mov r10, QWORD PTR [r10]" }); // follow the preceding active scope
    emitter.instruction(if arm { "str x9, [sp, #24]" } else { "mov QWORD PTR [rsp + 24], r10" }); // retain the next record across comparison
    emitter.instruction(if arm { "b __rt_hash_write_guard_claim_loop" } else { "jmp __rt_hash_write_guard_claim_loop" }); // consider every matching outer scope
    emitter.label("__rt_hash_write_guard_claim_done");
    if arm {
        emitter.instruction("ldr x0, [sp, #32]");                               // return whether this mutation owns the previous value
        emitter.instruction("ldp x29, x30, [sp, #48]");                         // restore caller linkage after the scan
        emitter.instruction("add sp, sp, #64");                                 // release local scan state
    } else {
        emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                   // return whether an ordinary previous owner remains
        emitter.instruction("add rsp, 48");                                     // release local scan state
        emitter.instruction("pop rbp");                                         // restore caller linkage
    }
    emitter.instruction("ret");                                                 // return the owner-claim result
    emitter.label("__rt_hash_write_guard_claim_ordinary");
    emitter.instruction(if arm { "mov x0, #1" } else { "mov eax, 1" });         // report ordinary ownership when no scope is active
    emitter.instruction("ret");                                                 // avoid key comparisons on the ordinary mutation path
}

/// Spills the old payload and its release operation before linking a borrowing scope.
pub fn emit_stage_borrowed_release(emitter: &mut impl Emitter, symbol: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    emitter.instruction(if arm { "str x1, [sp, #96]" } else { "mov QWORD PTR [rsp + 96], rdi" }); // transfer the previous entry owner to this protected release
    abi::emit_symbol_address(emitter, if arm { "x9" } else { "r10" }, symbol);
    emitter.instruction(if arm { "str x9, [sp, #104]" } else { "mov QWORD PTR [rsp + 104], r10" }); // retain the type-specific release operation
}

/// Keeps an observable old entry borrowed while its owner is released behind the exception boundary.
pub fn emit_borrowed_release(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    emitter.instruction(if arm { "add x0, sp, #56" } else { "lea rdi, [rsp + 56]" }); // supply the caller-owned five-word scope record
    emitter.instruction(if arm { "ldr x1, [sp]" } else { "mov rsi, QWORD PTR [rsp]" }); // retain the selected stable array identity
    emitter.instruction(if arm { "ldr x2, [sp, #8]" } else { "mov rdx, QWORD PTR [rsp + 8]" }); // borrow the current normalized key payload
    emitter.instruction(if arm { "ldr x3, [sp, #16]" } else { "mov rcx, QWORD PTR [rsp + 16]" }); // retain integer identity or exact string length
    abi::emit_call_label(emitter, "__rt_hash_write_guard_push");
    emitter.instruction(if arm { "ldr x0, [sp, #104]" } else { "mov rdi, QWORD PTR [rsp + 104]" }); // recover the protected release operation
    emitter.instruction(if arm { "ldr x1, [sp, #96]" } else { "mov rsi, QWORD PTR [rsp + 96]" }); // release the previous owner exactly once
    emitter.instruction(if arm { "add x2, sp, #48" } else { "lea rdx, [rsp + 48]" }); // preserve pending state across recursive PHP callbacks
    abi::emit_call_label(emitter, "__rt_cleanup_call");
    emitter.instruction(if arm { "add x0, sp, #56" } else { "lea rdi, [rsp + 56]" }); // end this scope only after the protected release returned
    abi::emit_call_label(emitter, "__rt_hash_write_guard_pop");
}
