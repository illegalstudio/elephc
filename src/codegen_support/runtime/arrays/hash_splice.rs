//! Purpose:
//! Emits the `__rt_hash_splice` runtime helper assembly: `array_splice()` over an associative
//! source, producing the removed window and the rebuilt receiver as two fresh hashes.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - A splice renumbers every integer key on both sides of the window and keeps string keys, so
//!   the receiver is rebuilt as `head + replacement + tail` rather than edited in place.
//! - The window and both kept parts come from `__rt_hash_slice`, and `__rt_array_merge_boxed`
//!   joins them. Those helpers own the rules for keys, value ownership and reference cells.
//! - The source is only borrowed. Both results retain what they hold, so the caller can release
//!   the source afterwards without running a destructor for a surviving value.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

use super::slice_bounds::emit_slice_bounds;

/// Emits the `__rt_hash_splice` runtime helper for associative (hash) sources.
///
/// # ABI
/// - Input: `x0` / `rdi` = borrowed source hash, `x1` / `rsi` = `$offset`, `x2` / `rdx` =
///   `$length`, `x3` / `rcx` = whether `$length` was passed (0 = take everything from the
///   offset), `x4` / `r8` = borrowed packed replacement array, or 0 to insert nothing.
/// - Output: `x0` / `rax` = owned hash of the removed entries, `x1` / `rdx` = owned hash that
///   replaces the source.
pub fn emit_hash_splice(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_splice ---");
    emitter.label_global("__rt_hash_splice");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body.
///
/// Stack layout: `[sp, #0]` source, `[sp, #8]` replacement, `[sp, #16]` window start,
/// `[sp, #24]` window end, `[sp, #32]` removed hash, `[sp, #40]` rebuilt hash, `[sp, #48]` tail
/// hash, `[sp, #56]` merged hash, `[sp, #64]` saved frame pointer and return address.
fn emit_aarch64(emitter: &mut Emitter) {
    // -- set up the frame and normalize the PHP window --
    emitter.instruction("sub sp, sp, #80");                                     // allocate the hash-splice frame
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // set up the hash-splice frame pointer
    emitter.instruction("stp x0, x4, [sp]");                                    // save the borrowed source and replacement across helper calls
    emit_slice_bounds(emitter, "__rt_hash_splice");
    emitter.instruction("add x9, x1, x2");                                      // x9 = one past the last removed position
    emitter.instruction("stp x1, x9, [sp, #16]");                               // save the normalized window start and end

    // -- copy the removed window --
    emitter.instruction("mov x3, #1");                                          // the normalized window length is explicit
    emitter.instruction("mov x4, #0");                                          // renumber the removed integer keys from zero
    emitter.instruction("bl __rt_hash_slice");                                  // copy the window; string keys survive
    emitter.instruction("str x0, [sp, #32]");                                   // save the removed hash for the return value

    // -- start the rebuilt receiver from the entries before the window --
    emitter.instruction("ldr x0, [sp]");                                        // x0 = borrowed source hash
    emitter.instruction("mov x1, #0");                                          // the kept head starts at the first entry
    emitter.instruction("ldr x2, [sp, #16]");                                   // the kept head stops where the window starts
    emitter.instruction("mov x3, #1");                                          // the head length is explicit, even when it is zero
    emitter.instruction("mov x4, #0");                                          // renumber the kept integer keys from zero
    emitter.instruction("bl __rt_hash_slice");                                  // copy the kept head
    emitter.instruction("str x0, [sp, #40]");                                   // save the rebuilt hash

    // -- append the replacement values --
    emitter.instruction("ldr x2, [sp, #8]");                                    // x2 = borrowed replacement array
    emitter.instruction("cbz x2, __rt_hash_splice_tail");                       // nothing to insert between the kept parts
    emitter.instruction("mov x3, #4");                                          // the replacement is a packed array
    emit_append_aarch64(emitter);

    // -- append the entries after the window --
    emitter.label("__rt_hash_splice_tail");
    emitter.instruction("ldr x0, [sp]");                                        // x0 = borrowed source hash
    emitter.instruction("ldr x1, [sp, #24]");                                   // the kept tail starts where the window ends
    emitter.instruction("mov x2, #0");                                          // placeholder length, ignored by the open-ended slice
    emitter.instruction("mov x3, #0");                                          // take every remaining entry
    emitter.instruction("mov x4, #0");                                          // the merge renumbers integer keys, so none need keeping
    emitter.instruction("bl __rt_hash_slice");                                  // copy the kept tail
    emitter.instruction("str x0, [sp, #48]");                                   // save the tail so it can be released after the merge
    emitter.instruction("mov x2, x0");                                          // append the tail to the rebuilt hash
    emitter.instruction("mov x3, #5");                                          // the tail is an associative hash
    emit_append_aarch64(emitter);
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload the temporary tail
    emitter.instruction("bl __rt_decref_hash");                                 // release the tail; the rebuilt hash retains its values

    // -- return both owned hashes --
    emitter.instruction("ldp x0, x1, [sp, #32]");                               // x0 = removed hash, x1 = rebuilt hash
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // deallocate the hash-splice frame
    emitter.instruction("ret");                                                 // return the removed and rebuilt hashes
}

/// Merges the borrowed payload/tag pair in `x2`/`x3` onto the rebuilt hash in `[sp, #40]`.
///
/// The merge returns a fresh hash that retains every entry, so the previous one is released.
fn emit_append_aarch64(emitter: &mut Emitter) {
    emitter.instruction("ldr x0, [sp, #40]");                                   // x0 = rebuilt hash so far
    emitter.instruction("mov x1, #5");                                          // the rebuilt receiver is an associative hash
    emitter.instruction("bl __rt_array_merge_boxed");                           // append the entries and continue the integer numbering
    emitter.instruction("str x0, [sp, #56]");                                   // keep the merged hash while the old one is released
    emitter.instruction("ldr x0, [sp, #40]");                                   // reload the superseded hash
    emitter.instruction("bl __rt_decref_hash");                                 // release it; the merged hash retains its values
    emitter.instruction("ldr x9, [sp, #56]");                                   // reload the merged hash
    emitter.instruction("str x9, [sp, #40]");                                   // publish it as the rebuilt hash
}

/// Emits the x86_64 body, step for step the same as [`emit_aarch64`].
///
/// Frame layout: `[rbp - 8]` source, `[rbp - 16]` replacement, `[rbp - 24]` window start,
/// `[rbp - 32]` window end, `[rbp - 40]` removed hash, `[rbp - 48]` rebuilt hash, `[rbp - 56]`
/// tail hash, `[rbp - 64]` merged hash. `__rt_decref_hash` reads its pointer from `rax`.
fn emit_x86_64(emitter: &mut Emitter) {
    // -- set up the frame and normalize the PHP window --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 64");                                         // reserve aligned spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the borrowed source across helper calls
    emitter.instruction("mov QWORD PTR [rbp - 16], r8");                        // save the borrowed replacement across helper calls
    emit_slice_bounds(emitter, "__rt_hash_splice");
    emitter.instruction("mov QWORD PTR [rbp - 24], rsi");                       // save the normalized window start
    emitter.instruction("lea r10, [rsi + rdx]");                                // r10 = one past the last removed position
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // save the normalized window end

    // -- copy the removed window --
    emitter.instruction("mov ecx, 1");                                          // the normalized window length is explicit
    emitter.instruction("xor r8d, r8d");                                        // renumber the removed integer keys from zero
    emitter.instruction("call __rt_hash_slice");                                // copy the window; string keys survive
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the removed hash for the return value

    // -- start the rebuilt receiver from the entries before the window --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // rdi = borrowed source hash
    emitter.instruction("xor esi, esi");                                        // the kept head starts at the first entry
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // the kept head stops where the window starts
    emitter.instruction("mov ecx, 1");                                          // the head length is explicit, even when it is zero
    emitter.instruction("xor r8d, r8d");                                        // renumber the kept integer keys from zero
    emitter.instruction("call __rt_hash_slice");                                // copy the kept head
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the rebuilt hash

    // -- append the replacement values --
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // rdx = borrowed replacement array
    emitter.instruction("test rdx, rdx");                                       // was a replacement passed?
    emitter.instruction("je __rt_hash_splice_tail");                            // nothing to insert between the kept parts
    emitter.instruction("mov ecx, 4");                                          // the replacement is a packed array
    emit_append_x86_64(emitter);

    // -- append the entries after the window --
    emitter.label("__rt_hash_splice_tail");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // rdi = borrowed source hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // the kept tail starts where the window ends
    emitter.instruction("xor edx, edx");                                        // placeholder length, ignored by the open-ended slice
    emitter.instruction("xor ecx, ecx");                                        // take every remaining entry
    emitter.instruction("xor r8d, r8d");                                        // the merge renumbers integer keys, so none need keeping
    emitter.instruction("call __rt_hash_slice");                                // copy the kept tail
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the tail so it can be released after the merge
    emitter.instruction("mov rdx, rax");                                        // append the tail to the rebuilt hash
    emitter.instruction("mov ecx, 5");                                          // the tail is an associative hash
    emit_append_x86_64(emitter);
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the temporary tail
    emitter.instruction("call __rt_decref_hash");                               // release the tail; the rebuilt hash retains its values

    // -- return both owned hashes --
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // rax = removed hash
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // rdx = rebuilt hash
    emitter.instruction("mov rsp, rbp");                                        // release the spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the removed and rebuilt hashes
}

/// Merges the borrowed payload/tag pair in `rdx`/`rcx` onto the rebuilt hash in `[rbp - 48]`.
///
/// The merge returns a fresh hash that retains every entry, so the previous one is released.
fn emit_append_x86_64(emitter: &mut Emitter) {
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // rdi = rebuilt hash so far
    emitter.instruction("mov esi, 5");                                          // the rebuilt receiver is an associative hash
    emitter.instruction("call __rt_array_merge_boxed");                         // append the entries and continue the integer numbering
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // keep the merged hash while the old one is released
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // reload the superseded hash
    emitter.instruction("call __rt_decref_hash");                               // release it; the merged hash retains its values
    emitter.instruction("mov r10, QWORD PTR [rbp - 64]");                       // reload the merged hash
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // publish it as the rebuilt hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target copies three parts of the source and releases each temporary it merged.
    #[test]
    fn hash_splice_is_emitted_for_every_supported_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_hash_splice(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_hash_splice:"), "{name}");
            for (callee, count) in [
                ("__rt_hash_slice", 3), ("__rt_array_merge_boxed", 2), ("__rt_decref_hash", 3),
            ] {
                let calls = asm
                    .lines()
                    .map(str::trim_start)
                    .filter(|line| line.starts_with("bl ") || line.starts_with("call "))
                    .filter(|line| line.contains(callee))
                    .count();
                assert_eq!(calls, count, "{name}: {callee}");
            }
        }
    }
}
