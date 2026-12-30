//! Purpose:
//! Defines and emits the native frame shared by exception-contained C callbacks.
//!
//! Called from:
//! - Compiler callback firewalls and their callback-specific bodies.
//!
//! Key details:
//! - Four incoming C arguments survive setjmp and nested PHP execution.
//! - The complete exception prefix and GC-release suppression word are restored on exit.
//! - Consumer bodies select status semantics without knowing physical frame offsets.

use crate::{Arch, Emitter, FrameOffset, activation_records};
use crate::layout::TRY_HANDLER_SLOT_SIZE;

/// Typed geometry and state transitions for one protected callback frame.
pub struct ProtectedCallbackFrame;

impl ProtectedCallbackFrame {
    /// First retained callback-specific C argument.
    pub const ARG0: FrameOffset = FrameOffset::new(TRY_HANDLER_SLOT_SIZE);
    /// Second retained callback-specific C argument.
    pub const ARG1: FrameOffset = FrameOffset::new(TRY_HANDLER_SLOT_SIZE + 8);
    /// Third retained callback-specific C argument.
    pub const ARG2: FrameOffset = FrameOffset::new(TRY_HANDLER_SLOT_SIZE + 16);
    /// Fourth retained callback-specific C argument.
    pub const ARG3: FrameOffset = FrameOffset::new(TRY_HANDLER_SLOT_SIZE + 24);
    /// Saved GC-release suppression word.
    pub const GC_RELEASE_SUPPRESSION: FrameOffset = FrameOffset::new(TRY_HANDLER_SLOT_SIZE + 32);
    /// AArch64 linkage pair after the saved runtime words.
    pub const AARCH64_LINKAGE: FrameOffset = FrameOffset::new(TRY_HANDLER_SLOT_SIZE + 48);
    /// Complete AArch64 frame including linkage.
    pub const AARCH64_BYTES: usize = TRY_HANDLER_SLOT_SIZE + 64;
    /// SysV local frame below the separately pushed frame pointer.
    pub const X86_64_BYTES: usize = TRY_HANDLER_SLOT_SIZE + 48;

    /// Returns one retained incoming C argument slot.
    pub const fn argument(index: usize) -> FrameOffset {
        match index {
            0 => Self::ARG0,
            1 => Self::ARG1,
            2 => Self::ARG2,
            3 => Self::ARG3,
            _ => panic!("protected callbacks retain exactly four arguments"),
        }
    }

    /// Builds the protected frame, snapshots C arguments and publishes its handler record.
    pub fn emit_enter(emitter: &mut impl Emitter) {
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction(&format!("sub sp, sp, #{}", Self::AARCH64_BYTES)); // reserve the full PHP handler, callback inputs, GC state, and linkage
                emitter.instruction(&format!("stp x29, x30, [sp, #{}]", Self::AARCH64_LINKAGE.bytes())); // preserve the C caller across setjmp and nested PHP execution
                emitter.instruction(&format!("add x29, sp, #{}", Self::AARCH64_LINKAGE.bytes())); // establish a stable protected callback frame
                emitter.instruction(&format!("stp x0, x1, [sp, #{}]", Self::ARG0.bytes())); // retain the first two callback-specific C arguments
                emitter.instruction(&format!("stp x2, x3, [sp, #{}]", Self::ARG2.bytes())); // retain byte/output pointers and optional message length
                activation_records::emit_save_runtime_try_prefix(emitter, "x10");
                activation_records::emit_save_gc_release_suppression(
                    emitter, "x10", Self::GC_RELEASE_SUPPRESSION.bytes(),
                );
                emitter.instruction("mov x10, sp");                             // publish this stack record as the PHP exception boundary
                activation_records::emit_publish_try_handler(emitter, "x10");
            }
            Arch::X86_64 => {
                emitter.instruction("push rbp");                                // preserve linkage and align the protected C callback frame
                emitter.instruction("mov rbp, rsp");                            // establish a stable frame across setjmp and PHP calls
                emitter.instruction(&format!("sub rsp, {}", Self::X86_64_BYTES)); // reserve the complete handler, four inputs, and saved GC state
                for (offset, register) in [Self::ARG0, Self::ARG1, Self::ARG2, Self::ARG3]
                    .into_iter().zip(["rdi", "rsi", "rdx", "rcx"])
                {
                    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], {register}", offset.bytes())); // retain each incoming C argument before setjmp clobbers registers
                }
                activation_records::emit_save_runtime_try_prefix(emitter, "r10");
                activation_records::emit_save_gc_release_suppression(
                    emitter, "r10", Self::GC_RELEASE_SUPPRESSION.bytes(),
                );
                emitter.instruction("mov r10, rsp");                            // publish this stack record as the protected PHP handler
                activation_records::emit_publish_try_handler(emitter, "r10");
            }
        }
    }

    /// Places the embedded jump-buffer address in C argument zero.
    pub fn emit_jump_buffer_argument(emitter: &mut impl Emitter) {
        activation_records::TryRecord::Stack(crate::RecordOffset::new(0))
            .emit_jump_buffer_argument(emitter);
    }

    /// Loads one retained callback argument after setjmp or nested PHP calls.
    pub fn emit_load_argument(emitter: &mut impl Emitter, index: usize, destination: &str) {
        Self::emit_load_argument_below(emitter, index, destination, 0);
    }

    /// Loads a retained argument below an additional caller-selected stack reservation.
    pub fn emit_load_argument_below(
        emitter: &mut impl Emitter, index: usize, destination: &str, reserved: usize,
    ) {
        let offset = reserved + Self::argument(index).bytes();
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("ldr {destination}, [sp, #{offset}]")), // recover one callback argument retained by the protected boundary
            Arch::X86_64 => emitter.instruction(&format!("mov {destination}, QWORD PTR [rsp + {offset}]")), // recover one callback argument retained by the protected boundary
        }
    }

    /// Overwrites a consumed argument spill with a callback-local word.
    pub fn emit_store_argument(emitter: &mut impl Emitter, index: usize, source: &str) {
        let offset = Self::argument(index).bytes();
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("str {source}, [sp, #{offset}]")), // reuse a consumed callback argument slot
            Arch::X86_64 => emitter.instruction(&format!("mov QWORD PTR [rsp + {offset}], {source}")), // reuse a consumed callback argument slot
        }
    }

    /// Restores captured runtime state and releases the protected frame.
    pub fn emit_leave(emitter: &mut impl Emitter) {
        match emitter.arch() {
            Arch::AArch64 => {
                activation_records::emit_restore_runtime_try_prefix(emitter, "x10");
                activation_records::emit_restore_gc_release_suppression(
                    emitter, "x10", Self::GC_RELEASE_SUPPRESSION.bytes(),
                );
                emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", Self::AARCH64_LINKAGE.bytes())); // restore the original C caller after callback cleanup
                emitter.instruction(&format!("add sp, sp, #{}", Self::AARCH64_BYTES)); // release the complete exception boundary and callback spills
            }
            Arch::X86_64 => {
                activation_records::emit_restore_runtime_try_prefix(emitter, "r10");
                activation_records::emit_restore_gc_release_suppression(
                    emitter, "r10", Self::GC_RELEASE_SUPPRESSION.bytes(),
                );
                emitter.instruction("leave");                                   // discard the full handler and restore the C caller frame
            }
        }
    }
}

const _: () = assert!(ProtectedCallbackFrame::ARG0.bytes() == TRY_HANDLER_SLOT_SIZE);

#[cfg(test)]
mod tests {
    use super::*;

    /// Protected callback storage follows the complete handler without overlap.
    #[test]
    fn protected_callback_layout_is_contiguous_and_aligned() {
        assert_eq!(ProtectedCallbackFrame::ARG0.bytes(), 224);
        assert_eq!(ProtectedCallbackFrame::ARG3.bytes(), 248);
        assert_eq!(ProtectedCallbackFrame::GC_RELEASE_SUPPRESSION.bytes(), 256);
        assert_eq!(ProtectedCallbackFrame::AARCH64_BYTES, 288);
        assert_eq!(ProtectedCallbackFrame::X86_64_BYTES, 272);
    }
}
