//! Purpose:
//! Emits the low-level Fiber context switch primitive.
//! Owns saving the current execution context and restoring the target Fiber or main-thread context.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::fibers`.
//!
//! Key details:
//! - Saved register sets and stack alignment must match each target ABI exactly or Fiber resumes corrupt execution state.
//!
//! ARM64 callee-saved state preserved across switches:
//!   * General-purpose: x19–x28 (10 registers)
//!   * Frame/link:      x29 (FP), x30 (LR)
//!   * Floating-point:  d8–d15 (lower 64 bits of v8–v15)
//! Total = 12 GPRs + 8 FPRs = 160 bytes, aligned to 16.
//!
//! Linux x86_64 SysV state preserved across switches:
//!   * General-purpose: rbx, rbp, r12–r15
//!   * Resume address:  normal call return address, left above the saved GPRs
//! Total = 6 GPRs + 1 return address = 56 bytes for a fresh stack frame.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use elephc_memoir::coroutine_storage;

/// Emits `__rt_fiber_switch`: a cooperative context switch between Fiber execution contexts.
///
/// # Input
/// - `x0`: target `Fiber*` — NULL switches back to the main thread, non-NULL switches to that fiber.
/// - Callee-saved registers and floating-point state of the *source* context are saved to the source's stack.
/// - Global `_fiber_current`, `_exc_handler_top`, `_exc_call_frame_top`, and
///   `_magic_set_guard_head` track the active execution context across switches.
/// - Deep-release GC suppression follows its coroutine. The collector reentry flag remains
///   global, so switching stacks cannot start another collector inside an active collection.
///
/// # Output
/// - Control does not return from this function normally. When the current context is later switched back to,
///   execution resumes immediately after the `ret` instruction with all state fully restored.
///
/// # Behavior
/// - When `x0` is NULL: the source's SP and runtime chain heads are saved to the main-thread
///   globals, then the main thread's saved context is restored.
/// - When `x0` is non-NULL: the source's state is persisted into the source `Fiber` object at offsets
///   including `FIBER_OWN_MAGIC_SET_GUARD_OFFSET`; the target fiber's saved state is loaded
///   and restored, adopting the target's stack.
///
/// # ABI Notes
/// - ARM64: saves x19–x28, x29, x30, d8–d15 (160 bytes, 16-aligned) to the source stack, then restores the
///   same register set from the target's stack before returning.
/// - x86_64: uses the matched helper `emit_x86_64` which saves/restores rbx, rbp, r12–r15 per the SysV ABI.
///
/// Called from `emit_fiber_switch` on ARM64 targets.
pub fn emit_fiber_switch(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: fiber_switch ---");
    emitter.label_global("__rt_fiber_switch");

    // -- PHP forbids cooperative context switches from inside a signal callback --
    abi::emit_load_symbol_to_reg(emitter, "x9", "__rt_pcntl_dispatching", 0);  // x9 = active signal-dispatch guard
    emitter.instruction("cbz x9, __rt_fiber_switch_signal_ok");                 // ordinary fiber switches proceed outside handlers
    abi::emit_symbol_address(emitter, "x0", "_fiber_msg_switch_signal");       // x0 = stable FiberError message
    emitter.instruction("mov x1, #49");                                         // x1 = message byte length
    emitter.instruction("bl __rt_fiber_throw_state_error");                     // reject the context switch through PHP's exception path
    emitter.label("__rt_fiber_switch_signal_ok");

    coroutine_storage::emit_switch_context(emitter);
}


/// Emits the x86_64 SysV ABI variant of `__rt_fiber_switch`.
///
/// Saves the source context's callee-saved registers (rbx, rbp, r12–r15) and resume address to its own stack,
/// persists SP and runtime chain heads into either the source Fiber object or the main-thread globals,
/// then restores the target context's state and returns into it.
///
/// # Differences from ARM64
/// - Saves 6 GPRs (48 bytes) + 1 resume address (8 bytes) = 56-byte frame, excluding the call-return address
///   that sits above the frame (handled by `ret`).
/// - Uses a `push`/`pop` sequence rather than a contiguous store; the return address is implicit in the `ret`.
/// - Entry trampoline address is stored at `X86_64_INITIAL_FRAME_RIP_OFFSET` (48) in the initial frame.
///
/// Called from `emit_fiber_switch` when `emitter.target.arch == Arch::X86_64`.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fiber_switch ---");
    emitter.label_global("__rt_fiber_switch");

    // -- PHP forbids cooperative context switches from inside a signal callback --
    abi::emit_load_symbol_to_reg(emitter, "r9", "__rt_pcntl_dispatching", 0);  // r9 = active signal-dispatch guard
    emitter.instruction("test r9, r9");                                         // is a PHP signal handler currently running?
    emitter.instruction("jz __rt_fiber_switch_signal_ok_x86");                  // ordinary fiber switches proceed outside handlers
    abi::emit_symbol_address(emitter, "rdi", "_fiber_msg_switch_signal");     // rdi = stable FiberError message
    emitter.instruction("mov esi, 49");                                         // rsi = message byte length
    emitter.instruction("sub rsp, 8");                                          // align the SysV stack before calling the throwing helper
    emitter.instruction("call __rt_fiber_throw_state_error");                   // reject the context switch through PHP's exception path
    emitter.instruction("add rsp, 8");                                          // restore the entry stack if the throwing helper unexpectedly returns
    emitter.label("__rt_fiber_switch_signal_ok_x86");

    coroutine_storage::emit_switch_context(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;
    use elephc_memoir::coroutine_storage::{FIBER_OWN_GC_RELEASE_SUPPRESSED_OFFSET, FIBER_OWN_MAGIC_SET_GUARD_OFFSET};

    /// Each switch preserves deep-release protection without moving the global collector lock.
    #[test]
    fn switches_gc_release_protection_on_every_supported_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            super::super::emit_fiber_construct(&mut emitter);
            emit_fiber_switch(&mut emitter);
            let asm = emitter.output();
            let offset = FIBER_OWN_GC_RELEASE_SUPPRESSED_OFFSET;
            assert_eq!(super::super::FIBER_OBJECT_SIZE, offset + 8);
            let (save, load) = if target.arch == Arch::AArch64 {
                assert!(asm.contains(&format!("str xzr, [x21, #{offset}]")), "{name}: fresh context");
                (format!("str x14, [x10, #{offset}]"), format!("ldr x14, [x0, #{offset}]"))
            } else {
                assert!(asm.contains(&format!("mov r11, {}", (super::super::FIBER_OBJECT_SIZE - 8) / 8)),
                    "{name}: initialize the entire native coroutine payload");
                (format!("mov QWORD PTR [r10 + {offset}], r11"), format!("mov r11, QWORD PTR [rdi + {offset}]"))
            };
            assert!(asm.contains(&save) && asm.contains(&load), "{name}: preserve coroutine-local protection");
            let save_main = asm.split_once("__rt_fiber_switch_save_main_sp:").unwrap().1
                .split_once("__rt_fiber_switch_load_target:").unwrap().0;
            let load_main = asm.split_once("__rt_fiber_switch_load_main:").unwrap().1
                .split_once("__rt_fiber_switch_restore:").unwrap().0;
            for body in [save_main, load_main] {
                assert!(body.contains("_gc_release_suppressed")
                    && body.contains("_fiber_main_saved_gc_release_suppressed"), "{name}: main context");
            }
            assert!(!asm.contains("_gc_collecting"), "{name}: collector reentry remains globally guarded");
        }
    }

    #[test]
    /// Verifies both architecture emitters save and restore coroutine magic-setter guard chains.
    fn switches_magic_set_guard_heads_on_both_emitters() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_fiber_switch(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("_magic_set_guard_head"), "{name}");
            assert!(asm.contains("_fiber_main_saved_magic_set_guard"), "{name}");
            assert!(
                asm.contains(&FIBER_OWN_MAGIC_SET_GUARD_OFFSET.to_string()),
                "{name}"
            );
        }
    }
}
