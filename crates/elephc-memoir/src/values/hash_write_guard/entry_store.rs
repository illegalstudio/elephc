//! Purpose:
//! Replaces a hash entry while retaining the selected table across reentrant cleanup.
//!
//! Called from:
//! - The compiler's mbstring capture and query store adapter.
//!
//! Key details:
//! - A lifetime pin keeps the selected table stable without creating a shared PHP owner.
//! - An old owner is released under a guard, then entry lookup starts again if callbacks changed it.
//! - New key bytes are persisted only when the operation inserts rather than replaces.

use crate::{Arch, Emitter, ValueTag, abi, hash_layout};
use super::{emit_borrowed_release, emit_stage_borrowed_release};

/// Replaces a normalized key from a caller-owned aligned stack record.
/// The selected hash also occupies the pin argument register. The record stores the hash,
/// borrowed key pair, pending value pair and tag, pending exception word, and guard spills.
pub fn emit_pinned_entry_store(emitter: &mut impl Emitter, prefix: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    abi::emit_call_label(emitter, "__rt_hash_pin");
    emitter.instruction(if arm { "ldr x9, [sp, #40]" } else { "mov r10, QWORD PTR [rsp + 40]" }); // inspect the captured value type
    crate::emit_compare_value_tag(emitter, if arm { "x9" } else { "r10" }, ValueTag::STRING);         // only captured strings need new byte storage
    branch(emitter, prefix, "ne", "jne", "value_ready");
    persist(emitter, 24);
    emitter.label(&format!("{prefix}_value_ready"));
    emitter.label(&format!("{prefix}_value_lookup"));
    key_call(emitter, "__rt_hash_write_guard_claim");
    emitter.instruction(if arm { "str x0, [sp, #56]" } else { "mov QWORD PTR [rsp + 56], rax" }); // retain whether this entry has an ordinary owner to release
    lookup(emitter);
    emitter.instruction(if arm { "cmp x0, #0" } else { "test rax, rax" });      // recognize a key that has no previous value owner
    branch(emitter, prefix, "eq", "je", "insert");
    emitter.instruction(if arm { "ldr x9, [sp, #56]" } else { "mov r10, QWORD PTR [rsp + 56]" }); // recover the entry owner claim after lookup
    emitter.instruction(if arm { "cmp x9, #0" } else { "test r10, r10" });      // an outer release already owns a borrowed previous value
    branch(emitter, prefix, "eq", "je", "write");
    crate::emit_compare_value_tag(emitter, if arm { "x3" } else { "rcx" }, ValueTag::STRING);         // recognize an overwritten string owner
    branch(emitter, prefix, "eq", "je", "release_any");
    crate::emit_compare_value_tag(emitter, if arm { "x3" } else { "rcx" }, ValueTag::NULL); // null owns no native allocation
    branch(emitter, prefix, "eq", "je", "write");
    crate::emit_compare_value_tag(emitter, if arm { "x3" } else { "rcx" }, ValueTag::CALLABLE); // callable descriptors use their dedicated release convention
    branch(emitter, prefix, "eq", "je", "release_callable");
    crate::emit_compare_value_tag(emitter, if arm { "x3" } else { "rcx" }, ValueTag::INDEXED_ARRAY); // arrays, objects, and Mixed cells own heap storage
    branch(emitter, prefix, "lo", "jb", "write");
    emitter.label(&format!("{prefix}_release_any"));
    emit_stage_borrowed_release(emitter, "__rt_decref_any");
    jump(emitter, prefix, "release_guard");
    emitter.label(&format!("{prefix}_release_callable"));
    emit_stage_borrowed_release(emitter, "__rt_callable_descriptor_release");
    emitter.label(&format!("{prefix}_release_guard"));
    emit_borrowed_release(emitter);
    emitter.instruction(if arm { "cmp x0, #0" } else { "test rax, rax" });      // a changed key now holds a new owner or no entry
    branch(emitter, prefix, "ne", "jne", "value_lookup");
    emitter.label(&format!("{prefix}_relookup"));
    lookup(emitter);
    emitter.instruction(if arm { "cmp x0, #0" } else { "test rax, rax" });      // recover a key after a callback changed the entry allocation
    branch(emitter, prefix, "eq", "je", "insert");
    emitter.label(&format!("{prefix}_write"));
    if arm {
        emitter.instruction("ldp x9, x10, [sp, #24]");                          // recover the new owned capture payload
        emitter.instruction("ldr x11, [sp, #40]");                              // recover the capture's concrete string or bool tag
        hash_layout::emit_store_entry_value(emitter, "x4", "x11", "x9", "x10");
    } else {
        emitter.instruction("mov r10, QWORD PTR [rsp + 24]");                   // recover the new owned capture low word
        emitter.instruction("mov r11, QWORD PTR [rsp + 32]");                   // recover the new owned capture high word
        emitter.instruction("mov r9, QWORD PTR [rsp + 40]");                    // recover the capture's concrete string or bool tag
        hash_layout::emit_store_entry_value(emitter, "r8", "r9", "r10", "r11");
    }
    jump(emitter, prefix, "finish");
    emitter.label(&format!("{prefix}_insert"));
    insert(emitter, prefix);
    emitter.label(&format!("{prefix}_finish"));
    emitter.instruction(if arm { "ldr x0, [sp]" } else { "mov rdi, QWORD PTR [rsp]" }); // retire the selected array's internal lifetime root
    cleanup(emitter, "__rt_hash_unpin");
}

/// Borrows the selected hash entry using stable key bytes from this write's frame.
fn lookup(emitter: &mut impl Emitter) {
    key_call(emitter, "__rt_hash_get");
}

/// Calls a nonmutating lookup or an ownership claim with the retained stable hash/key identity.
fn key_call(emitter: &mut impl Emitter, symbol: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    emitter.instruction(if arm { "ldr x0, [sp]" } else { "mov rdi, QWORD PTR [rsp]" }); // resolve the array selected for this write
    emitter.instruction(if arm { "ldr x1, [sp, #8]" } else { "mov rsi, QWORD PTR [rsp + 8]" }); // recover the exact key payload
    emitter.instruction(if arm { "ldr x2, [sp, #16]" } else { "mov rdx, QWORD PTR [rsp + 16]" }); // recover the normalized key high word
    abi::emit_call_label(emitter, symbol);
}

/// Persists a borrowed binary string pair and records the acquired native owner.
fn persist(emitter: &mut impl Emitter, offset: usize) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("ldp x1, x2, [sp, #{offset}]"));           // borrow the exact binary byte range
    } else {
        emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {offset}]"));   // borrow the binary byte pointer
        emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", offset + 8)); // borrow the exact byte length
    }
    abi::emit_call_label(emitter, "__rt_str_persist");
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("stp x1, x2, [sp, #{offset}]"));           // retain the acquired string owner until entry transfer
    } else {
        emitter.instruction(&format!("mov QWORD PTR [rsp + {offset}], rax"));   // retain the acquired string owner
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", offset + 8)); // retain its binary byte length
    }
}

/// Allocates room and transfers a new key/value pair without separating construction aliases.
fn insert(emitter: &mut impl Emitter, prefix: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    emitter.instruction(if arm { "ldr x0, [sp]" } else { "mov rdi, QWORD PTR [rsp]" }); // reload the stable destination header
    hash_layout::emit_load_header_field(
        emitter,
        if arm { "x9" } else { "r10" },
        if arm { "x0" } else { "rdi" },
        hash_layout::HeaderField::Count,
    );
    emitter.instruction(if arm { "lsl x9, x9, #2" } else { "shl r10, 2" });     // scale occupied slots for the load-factor comparison
    hash_layout::emit_load_header_field(
        emitter,
        if arm { "x10" } else { "r11" },
        if arm { "x0" } else { "rdi" },
        hash_layout::HeaderField::Capacity,
    );
    emitter.instruction(if arm { "add x10, x10, x10, lsl #1" } else { "imul r11, r11, 3" }); // calculate the three-quarter capacity threshold
    emitter.instruction(if arm { "cmp x9, x10" } else { "cmp r10, r11" });      // test whether insertion needs more storage
    branch(emitter, prefix, "lo", "jb", "capacity_ready");
    abi::emit_call_label(emitter, "__rt_hash_grow_owned");
    emitter.label(&format!("{prefix}_capacity_ready"));
    emitter.instruction(if arm { "ldr x9, [sp, #16]" } else { "mov r10, QWORD PTR [rsp + 16]" }); // inspect normalized key identity
    emitter.instruction(if arm { "cmn x9, #1" } else { "cmp r10, -1" });        // integer keys need no byte owner
    branch(emitter, prefix, "eq", "je", "key_ready");
    persist(emitter, 8);
    emitter.label(&format!("{prefix}_key_ready"));
    for (offset, a, x) in [(0, "x0", "rdi"), (8, "x1", "rsi"), (16, "x2", "rdx"),
        (24, "x3", "rcx"), (32, "x4", "r8"), (40, "x5", "r9")] {
        let instruction = if arm { format!("ldr {a}, [sp, #{offset}]") }
            else { format!("mov {x}, QWORD PTR [rsp + {offset}]") };
        emitter.instruction(&instruction);                                      // transfer the selected hash and fully owned key/value pair
    }
    abi::emit_call_label(emitter, "__rt_hash_insert_owned");
}

/// Runs one potentially throwing release while preserving this write's pending flag.
fn cleanup(emitter: &mut impl Emitter, symbol: &str) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("mov x1, x0");                                      // pass the unary release value through the protected C boundary
        abi::emit_symbol_address(emitter, "x0", symbol);
        emitter.instruction("add x2, sp, #48");                                 // keep pending state in the construction frame
    } else {
        emitter.instruction("mov rsi, rdi");                                    // pass the selected hash through the cleanup callback's C input
        abi::emit_symbol_address(emitter, "rdi", symbol);
        emitter.instruction("lea rdx, [rsp + 48]");                             // keep pending state in the construction frame
    }
    abi::emit_call_label(emitter, "__rt_cleanup_call");
}

/// Branches to a local construction phase using the selected target's condition mnemonics.
fn branch(emitter: &mut impl Emitter, prefix: &str, arm: &str, x86: &str, label: &str) {
    let instruction = if emitter.arch() == Arch::AArch64 { format!("b.{arm}") } else { x86.to_owned() };
    emitter.instruction(&format!("{instruction} {prefix}_{label}"));            // select the next construction phase from the current comparison
}

/// Transfers control to the named phase without crossing another ownership boundary.
fn jump(emitter: &mut impl Emitter, prefix: &str, label: &str) {
    let instruction = if emitter.arch() == Arch::AArch64 { "b" } else { "jmp" };
    emitter.instruction(&format!("{instruction} {prefix}_{label}"));            // continue the same capture write with its retained owners
}
