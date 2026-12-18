//! Purpose:
//! Keeps an open Unix descriptor owned across native calls into PHP.
//!
//! Called from:
//! - Native streaming helpers that open their own descriptor before invoking PHP.
//!
//! Key details:
//! - The descriptor is a native integer, including zero, and contributes no GC roots.
//! - Ordinary return unlinks the record before close. Unwinding closes the removed record's descriptor.

use crate::{Arch, Emitter, activation_records::EXTENDED_BYTES, exception_state, owner_records};

/// A stack-local descriptor and its unwind activation.
pub struct NativeFdOwner;

impl NativeFdOwner {
    const FD: usize = 0;
    const ACTIVATION: usize = 16;
    const CLEANUP: &str = "__rt_native_fd_owner_cleanup";
    const HEAD: &str = exception_state::CALL_FRAME_CHAIN.symbol();

    /// Stack bytes occupied by the owner at the base of its caller's frame.
    pub const BYTES: usize = Self::ACTIVATION + EXTENDED_BYTES;

    /// Publishes a descriptor after open has reported success.
    pub fn emit_adopt(emitter: &mut impl Emitter) {
        emitter.emit_store_to_sp(emitter.int_result_reg(), Self::FD);
        let address = emitter.tertiary_scratch_reg();
        emitter.emit_temporary_stack_address(address, Self::FD);
        owner_records::publish_cleanup_stack(
            emitter, address, Self::ACTIVATION, Self::HEAD, Self::CLEANUP,
        );
    }

    /// Borrows the descriptor in the first native syscall or C argument register.
    pub fn emit_load_fd(emitter: &mut impl Emitter) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), Self::FD);
    }

    /// Removes the normal-path cleanup obligation and closes the descriptor.
    pub fn emit_close(emitter: &mut impl Emitter) {
        let record = emitter.secondary_scratch_reg();
        emitter.emit_temporary_stack_address(record, Self::ACTIVATION);
        owner_records::unlink_record(emitter, Self::HEAD);
        Self::emit_load_fd(emitter);
        emit_native_close(emitter);
    }

    /// Closes the descriptor of an activation already detached by the unwinder.
    pub fn emit_cleanup(emitter: &mut impl Emitter) {
        let arg = emitter.int_arg_reg_name(0);
        emitter.label_global(Self::CLEANUP);
        emitter.emit_frame_prologue(16);
        emitter.emit_load_from_address(arg, arg, 0);
        emit_native_close(emitter);
        emitter.emit_frame_restore(16);
        emitter.emit_return();
    }
}

/// Closes a Unix descriptor in the target's first native argument register.
fn emit_native_close(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emitter.syscall(6),
        Arch::X86_64 => emitter.bl_c("close"),
    }
}
