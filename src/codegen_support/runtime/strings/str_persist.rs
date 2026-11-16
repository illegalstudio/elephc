//! Purpose:
//! Preserves compiler imports and tests for Memoir string storage.
//!
//! Called from:
//! - Compiler memory emission and its integration tests.
//!
//! Key details:
//! - Runs only in the compiler and preserves the generated target assembly.

pub use elephc_memoir::strings::str_persist::*;

#[cfg(test)]
use crate::codegen_support::{emit::Emitter};

#[cfg(test)]
use crate::codegen_support::sentinels::CONCAT_TEMP_HEAP_KIND;

#[cfg(test)]
mod tests {
    use crate::codegen_support::platform::{Arch, Platform, Target};

    use super::*;

    /// The quadratic concat-assignment copy loop keeps stable instruction-cache alignment.
    #[test]
    fn persist_copy_loop_is_cache_line_aligned_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_str_persist(&mut emitter, false);
            assert!(
                emitter.output().contains(".p2align 6\n__rt_str_persist_copy:"),
                "{name}"
            );
        }
    }

    /// Every target emits the non-copying claim helper next to persist: it requires an exact
    /// transient block base, retags that block as an owned string, and never allocates.
    #[test]
    fn str_claim_retags_only_transient_blocks_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_str_persist(&mut emitter, false);
            let asm = emitter.output();
            let start = asm.find("__rt_str_claim:\n").unwrap_or_else(|| panic!("{name}: no claim helper"));
            let end = asm[start..].find("__rt_str_persist:\n").map(|end| start + end).unwrap_or(asm.len());
            let claim = &asm[start..end];
            assert!(claim.contains("__rt_str_transient_base"), "{name}: {claim}");
            assert!(!claim.contains("__rt_heap_alloc"), "{name}: {claim}");
            if target.arch == Arch::X86_64 {
                assert!(claim.contains("mov QWORD PTR [rax - 8], r10"), "{name}: {claim}");
            } else {
                assert!(claim.contains("str x9, [x1, #-8]"), "{name}: {claim}");
            }
        }
    }

    /// Exact bases come from the bitmap without a heap walk, with live and complete headers.
    #[test]
    fn transient_base_probe_rejects_interior_pointers_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_str_persist(&mut emitter, false);
            let asm = emitter.output();
            let start = asm.find("__rt_str_transient_base:\n")
                .unwrap_or_else(|| panic!("{name}: no exact transient-base probe"));
            let end = asm[start..].find("__rt_str_claim:\n")
                .map(|end| start + end)
                .unwrap_or(asm.len());
            let probe = &asm[start..end];
            assert!(probe.contains("_heap_buf"), "{name}: {probe}");
            assert!(probe.contains("_heap_off"), "{name}: {probe}");
            assert!(probe.contains("_heap_live_bases"), "{name}: {probe}");
            assert!(!probe.contains("transient_base_scan"), "{name}: {probe}");
            if target.arch == Arch::X86_64 {
                assert!(probe.contains("test BYTE PTR [r10 + r9], r11b"), "{name}: {probe}");
                assert!(probe.contains("cmp DWORD PTR [rax - 12], 0"), "{name}: {probe}");
                assert!(probe.contains(&format!(
                    "mov r11, 0x{:x}",
                    crate::codegen_support::sentinels::x86_64_heap_kind_word(CONCAT_TEMP_HEAP_KIND)
                )), "{name}: {probe}");
            } else {
                assert!(probe.contains("tst w14, w13"), "{name}: {probe}");
                assert!(probe.contains("ldr w14, [x0, #-12]"), "{name}: {probe}");
                assert!(probe.contains(&format!("cmp x11, #{}", CONCAT_TEMP_HEAP_KIND)), "{name}: {probe}");
            }
        }
    }

    /// Every target emits the memzero helper with the owned-kind and unique-refcount guards.
    #[test]
    fn str_zero_wipes_only_uniquely_owned_payloads_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_str_zero(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_str_zero:\n"), "{name}: {asm}");
            if target.arch == Arch::X86_64 {
                assert!(asm.contains("call __rt_heap_kind"), "{name}: {asm}");
                assert!(asm.contains("cmp DWORD PTR [rax - 12], 1"), "{name}: {asm}");
                assert!(asm.contains("mov BYTE PTR [rax + rcx], 0"), "{name}: {asm}");
            } else {
                assert!(asm.contains("bl __rt_heap_kind"), "{name}: {asm}");
                assert!(asm.contains("cmp w9, #1"), "{name}: {asm}");
                assert!(asm.contains("strb wzr, [x1, x10]"), "{name}: {asm}");
            }
        }
    }

    /// Verifies emit str persist linux x86_64 uses heap helper.
    #[test]
    fn test_emit_str_persist_linux_x86_64_uses_heap_helper() {
        let mut emitter = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
        emit_str_persist(&mut emitter, false);
        let asm = emitter.output();

        assert!(asm.contains("__rt_str_persist:\n"));
        assert!(asm.contains("call __rt_heap_alloc\n"));
        assert!(asm.contains("mov QWORD PTR [rax - 8], r10\n"));
    }
}

/// Emits `__rt_str_zero`, which wipes a uniquely owned PHP string payload in place.
///
/// `sodium_memzero()` resets the caller variable to null, but php-src first overwrites the
/// string bytes when the payload is uniquely owned. The helper accepts the pointer/length pair
/// in the target's string result registers, verifies the managed owned-string heap kind and a
/// refcount of one, then writes volatile zero bytes over the payload. Shared, static, transient
/// and null strings are left untouched, exactly like `zend_string` separation.
pub fn emit_str_zero(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_str_zero_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: str_zero ---");
    emitter.label_global("__rt_str_zero");
    emitter.instruction("cbz x2, __rt_str_zero_done");                          // an empty payload has no secret bytes to wipe
    emitter.instruction("cbz x1, __rt_str_zero_done");                          // a zero pointer has no storage; the heap-kind check rejects the null sentinel
    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // preserve linkage and reserve the pointer/length spill slots
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("str x1, [sp, #16]");                                   // retain the payload pointer across heap classification
    emitter.instruction("str x2, [sp, #24]");                                   // retain the exact byte length
    emitter.instruction("mov x0, x1");                                          // classify the candidate as a managed heap payload
    emitter.instruction("bl __rt_heap_kind");                                   // load the uniform heap kind
    emitter.instruction("cmp x0, #1");                                          // heap kind 1 is an owned elephc string
    emitter.instruction("b.ne __rt_str_zero_restore");                          // static, transient and foreign strings are not wiped
    emitter.instruction("ldr x1, [sp, #16]");                                   // recover the owned payload pointer
    emitter.instruction("ldr w9, [x1, #-12]");                                  // read the payload's live refcount
    emitter.instruction("cmp w9, #1");                                          // only a uniquely owned string may be overwritten
    emitter.instruction("b.ne __rt_str_zero_restore");                          // shared aliases keep their bytes
    emitter.instruction("ldr x2, [sp, #24]");                                   // recover the exact byte length
    emitter.instruction("mov x10, #0");                                         // start the wipe at byte zero
    emitter.label("__rt_str_zero_loop");
    emitter.instruction("strb wzr, [x1, x10]");                                 // overwrite one secret byte with zero
    emitter.instruction("add x10, x10, #1");                                    // advance to the next payload byte
    emitter.instruction("cmp x10, x2");                                         // have all bytes been overwritten?
    emitter.instruction("b.lo __rt_str_zero_loop");                             // continue until the length is exhausted
    emitter.label("__rt_str_zero_restore");
    emitter.instruction("ldp x29, x30, [sp], #32");                             // restore the caller frame and linkage
    emitter.label("__rt_str_zero_done");
    emitter.instruction("ret");                                                 // return to the prelude helper
}

/// Emits the x86_64 Linux variant of `__rt_str_zero`.
fn emit_str_zero_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: str_zero ---");
    emitter.label_global("__rt_str_zero");
    emitter.instruction("test rdx, rdx");                                       // an empty payload has no secret bytes to wipe
    emitter.instruction("jz __rt_str_zero_done_x86");                           // skip the null and empty fast paths
    emitter.instruction("test rax, rax");                                       // a zero pointer has no storage; the heap-kind check rejects the null sentinel
    emitter.instruction("jz __rt_str_zero_done_x86");                           // skip the zero pointer
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve the pointer/length spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // retain the payload pointer across heap classification
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // retain the exact byte length
    emitter.instruction("mov rdi, rax");                                        // classify the candidate as a managed heap payload
    emitter.instruction("call __rt_heap_kind");                                 // load the uniform heap kind
    emitter.instruction("cmp rax, 1");                                          // heap kind 1 is an owned elephc string
    emitter.instruction("jne __rt_str_zero_restore_x86");                       // static, transient and foreign strings are not wiped
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // recover the owned payload pointer
    emitter.instruction("cmp DWORD PTR [rax - 12], 1");                         // only a uniquely owned string may be overwritten
    emitter.instruction("jne __rt_str_zero_restore_x86");                       // shared aliases keep their bytes
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // recover the exact byte length
    emitter.instruction("xor ecx, ecx");                                        // start the wipe at byte zero
    emitter.label("__rt_str_zero_loop_x86");
    emitter.instruction("mov BYTE PTR [rax + rcx], 0");                         // overwrite one secret byte with zero
    emitter.instruction("inc rcx");                                             // advance to the next payload byte
    emitter.instruction("cmp rcx, rdx");                                        // have all bytes been overwritten?
    emitter.instruction("jb __rt_str_zero_loop_x86");                           // continue until the length is exhausted
    emitter.label("__rt_str_zero_restore_x86");
    emitter.instruction("add rsp, 32");                                         // release the pointer/length spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.label("__rt_str_zero_done_x86");
    emitter.instruction("ret");                                                 // return to the prelude helper
}
