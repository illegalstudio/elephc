//! Purpose:
//! Proves that one typed indexed-array release owns no PHP-visible child cleanup.
//!
//! Called from:
//! - super::emit_cleanup_invoke() after scalar callback authentication rejects an entry.
//!
//! Key details:
//! - Only the exact __rt_decref_array callback and a live managed array qualify.
//! - Logical length zero excludes child releases regardless of reserved capacity.
//! - Hash-promoted storage, nonempty arrays and other callbacks retain protection.
//! - The shared direct stub invokes the original callback and preserves GC semantics.

use crate::{abi, Arch, Emitter};

/// Entry label used after the scalar callback proof declines a candidate.
pub const CANDIDATE: &str = "__rt_cleanup_invoke_empty_array_candidate";

/// Emits a separate empty-array proof without changing the scalar or protected body.
pub fn emit_candidate(emitter: &mut impl Emitter, protected: &str, direct: &str) {
    emitter.label(CANDIDATE);
    match emitter.arch() {
        Arch::AArch64 => emit_aarch64(emitter, protected, direct),
        Arch::X86_64 => emit_x86(emitter, protected, direct),
    }
}

/// Preserves AAPCS64 inputs while authenticating an empty indexed array.
fn emit_aarch64(emitter: &mut impl Emitter, protected: &str, direct: &str) {
    // -- authenticate the typed array callback before borrowing a header --
    abi::emit_symbol_address(emitter, "x9", "__rt_decref_array");
    emitter.instruction("cmp x0, x9");                                          // only the original typed indexed-array dispatcher has this proof
    emitter.instruction(&format!("b.ne {protected}"));                          // arbitrary callbacks keep the protected path
    crate::heap_kind::emit_branch_register_outside_heap(
        emitter,
        "x1",
        "x9",
        "x10",
        crate::heap_kind::HeapStart::Payload,
        protected,
    );
    emitter.instruction("ldr w10, [x1, #-12]");                                 // inspect the actual owner count without changing it
    emitter.instruction(&format!("cbz w10, {protected}"));                      // freed or collector-doomed storage is not admitted
    emitter.instruction("ldr w10, [x1, #-16]");                                 // borrow the allocated payload byte count
    emitter.instruction("cmp w10, #24");                                        // indexed arrays own a three-word header
    emitter.instruction(&format!("b.lo {protected}"));                          // short storage cannot qualify as an array
    emitter.instruction("ldr x10, [x1, #-8]");                                  // retain all storage and collector flags in the actual header
    crate::heap_kind::emit_extract_kind_byte(emitter, "x10", "x10");
    emitter.instruction(&format!("cmp x10, #{}", crate::layout::ARRAY_KIND));   // only indexed arrays use this length layout
    emitter.instruction(&format!("b.ne {protected}"));                          // promoted hashes and all other kinds remain protected
    emitter.instruction("ldr x10, [x1]");                                       // length counts owned children; capacity may already reserve four slots
    emitter.instruction(&format!("cbnz x10, {protected}"));                     // any logical element may execute PHP cleanup
    emitter.instruction(&format!("b {direct}"));                                // invoke the authenticated dispatcher with its original GC behavior
}

/// Preserves System V inputs while authenticating an empty indexed array.
fn emit_x86(emitter: &mut impl Emitter, protected: &str, direct: &str) {
    // -- validate the exact typed callback and managed header --
    abi::emit_symbol_address(emitter, "r9", "__rt_decref_array");
    emitter.instruction("cmp rdi, r9");                                         // only the typed indexed-array dispatcher qualifies here
    emitter.instruction(&format!("jne {protected}"));                           // other callbacks retain their existing handler
    crate::heap_kind::emit_branch_register_outside_heap(
        emitter,
        "rsi",
        "r9",
        "r10",
        crate::heap_kind::HeapStart::Payload,
        protected,
    );
    emitter.instruction("cmp DWORD PTR [rsi - 12], 0");                         // require a live real owner
    emitter.instruction(&format!("je {protected}"));                            // freed and collector-doomed blocks remain protected
    emitter.instruction("cmp DWORD PTR [rsi - 16], 24");                        // require the complete indexed-array header
    emitter.instruction(&format!("jb {protected}"));                            // reject malformed short storage
    emitter.instruction("mov r10, QWORD PTR [rsi - 8]");                        // preserve the full stamped kind word for validation
    emitter.instruction("mov r11, r10");                                        // retain the low kind bits while authenticating the marker
    emitter.instruction("shr r11, 32");                                         // isolate the x86 managed-heap marker
    emitter.instruction(&format!("cmp r11, {}", crate::layout::X86_64_HEAP_MAGIC_HI32)); // reject unstamped headers
    emitter.instruction(&format!("jne {protected}"));                           // only managed indexed arrays can qualify
    crate::heap_kind::emit_extract_kind_byte(emitter, "r10d", "r10d");
    emitter.instruction(&format!("cmp r10d, {}", crate::layout::ARRAY_KIND));   // require actual indexed storage rather than a promoted hash
    emitter.instruction(&format!("jne {protected}"));                           // other kinds retain the existing cleanup boundary
    emitter.instruction("cmp QWORD PTR [rsi], 0");                              // only logical length matters, not reserved capacity
    emitter.instruction(&format!("jne {protected}"));                           // nonempty arrays may own throwing child destructors
    emitter.instruction(&format!("jmp {direct}"));                              // preserve original refcounts, retirement hooks and sweep suppression
}
