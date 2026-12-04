//! Purpose:
//! Manages the hidden descriptor and output bytes of a complete wrapper read.
//!
//! Called from:
//! - Native file_get_contents for a registered user stream wrapper.
//!
//! Key details:
//! - Read failures close the descriptor while preserving the previous exception.
//! - The close call takes the descriptor while the result string stays guarded.

use crate::{Arch, Emitter, activation_records::GUARD_BYTES, guarded_owners, strings::owned_handoff};

/// Native frame spills and exceptional owner records for the wrapper read.
pub struct WrapperReadOwners {
    fd: usize,
    pointer: usize,
    length: usize,
}

impl WrapperReadOwners {
    /// Full native frame with both compact owner records.
    pub const FRAME_BYTES: usize = 128;
    const FD_ARM: usize = 48;
    const FD_X86: usize = Self::FRAME_BYTES - 16;
    const STRING_ARM: usize = Self::FD_ARM + GUARD_BYTES;
    const STRING_X86: usize = Self::FD_X86 - GUARD_BYTES;

    /// Chooses the local spills relative to the runtime stack base.
    pub fn new(arch: Arch) -> Self {
        match arch {
            Arch::AArch64 => Self { fd: 16, pointer: 24, length: 32 },
            Arch::X86_64 => Self {
                fd: Self::FD_X86 - 24,
                pointer: Self::FD_X86 - 32,
                length: Self::FD_X86 - 40,
            },
        }
    }

    /// Adopts the successfully opened descriptor for exceptional close.
    pub fn emit_publish_fd(&self, emitter: &mut impl Emitter) {
        emitter.emit_store_to_sp(emitter.int_result_reg(), self.fd);
        guarded_owners::emit_publish_frame_owner_with(
            emitter, "x0", Self::FD_ARM, Self::FD_X86, "__rt_exception_release_wrapper_fd",
        );
    }

    /// Borrows the descriptor in the stream operation's first native argument register.
    pub fn emit_load_fd(&self, emitter: &mut impl Emitter) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), self.fd);
    }

    /// Guards the persisted output until the consuming close returns normally.
    pub fn emit_close_and_take(&self, emitter: &mut impl Emitter, adopted: &str) {
        let (pointer, length) = emitter.string_result_regs();
        owned_handoff::emit_persist_owned_string_result(emitter, adopted);
        emitter.emit_store_to_sp(pointer, self.pointer);
        emitter.emit_store_to_sp(length, self.length);
        guarded_owners::emit_publish_frame_owner(emitter, pointer, Self::STRING_ARM, Self::STRING_X86);
        guarded_owners::emit_detach_in_frame(emitter, Self::FD_ARM, Self::FD_X86);
        self.emit_load_fd(emitter);
        emitter.emit_call_label("__rt_user_wrapper_fclose");
        guarded_owners::emit_detach_in_frame(emitter, Self::STRING_ARM, Self::STRING_X86);
        emitter.emit_load_temporary_stack_slot(pointer, self.pointer);
        emitter.emit_load_temporary_stack_slot(length, self.length);
    }
}
