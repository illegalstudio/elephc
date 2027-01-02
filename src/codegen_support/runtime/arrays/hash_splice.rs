//! Purpose:
//! Emits the `__rt_hash_splice` runtime helper: `array_splice()` over a hash payload.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The source is only read. Both results are new tables that retain or persist what they hold,
//!   so the caller can publish the kept one and then release the source.
//! - Integer keys are renumbered in both results and string keys survive, as in php-src.
//! - The window is cut with `__rt_hash_slice`, so the two share PHP's offset and length rules.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

use super::slice_bounds::emit_slice_bounds;

/// Emits the helper for the active target.
///
/// # ABI
/// - Input: `x0` / `rdi` = borrowed source hash, `x1` / `rsi` = `$offset`, `x2` / `rdx` =
///   `$length`, `x3` / `rcx` = whether `$length` was passed, `x4` / `r8` = borrowed packed array
///   of values to insert, or 0.
/// - Output: `x0` / `rax` = owned hash of the removed entries, `x1` / `rdx` = owned hash of the
///   entries that stay, with the inserted values in place of the removed ones.
pub fn emit_hash_splice(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_splice ---");
    emitter.label_global("__rt_hash_splice");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body; see [`emit_hash_splice`] for the contract.
fn emit_aarch64(emitter: &mut Emitter) {
    // Stack layout: [0] source, [8] offset, [16] window end, [24] inserted values,
    // [32] removed entries, [40] entries before the window, [48] entries after it, [64] x29/x30
    emitter.instruction("sub sp, sp, #80");                                     // reserve the splice state and linkage
    emitter.instruction("stp x29, x30, [sp, #64]");                             // preserve frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the splice frame
    emit_slice_bounds(emitter, "__rt_hash_splice");
    emitter.instruction("stp x0, x1, [sp]");                                    // save the source table and the window start
    emitter.instruction("add x9, x1, x2");                                      // compute the position after the window
    emitter.instruction("stp x9, x4, [sp, #16]");                               // save the window end and the inserted values

    // -- copy the removed window, then the entries on each side of it --
    emitter.instruction("mov x3, #1");                                          // the normalized length is explicit
    emitter.instruction("mov x4, #0");                                          // renumber integer keys
    abi::emit_call_label(emitter, "__rt_hash_slice");
    emitter.instruction("str x0, [sp, #32]");                                   // save the removed entries
    emitter.instruction("ldp x0, x2, [sp]");                                    // take everything before the window
    emitter.instruction("mov x1, #0");                                          // start at the first entry
    emitter.instruction("mov x3, #1");                                          // the window start bounds the copy
    emitter.instruction("mov x4, #0");                                          // renumber integer keys
    abi::emit_call_label(emitter, "__rt_hash_slice");
    emitter.instruction("str x0, [sp, #40]");                                   // save the leading entries
    emitter.instruction("ldr x0, [sp]");                                        // reload the source table
    emitter.instruction("ldr x1, [sp, #16]");                                   // start after the window
    emitter.instruction("mov x2, #0");                                          // the length is not used
    emitter.instruction("mov x3, #0");                                          // take every remaining entry
    emitter.instruction("mov x4, #0");                                          // renumber integer keys
    abi::emit_call_label(emitter, "__rt_hash_slice");
    emitter.instruction("str x0, [sp, #48]");                                   // save the trailing entries

    // -- append the inserted values, then the trailing entries --
    emitter.instruction("ldr x2, [sp, #24]");                                   // load the values to insert
    emitter.instruction("cbz x2, __rt_hash_splice_tail");                       // nothing was given to insert
    emitter.instruction("ldr x0, [sp, #40]");                                   // the leading entries come first
    emitter.instruction("mov x1, #5");                                          // they are a hash
    emitter.instruction("mov x3, #4");                                          // the inserted values are a packed array
    abi::emit_call_label(emitter, "__rt_array_merge_boxed");
    emitter.instruction("ldr x9, [sp, #40]");                                   // take the previous leading table
    emitter.instruction("str x0, [sp, #40]");                                   // keep the longer one instead
    emitter.instruction("mov x0, x9");                                          // release the table that was copied
    abi::emit_call_label(emitter, "__rt_decref_hash");
    emitter.label("__rt_hash_splice_tail");
    emitter.instruction("ldp x0, x2, [sp, #40]");                               // join the leading and trailing entries
    emitter.instruction("mov x1, #5");                                          // the leading entries are a hash
    emitter.instruction("mov x3, #5");                                          // the trailing entries are a hash
    abi::emit_call_label(emitter, "__rt_array_merge_boxed");
    emitter.instruction("str x0, [sp, #24]");                                   // save the entries that stay
    emitter.instruction("ldr x0, [sp, #40]");                                   // release the leading copy
    abi::emit_call_label(emitter, "__rt_decref_hash");
    emitter.instruction("ldr x0, [sp, #48]");                                   // release the trailing copy
    abi::emit_call_label(emitter, "__rt_decref_hash");
    emitter.instruction("ldr x0, [sp, #32]");                                   // return the removed entries
    emitter.instruction("ldr x1, [sp, #24]");                                   // return the entries that stay
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the splice frame
    emitter.instruction("ret");                                                 // return both owned tables
}

/// Emits the x86_64 body; see [`emit_hash_splice`] for the contract.
fn emit_x86_64(emitter: &mut Emitter) {
    // Stack layout: [rbp-8] source, [rbp-16] offset, [rbp-24] window end, [rbp-32] inserted
    // values, [rbp-40] removed entries, [rbp-48] entries before the window, [rbp-56] after it
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the splice frame
    emitter.instruction("sub rsp, 64");                                         // reserve the splice state on an aligned stack
    emit_slice_bounds(emitter, "__rt_hash_splice");
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the source table
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the window start
    emitter.instruction("lea r10, [rsi + rdx]");                                // compute the position after the window
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // save the window end
    emitter.instruction("mov QWORD PTR [rbp - 32], r8");                        // save the inserted values

    // -- copy the removed window, then the entries on each side of it --
    emitter.instruction("mov ecx, 1");                                          // the normalized length is explicit
    emitter.instruction("xor r8d, r8d");                                        // renumber integer keys
    abi::emit_call_label(emitter, "__rt_hash_slice");
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the removed entries
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the source table
    emitter.instruction("xor esi, esi");                                        // start at the first entry
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // take everything before the window
    emitter.instruction("mov ecx, 1");                                          // the window start bounds the copy
    emitter.instruction("xor r8d, r8d");                                        // renumber integer keys
    abi::emit_call_label(emitter, "__rt_hash_slice");
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the leading entries
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the source table
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // start after the window
    emitter.instruction("xor edx, edx");                                        // the length is not used
    emitter.instruction("xor ecx, ecx");                                        // take every remaining entry
    emitter.instruction("xor r8d, r8d");                                        // renumber integer keys
    abi::emit_call_label(emitter, "__rt_hash_slice");
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the trailing entries

    // -- append the inserted values, then the trailing entries --
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // load the values to insert
    emitter.instruction("test rdx, rdx");                                       // was anything given to insert?
    emitter.instruction("je __rt_hash_splice_tail");                            // nothing was given to insert
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // the leading entries come first
    emitter.instruction("mov esi, 5");                                          // they are a hash
    emitter.instruction("mov ecx, 4");                                          // the inserted values are a packed array
    abi::emit_call_label(emitter, "__rt_array_merge_boxed");
    emitter.instruction("xchg rax, QWORD PTR [rbp - 48]");                      // keep the longer table and take the previous one
    abi::emit_call_label(emitter, "__rt_decref_hash");
    emitter.label("__rt_hash_splice_tail");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // join the leading entries
    emitter.instruction("mov esi, 5");                                          // the leading entries are a hash
    emitter.instruction("mov rdx, QWORD PTR [rbp - 56]");                       // with the trailing entries
    emitter.instruction("mov ecx, 5");                                          // the trailing entries are a hash
    abi::emit_call_label(emitter, "__rt_array_merge_boxed");
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the entries that stay
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // release the leading copy
    abi::emit_call_label(emitter, "__rt_decref_hash");
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // release the trailing copy
    abi::emit_call_label(emitter, "__rt_decref_hash");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // return the removed entries
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // return the entries that stay
    emitter.instruction("leave");                                               // release the splice frame
    emitter.instruction("ret");                                                 // return both owned tables
}
