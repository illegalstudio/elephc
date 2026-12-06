//! Purpose:
//! Detaches and releases the owners of a removed entry while its table is pinned.
//!
//! Called from:
//! - The compiler's mbstring query hash removal adapter.
//!
//! Key details:
//! - The adapter stages the table, normalized key, and pending flag in the aligned frame.
//! - Removal is published before any callback can inspect or replace the entry.

use crate::{Arch, Emitter, ValueTag, abi, hash_layout};

/// Pins the staged table, removes the selected entry, and releases its detached owners.
/// At entry the native pin argument and the stack record must refer to the same table.
/// Accumulates cleanup errors in the caller's pending flag at stack offset 48.
pub fn emit_pinned_entry_removal(emitter: &mut impl Emitter, prefix: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    // -- detach ownership and unlink before any PHP-visible cleanup --
    abi::emit_call_label(emitter, "__rt_hash_pin");
    key_call(emitter, "__rt_hash_get");
    emitter.instruction(if arm { "cmp x0, #0" } else { "test rax, rax" });      // a missing key has no removal owners
    branch(emitter, prefix, "eq", "je", "finish");
    emitter.instruction(if arm { "str x4, [sp, #64]" } else { "mov QWORD PTR [rsp + 64], r8" }); // preserve the borrowed entry across a non-PHP guard claim
    key_call(emitter, "__rt_hash_write_guard_claim");
    emitter.instruction(if arm { "str x0, [sp, #56]" } else { "mov QWORD PTR [rsp + 56], rax" }); // remember whether this deletion owns the old value release
    if arm {
        emitter.instruction("ldr x4, [sp, #64]");                               // recover the stable entry before any PHP callbacks
        hash_layout::emit_entry_value(emitter, "x4", "x10", "x9", "x11");
        emitter.instruction("str x9, [sp, #24]");                               // retain the value owner until protected cleanup
        emitter.instruction("str x10, [sp, #32]");                              // retain its release convention after tombstoning
        hash_layout::emit_entry_key(emitter, "x4", "x9", "x10");
        emitter.instruction("cmn x10, #1");                                     // integer keys own no separate bytes
        emitter.instruction("csel x9, xzr, x9, eq");                            // use a null owner for inline integer keys
        emitter.instruction("str x9, [sp, #40]");                               // detach key ownership before callbacks may reuse the slot
    } else {
        emitter.instruction("mov r8, QWORD PTR [rsp + 64]");                    // recover the stable entry before any PHP callbacks
        hash_layout::emit_entry_value(emitter, "r8", "r10", "r11", "rax");
        emitter.instruction("mov QWORD PTR [rsp + 24], r11");                   // retain its owner for protected cleanup
        emitter.instruction("mov QWORD PTR [rsp + 32], r10");                   // retain the release convention after tombstoning
        hash_layout::emit_entry_key(emitter, "r8", "r10", "r11");
        emitter.instruction("xor eax, eax");                                    // prepare no owner for an inline integer key
        emitter.instruction("cmp r11, -1");                                     // classify the owned key representation
        emitter.instruction("cmove r10, rax");                                  // string keys keep their separate allocation owner
        emitter.instruction("mov QWORD PTR [rsp + 40], r10");                   // detach key ownership before callbacks may reuse the slot
    }
    super::emit_unlink_pinned_entry(emitter, prefix);
    // -- release detached owners and the final pin behind the exception boundary --
    emitter.instruction(if arm { "ldr x9, [sp, #40]" } else { "mov r10, QWORD PTR [rsp + 40]" }); // inspect the detached string-key owner
    emitter.instruction(if arm { "cmp x9, #0" } else { "test r10, r10" });      // integer keys need no release
    branch(emitter, prefix, "eq", "je", "value");
    cleanup(emitter, "__rt_decref_any", 40);
    emitter.label(&format!("{prefix}_value"));
    emitter.instruction(if arm { "ldr x9, [sp, #56]" } else { "mov r10, QWORD PTR [rsp + 56]" }); // inspect the old value's guard ownership
    emitter.instruction(if arm { "cmp x9, #0" } else { "test r10, r10" });      // an outer destruction already consumes a borrowed entry
    branch(emitter, prefix, "eq", "je", "finish");
    emitter.instruction(if arm { "ldr x9, [sp, #32]" } else { "mov r10, QWORD PTR [rsp + 32]" }); // classify the detached payload after removal is visible
    for (tag, ac, xc, phase) in [
        (ValueTag::STRING, "eq", "je", "release"),
        (ValueTag::NULL, "eq", "je", "finish"),
        (ValueTag::CALLABLE, "eq", "je", "callable"),
        (ValueTag::INDEXED_ARRAY, "lo", "jb", "finish"),
    ] {
        let tag = tag.raw();
        emitter.instruction(&if arm { format!("cmp x9, #{tag}") } else { format!("cmp r10, {tag}") }); // distinguish owned strings, nulls, callables, and scalars
        branch(emitter, prefix, ac, xc, phase);
    }
    emitter.label(&format!("{prefix}_release"));
    cleanup(emitter, "__rt_decref_any", 24);
    jump(emitter, prefix, "finish");
    emitter.label(&format!("{prefix}_callable"));
    cleanup(emitter, "__rt_callable_descriptor_release", 24);
    emitter.label(&format!("{prefix}_finish"));
    cleanup(emitter, "__rt_hash_unpin", 0);
}

/// Calls a non-PHP lookup or guard claim using stable normalized query key bytes.
fn key_call(emitter: &mut impl Emitter, symbol: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    for (offset, a, x) in [(0, "x0", "rdi"), (8, "x1", "rsi"), (16, "x2", "rdx")] {
        emitter.instruction(&if arm { format!("ldr {a}, [sp, #{offset}]") } else { format!("mov {x}, QWORD PTR [rsp + {offset}]") }); // restore one borrowed lookup argument
    }
    abi::emit_call_label(emitter, symbol);
}

/// Retires one detached owner behind the shared native exception boundary.
fn cleanup(emitter: &mut impl Emitter, symbol: &str, offset: usize) {
    let arm = emitter.arch() == Arch::AArch64;
    emitter.instruction(&if arm { format!("ldr x1, [sp, #{offset}]") } else { format!("mov rsi, QWORD PTR [rsp + {offset}]") }); // recover the detached value or selected lifetime pin
    abi::emit_symbol_address(emitter, if arm { "x0" } else { "rdi" }, symbol);
    emitter.instruction(if arm { "add x2, sp, #48" } else { "lea rdx, [rsp + 48]" }); // accumulate pending state without skipping completed cleanup
    abi::emit_call_label(emitter, "__rt_cleanup_call");
}

/// Selects a removal phase with the active target's condition mnemonic.
fn branch(emitter: &mut impl Emitter, prefix: &str, arm: &str, x86: &str, phase: &str) {
    let op = if emitter.arch() == Arch::AArch64 { format!("b.{arm}") } else { x86.to_owned() };
    emitter.instruction(&format!("{op} {prefix}_{phase}"));                     // preserve the selected ownership or linkage decision
}

/// Transfers control within one pinned removal operation.
fn jump(emitter: &mut impl Emitter, prefix: &str, phase: &str) {
    let op = if emitter.arch() == Arch::AArch64 { "b" } else { "jmp" };
    emitter.instruction(&format!("{op} {prefix}_{phase}"));                     // keep pending state and detached owners in the same frame
}
