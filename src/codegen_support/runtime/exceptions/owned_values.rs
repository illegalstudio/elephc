//! Purpose:
//! Emits cleanup callbacks and normal-path removal for owned-value exception guards.
//!
//! Called from:
//! - The common exception runtime emitter and typed EIR ownership calls.
//!
//! Key details:
//! - Guards use the existing three-word activation prefix followed by one heap owner.
//! - Removing any active guard preserves newer guards, including reordered named arguments.
//! - Cleanup clears the transferred owner before invoking potentially reentrant destruction.
//! - Failed construction marks the object so its destructor stays suppressed after escape.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::try_handlers::EXCEPTION_GUARD_OWNER_OFFSET;

/// Emits target-aware removal and cleanup entries for stack-local ownership guards.
pub(super) fn emit(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::AArch64 { aarch64(emitter); } else { x86_64(emitter); }
    super::emit_protected(emitter, "__rt_exception_release_owned", release_body);
    super::emit_protected(emitter, "__rt_exception_release_callable", release_callable_body);
    super::emit_protected(
        emitter,
        "__rt_exception_release_unconstructed_object",
        release_unconstructed_object_body,
    );
    super::emit_protected(
        emitter,
        "__rt_exception_release_wrapper_fd",
        release_wrapper_fd_body,
    );
}

/// Unlinks an AArch64 guard from the activation chain and transfers exceptional owners to the GC.
fn aarch64(emitter: &mut Emitter) {
    emitter.label_global("__rt_exception_guard_owned");
    abi::emit_symbol_address(emitter, "x9", "_exc_call_frame_top");
    emitter.instruction("cmp x1, #0");                                          // zero insertion tokens start a new parameter-ordered group at the chain head
    emitter.instruction("csel x9, x9, x1, eq");                                 // otherwise append after the preceding parameter's guard
    emitter.instruction("ldr x10, [x9]");                                       // preserve the activation previously reached through this insertion link
    emitter.instruction("str x10, [x0]");                                       // connect the new record to its predecessor in unwind order
    emitter.instruction("str x0, [x0, #16]");                                   // pass this guard record as callback data during unwinding
    emitter.instruction("str x0, [x9]");                                        // publish the completed guard without disturbing newer parameters
    emitter.instruction("ret");                                                 // return the guard address as its normal-path removal token
    emitter.label_global("__rt_exception_unguard_owned");
    abi::emit_symbol_address(emitter, "x9", "_exc_call_frame_top");
    emitter.label("__rt_exception_unguard_owned_loop");
    emitter.instruction("ldr x10, [x9]");                                       // inspect the activation referenced by the current link
    emitter.instruction("cbz x10, __rt_exception_unguard_owned_done");          // stop defensively when this guard has already been removed
    emitter.instruction("cmp x10, x0");                                         // recognize the guard whose owner returns to normal EIR cleanup
    emitter.instruction("b.eq __rt_exception_unguard_owned_found");             // detach exactly this guard while preserving later registrations
    emitter.instruction("mov x9, x10");                                         // continue through the preceding-activation link
    emitter.instruction("b __rt_exception_unguard_owned_loop");                 // search older activations without touching their ownership
    emitter.label("__rt_exception_unguard_owned_found");
    emitter.instruction("ldr x10, [x0]");                                       // recover the guarded value's previous activation
    emitter.instruction("str x10, [x9]");                                       // connect the newer activation directly to its predecessor
    emitter.instruction(&format!("str xzr, [x0, #{EXCEPTION_GUARD_OWNER_OFFSET}]")); // clear exceptional ownership before ordinary EIR release
    emitter.label("__rt_exception_unguard_owned_done");
    emitter.instruction("ret");                                                 // leave value ownership unchanged on normal completion

}

/// Applies the identical guard-chain operations with SysV arguments and the native GC convention.
fn x86_64(emitter: &mut Emitter) {
    emitter.label_global("__rt_exception_guard_owned");
    abi::emit_symbol_address(emitter, "r10", "_exc_call_frame_top");
    emitter.instruction("test rsi, rsi");                                       // distinguish a new call group from insertion after an earlier parameter
    emitter.instruction("cmovnz r10, rsi");                                     // preserve parameter-order cleanup independently of source evaluation order
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // retain the activation previously referenced by the insertion link
    emitter.instruction("mov QWORD PTR [rdi], r11");                            // connect the new guard to its next cleanup activation
    emitter.instruction("mov QWORD PTR [rdi + 16], rdi");                       // provide this record as the callback's opaque data
    emitter.instruction("mov QWORD PTR [r10], rdi");                            // publish the completed guard in PHP parameter order
    emitter.instruction("mov rax, rdi");                                        // return the stack-local guard token through the C result register
    emitter.instruction("ret");                                                 // retain transferred exceptional ownership until unguarding or unwinding
    emitter.label_global("__rt_exception_unguard_owned");
    abi::emit_symbol_address(emitter, "r10", "_exc_call_frame_top");
    emitter.label("__rt_exception_unguard_owned_loop");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // inspect the next activation without changing the guard token
    emitter.instruction("test r11, r11");                                       // recognize the end of the activation chain
    emitter.instruction("jz __rt_exception_unguard_owned_done");                // permit an already-removed guard without touching unrelated records
    emitter.instruction("cmp r11, rdi");                                        // identify the exact guard consumed by normal EIR cleanup
    emitter.instruction("je __rt_exception_unguard_owned_found");               // preserve newer registrations when arguments were reordered
    emitter.instruction("mov r10, r11");                                        // select this activation's previous-record link
    emitter.instruction("jmp __rt_exception_unguard_owned_loop");               // continue searching older activations
    emitter.label("__rt_exception_unguard_owned_found");
    emitter.instruction("mov r11, QWORD PTR [rdi]");                            // recover the activation that preceded the removed guard
    emitter.instruction("mov QWORD PTR [r10], r11");                            // splice out this guard without consuming its PHP value
    emitter.instruction(&format!("mov QWORD PTR [rdi + {EXCEPTION_GUARD_OWNER_OFFSET}], 0")); // return ownership exclusively to normal argument cleanup
    emitter.label("__rt_exception_unguard_owned_done");
    emitter.instruction("ret");                                                 // complete guard removal without retaining or releasing a heap value

}

/// Closes a guarded synthetic user-wrapper descriptor during exception unwinding.
///
/// `file_get_contents()` opens a wrapper through `__rt_fopen` and normally closes it with
/// `__rt_user_wrapper_fclose`; a throwing `stream_read()`/`stream_eof()` would otherwise
/// abandon the handle slot. The guard stores the synthetic fd as its owner, and this
/// protected callback clears it before invoking `stream_close` so a nested throw cannot
/// close the same descriptor twice.
fn release_wrapper_fd_body(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("ldr x9, [sp, #{}]", crate::codegen_support::runtime::exceptions::PROTECTED_INPUT_OFFSET)); // recover the guard record passed as the C argument
        emitter.instruction(&format!("ldr x0, [x9, #{EXCEPTION_GUARD_OWNER_OFFSET}]")); // load the guarded synthetic descriptor
        emitter.instruction(&format!("str xzr, [x9, #{EXCEPTION_GUARD_OWNER_OFFSET}]")); // clear ownership before stream_close can throw
        emitter.instruction("cbz x0, __rt_exception_release_wrapper_fd_skip");   // an already-cleared guard has nothing to close
    } else {
        emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", crate::codegen_support::runtime::exceptions::PROTECTED_INPUT_OFFSET)); // recover the guard record passed as the C argument
        emitter.instruction(&format!("mov rax, QWORD PTR [r10 + {EXCEPTION_GUARD_OWNER_OFFSET}]")); // load the guarded synthetic descriptor
        emitter.instruction(&format!("mov QWORD PTR [r10 + {EXCEPTION_GUARD_OWNER_OFFSET}], 0")); // clear ownership before stream_close can throw
        emitter.instruction("test rax, rax");                                     // has the guard already been consumed?
        emitter.instruction("jz __rt_exception_release_wrapper_fd_skip");         // an already-cleared guard has nothing to close
        emitter.instruction("mov rdi, rax");                                      // pass the synthetic descriptor to the close helper
    }
    abi::emit_call_label(emitter, "__rt_user_wrapper_fclose");
    emitter.label("__rt_exception_release_wrapper_fd_skip");
}

/// Consumes the guard's owner while the shared protected callback restores handler and GC state.
fn release_body(emitter: &mut Emitter) {
    emit_release_body(emitter, "__rt_decref_any");
}

/// Releases callable descriptors and their captures through the dedicated ownership protocol.
fn release_callable_body(emitter: &mut Emitter) {
    emit_release_body(emitter, "__rt_callable_descriptor_release");
}

/// Suppresses `__destruct` before releasing a raw object whose constructor did not complete.
fn release_unconstructed_object_body(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("ldr x9, [sp, #{}]", crate::codegen_support::runtime::exceptions::PROTECTED_INPUT_OFFSET));                              // recover the cleanup record passed as the first C argument
        emitter.instruction(&format!("ldr x0, [x9, #{EXCEPTION_GUARD_OWNER_OFFSET}]")); // transfer the guarded raw object to the native GC convention
        emitter.instruction(&format!("str xzr, [x9, #{EXCEPTION_GUARD_OWNER_OFFSET}]")); // clear ownership before object cleanup can reenter PHP
        emitter.instruction("cbz x0, __rt_exception_release_unconstructed_object_drop"); // skip header access for an already-cleared guard
        emitter.instruction("ldr x10, [x0, #-8]");                              // load the persistent object kind and destructor state
        emitter.instruction("orr x10, x10, #0x4000");                           // suppress __destruct for this failed construction permanently
        emitter.instruction("str x10, [x0, #-8]");                              // preserve suppression if the constructor escaped another owner
        emitter.label("__rt_exception_release_unconstructed_object_drop");
    } else {
        emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", crate::codegen_support::runtime::exceptions::PROTECTED_INPUT_OFFSET));                  // recover the cleanup record passed as the first C argument
        emitter.instruction(&format!("mov rax, QWORD PTR [r10 + {EXCEPTION_GUARD_OWNER_OFFSET}]")); // transfer the guarded raw object to the native GC convention
        emitter.instruction(&format!("mov QWORD PTR [r10 + {EXCEPTION_GUARD_OWNER_OFFSET}], 0")); // clear ownership before object cleanup can reenter PHP
        emitter.instruction("test rax, rax");                                   // avoid reading a header from an already-cleared guard
        emitter.instruction("jz __rt_exception_release_unconstructed_object_drop"); // null owners need only the ordinary no-op release
        emitter.instruction("or QWORD PTR [rax - 8], 0x4000");                  // persist failed-construction destructor suppression across escape and GC
        emitter.label("__rt_exception_release_unconstructed_object_drop");
    }
    abi::emit_call_label(emitter, "__rt_decref_any");
}

/// Clears transferred guard ownership before calling its type-specific native release helper.
fn emit_release_body(emitter: &mut Emitter, symbol: &str) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("ldr x9, [sp, #{}]", crate::codegen_support::runtime::exceptions::PROTECTED_INPUT_OFFSET));                              // recover the cleanup record passed as the first C argument
        emitter.instruction(&format!("ldr x0, [x9, #{EXCEPTION_GUARD_OWNER_OFFSET}]")); // transfer the guarded owner to the native GC convention
        emitter.instruction(&format!("str xzr, [x9, #{EXCEPTION_GUARD_OWNER_OFFSET}]")); // clear ownership before a destructor reenters PHP
    } else {
        emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", crate::codegen_support::runtime::exceptions::PROTECTED_INPUT_OFFSET));                  // recover the callback's guard-record argument
        emitter.instruction(&format!("mov rax, QWORD PTR [r10 + {EXCEPTION_GUARD_OWNER_OFFSET}]")); // pass the owned heap value through the native GC convention
        emitter.instruction(&format!("mov QWORD PTR [r10 + {EXCEPTION_GUARD_OWNER_OFFSET}], 0")); // prevent duplicate release during nested exception propagation
    }
    abi::emit_call_label(emitter, symbol);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target marks failed construction before releasing the guard's raw object owner.
    #[test]
    fn unconstructed_object_cleanup_suppresses_destructor_on_all_targets() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            let arch = emitter.target.arch;
            emit(&mut emitter);
            let assembly = emitter.output();
            let cleanup = assembly
                .split_once("__rt_exception_release_unconstructed_object:")
                .unwrap()
                .1;
            let mark = if arch == Arch::AArch64 {
                "orr x10, x10, #0x4000"
            } else {
                "or QWORD PTR [rax - 8], 0x4000"
            };

            assert!(cleanup.find(mark).unwrap() < cleanup.find("__rt_decref_any").unwrap(), "{name}");
            assert_eq!(cleanup.matches("__rt_decref_any").count(), 1, "{name}");
        }
    }

    /// The wrapper-descriptor cleanup callback closes exactly the guarded synthetic fd.
    #[test]
    fn wrapper_fd_cleanup_is_emitted_once_per_target() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit(&mut emitter);
            let assembly = emitter.output();
            assert_eq!(
                assembly.matches("__rt_exception_release_wrapper_fd_skip:").count(),
                1,
                "{name}"
            );
            assert_eq!(assembly.matches("__rt_user_wrapper_fclose").count(), 1, "{name}");
        }
    }

    /// The wrapper-fd callback reads its guard record from the protected-call input slot, not a
    /// literal offset: a stale literal read the wrong stack word and closed a garbage descriptor.
    #[test]
    fn wrapper_fd_cleanup_reads_the_protected_input_slot() {
        let offset = crate::codegen_support::runtime::exceptions::PROTECTED_INPUT_OFFSET;
        let mut emitter = Emitter::new(Target::parse("macos-aarch64").unwrap());
        emit(&mut emitter);
        let assembly = emitter.output();
        assert!(assembly.contains(&format!("ldr x9, [sp, #{offset}]")));
        let mut emitter = Emitter::new(Target::parse("linux-x86_64").unwrap());
        emit(&mut emitter);
        let assembly = emitter.output();
        assert!(assembly.contains(&format!("mov r10, QWORD PTR [rsp + {offset}]")));
    }
}
