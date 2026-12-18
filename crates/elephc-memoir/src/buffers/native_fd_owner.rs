//! Purpose:
//! Keeps an open Unix descriptor owned across native calls into PHP.
//!
//! Called from:
//! - Native streaming helpers that open their own descriptor before invoking PHP.
//!
//! Key details:
//! - The descriptor is a native integer, including zero, and contributes no GC roots.
//! - Ordinary return unlinks the record before close. Unwinding closes the removed record's descriptor.

use crate::{
    Arch, Emitter, activation_records::EXTENDED_BYTES, exception_state, owner_records,
    buffers::fd_tables::{self, FdTable},
};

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
        Self::emit_adopt_at(emitter, 0);
    }

    /// Publishes a descriptor in a caller-selected stack slot.
    pub fn emit_adopt_at(emitter: &mut impl Emitter, slot: usize) {
        emit_adopt_with_cleanup(emitter, slot, Self::CLEANUP);
    }

    /// Borrows the descriptor in the first native syscall or C argument register.
    pub fn emit_load_fd(emitter: &mut impl Emitter) {
        Self::emit_load_fd_at(emitter, 0);
    }

    /// Borrows a descriptor from a caller-selected stack slot.
    pub fn emit_load_fd_at(emitter: &mut impl Emitter, slot: usize) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), slot + Self::FD);
    }

    /// Removes the normal-path cleanup obligation and closes the descriptor.
    pub fn emit_close(emitter: &mut impl Emitter) {
        Self::emit_close_at(emitter, 0);
    }

    /// Detaches and retires a descriptor in a caller-selected stack slot.
    pub fn emit_close_at(emitter: &mut impl Emitter, slot: usize) {
        emit_unlink(emitter, slot);
        Self::emit_load_fd_at(emitter, slot);
        emit_native_close(emitter);
    }

    /// Detaches a descriptor that the caller will immediately adopt.
    pub fn emit_transfer_at(emitter: &mut impl Emitter, slot: usize) {
        emit_unlink(emitter, slot);
        emitter.emit_load_temporary_stack_slot(emitter.int_result_reg(), slot + Self::FD);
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

/// A native descriptor whose fd table may also own an Elephc TLS session.
pub struct NativeTlsFdOwner;

impl NativeTlsFdOwner {
    const CLEANUP: &str = "__rt_native_tls_fd_owner_cleanup";
    const CLOSE: &str = "__rt_native_tls_fd_close";

    /// Stack bytes occupied by the descriptor and unwind activation.
    pub const BYTES: usize = NativeFdOwner::BYTES;

    /// Publishes a descriptor and its optional TLS session after FTP open succeeds.
    pub fn emit_adopt(emitter: &mut impl Emitter) {
        Self::emit_adopt_at(emitter, 0);
    }

    /// Publishes a descriptor in a caller-selected stack slot.
    pub fn emit_adopt_at(emitter: &mut impl Emitter, slot: usize) {
        emit_adopt_with_cleanup(emitter, slot, Self::CLEANUP);
    }

    /// Borrows the data descriptor for the stream read.
    pub fn emit_load_fd(emitter: &mut impl Emitter) {
        Self::emit_load_fd_at(emitter, 0);
    }

    /// Borrows a descriptor from a caller-selected stack slot.
    pub fn emit_load_fd_at(emitter: &mut impl Emitter, slot: usize) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), slot);
    }

    /// Detaches and retires the TLS session and native descriptor.
    pub fn emit_close(emitter: &mut impl Emitter) {
        Self::emit_close_at(emitter, 0);
    }

    /// Detaches and retires a descriptor in a caller-selected stack slot.
    pub fn emit_close_at(emitter: &mut impl Emitter, slot: usize) {
        emit_unlink(emitter, slot);
        Self::emit_load_fd_at(emitter, slot);
        emitter.emit_call_label(Self::CLOSE);
    }

    /// Detaches a descriptor that the caller will immediately adopt.
    pub fn emit_transfer_at(emitter: &mut impl Emitter, slot: usize) {
        emit_unlink(emitter, slot);
        emitter.emit_load_temporary_stack_slot(emitter.int_result_reg(), slot);
    }

    /// Emits unwind cleanup and the shared native retirement helper.
    pub fn emit_cleanup(emitter: &mut impl Emitter) {
        let fd = emitter.int_arg_reg_name(0);
        emitter.label_global(Self::CLEANUP);
        emitter.emit_frame_prologue(16);
        emitter.emit_load_from_address(fd, fd, 0);
        emitter.emit_call_label(Self::CLOSE);
        emitter.emit_frame_restore(16);
        emitter.emit_return();

        emitter.label_global(Self::CLOSE);
        emitter.emit_frame_prologue(32);
        emitter.emit_store_to_sp(fd, 0);
        match emitter.arch() {
            Arch::AArch64 => {
                fd_tables::emit_take_fd_word(emitter, FdTable::TlsSessions, "x0", "x11", "x9", "x10");
                emitter.instruction("cbz x11, __rt_native_tls_fd_close_plain"); // skip TLS retirement for a plain FTP data descriptor
                emitter.emit_reg_move("x0", "x11");
                emitter.emit_symbol_address("x9", "_elephc_tls_close_fn");
                emitter.emit_load_from_address("x9", "x9", 0);
                emitter.instruction("blr x9");                                  // release the detached TLS session before closing its descriptor
            }
            Arch::X86_64 => {
                fd_tables::emit_take_fd_word(emitter, FdTable::TlsSessions, "rdi", "r11", "r9", "r10");
                emitter.instruction("test r11, r11");                           // check whether the detached TLS session exists
                emitter.instruction("jz __rt_native_tls_fd_close_plain");       // skip the bridge call for a plain data descriptor
                emitter.emit_reg_move("rdi", "r11");
                emitter.emit_symbol_address("r9", "_elephc_tls_close_fn");
                emitter.emit_load_from_address("r9", "r9", 0);
                emitter.instruction("call r9");                                 // release the detached TLS session before closing its descriptor
            }
        }
        emitter.label("__rt_native_tls_fd_close_plain");
        emitter.emit_load_temporary_stack_slot(fd, 0);
        emit_native_close(emitter);
        emitter.emit_frame_restore(32);
        emitter.emit_return();
    }
}

/// Stores a successful descriptor and links its selected unwind cleanup.
fn emit_adopt_with_cleanup(emitter: &mut impl Emitter, slot: usize, cleanup: &str) {
    emitter.emit_store_to_sp(emitter.int_result_reg(), slot);
    let address = emitter.tertiary_scratch_reg();
    emitter.emit_temporary_stack_address(address, slot);
    owner_records::publish_cleanup_stack(
        emitter, address, slot + NativeFdOwner::ACTIVATION, NativeFdOwner::HEAD, cleanup,
    );
}

/// Detaches the activation that owns the descriptor at the stack base.
fn emit_unlink(emitter: &mut impl Emitter, slot: usize) {
    let record = emitter.secondary_scratch_reg();
    emitter.emit_temporary_stack_address(record, slot + NativeFdOwner::ACTIVATION);
    owner_records::unlink_record(emitter, NativeFdOwner::HEAD);
}

/// Closes a Unix descriptor in the target's first native argument register.
fn emit_native_close(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emitter.syscall(6),
        Arch::X86_64 => emitter.bl_c("close"),
    }
}
