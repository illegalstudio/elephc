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

/// Retires a native descriptor transferred by a stream without an activation record.
/// The descriptor is already in the target C argument register.
pub fn emit_close_transferred_fd(emitter: &mut impl Emitter) {
    emitter.bl_c("close");
}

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

/// A libc handle that owns a descriptor through a `FILE*` or `DIR*`.
pub struct NativeHandleOwner {
    slot: crate::RecordOffset,
    kind: NativeHandleKind,
}

/// Selects the libc function that retires a native handle.
#[derive(Clone, Copy)]
pub enum NativeHandleKind {
    /// A process pipe returned by `popen`.
    PopenFile,
    /// A directory stream returned by `opendir`.
    DirectoryStream,
}

impl NativeHandleKind {
    /// Returns the unwind cleanup label and libc release function.
    fn cleanup(self) -> (&'static str, &'static str) {
        match self {
            Self::PopenFile => ("__rt_native_popen_owner_cleanup", "pclose"),
            Self::DirectoryStream => ("__rt_native_dir_owner_cleanup", "closedir"),
        }
    }
}

impl NativeHandleOwner {
    /// Stack bytes occupied by the pointer and unwind activation.
    pub const BYTES: usize = NativeFdOwner::BYTES;

    /// Links the handle and binds all exit paths to one slot and close operation.
    #[must_use]
    pub fn emit_adopt_at(emitter: &mut impl Emitter, slot: crate::RecordOffset, kind: NativeHandleKind) -> Self {
        emit_adopt_with_cleanup(emitter, slot.bytes(), kind.cleanup().0);
        Self { slot, kind }
    }

    /// Borrows the guarded handle for descriptor discovery without a second spill slot.
    pub fn emit_descriptor(&self, emitter: &mut impl Emitter) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), self.slot.bytes());
        emitter.bl_c(match self.kind {
            NativeHandleKind::PopenFile => "fileno",
            NativeHandleKind::DirectoryStream => "dirfd",
        });
    }

    /// Releases the unpublished handle on the descriptor discovery failure path.
    pub fn emit_close_at(&self, emitter: &mut impl Emitter) {
        emit_unlink(emitter, self.slot.bytes());
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), self.slot.bytes());
        emitter.bl_c(self.kind.cleanup().1);
    }

    /// Transfers the same handle to its descriptor table on the success path.
    pub fn emit_transfer_at(&self, emitter: &mut impl Emitter) {
        let (table, fd, source, address) = match (self.kind, emitter.arch()) {
            (NativeHandleKind::PopenFile, Arch::AArch64) => (FdTable::PopenFiles, "x9", "x11", "x10"),
            (NativeHandleKind::PopenFile, Arch::X86_64) => (FdTable::PopenFiles, "r9", "r11", "r10"),
            (NativeHandleKind::DirectoryStream, Arch::AArch64) => (FdTable::DirHandles, "x0", "x10", "x9"),
            (NativeHandleKind::DirectoryStream, Arch::X86_64) => (FdTable::DirHandles, "rax", "r9", "r10"),
        };
        emitter.emit_load_temporary_stack_slot(source, self.slot.bytes());
        fd_tables::emit_publish_fd_word(emitter, table, fd, source, address);
        emit_unlink(emitter, self.slot.bytes());
    }

    /// Emits unwind cleanup for this handle after both ordinary paths.
    pub fn emit_cleanup(self, emitter: &mut impl Emitter) {
        let (label, release) = self.kind.cleanup();
        let arg = emitter.int_arg_reg_name(0);
        emitter.label_global(label);
        emitter.emit_frame_prologue(16);
        emitter.emit_load_from_address(arg, arg, 0);
        emitter.bl_c(release);
        emitter.emit_frame_restore(16);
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
