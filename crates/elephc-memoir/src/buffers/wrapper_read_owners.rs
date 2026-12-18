//! Purpose:
//! Manages hidden descriptors and temporary bytes during wrapper reads.
//!
//! Called from:
//! - Native file_get_contents, readfile and fpassthru for registered user stream wrappers.
//!
//! Key details:
//! - Read failures close the descriptor while preserving the previous exception.
//! - The close call takes the descriptor while the result string stays guarded.
//! - A failed streaming read detaches the wrapper without calling stream_close.

use super::stream_tables;
use crate::{
    Arch, Emitter, RecordOffset, activation_records::{EXTENDED_BYTES, GUARD_BYTES},
    exception_state, frame_owners, gc_frame_slots, guarded_owners, owner_records,
    strings::owned_handoff,
};

/// Native frame spills and exceptional owner records for the wrapper read.
pub struct WrapperReadOwners {
    fd: usize,
    pointer: usize,
    length: usize,
}

/// Owns the current byte chunk and the descriptor when the drain opened it.
pub struct WrapperStreamOwners;

impl WrapperStreamOwners {
    const FD: usize = 0;
    const CHUNK: usize = 8;
    const OWNED_FD: usize = 24;
    const ACTIVATION: usize = 32;
    const DETACH_FD: &str = "__rt_wrapper_stream_detach_fd";
    const CONTEXT: owner_records::Context<'static> = owner_records::Context {
        head: exception_state::CALL_FRAME_CHAIN.symbol(),
        cleanup: "__rt_wrapper_stream_cleanup",
        visitor: "__rt_gc_wrapper_stream_chunk",
    };

    /// Accumulated byte count, stored beside the descriptor and current chunk.
    pub const COUNT: usize = 16;
    /// Space for both owners, the counter, the activation and the frame link.
    pub const FRAME_BYTES: usize = Self::ACTIVATION + EXTENDED_BYTES + 16;

    /// Publishes an empty chunk slot and takes the descriptor when the second ABI argument is set.
    pub fn emit_begin(emitter: &mut impl Emitter) {
        let borrowed = "__rt_wrapper_stream_publish";
        let result = emitter.int_result_reg();
        emitter.emit_store_to_sp(result, Self::FD);
        let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
        emitter.emit_store_zero_to_address(stack, Self::CHUNK);
        emitter.emit_store_zero_to_address(stack, Self::COUNT);
        emitter.emit_store_zero_to_address(stack, Self::OWNED_FD);
        emitter.emit_branch_if_zero_wide(emitter.int_arg_reg_name(1), borrowed);
        emitter.emit_store_to_sp(result, Self::OWNED_FD);
        emitter.label(borrowed);
        let address = emitter.tertiary_scratch_reg();
        emitter.emit_temporary_stack_address(address, Self::FD);
        owner_records::publish_stack(emitter, address, Self::ACTIVATION, Self::CONTEXT);
    }

    /// Borrows the descriptor in the stream operation's first native argument register.
    pub fn emit_load_fd(emitter: &mut impl Emitter) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), Self::FD);
    }

    /// Keeps the current chunk owned across the output call and retires it when the call returns.
    pub fn emit_consume_chunk<E: Emitter>(emitter: &mut E, write: impl FnOnce(&mut E)) {
        emitter.emit_store_to_sp(emitter.string_result_regs().0, Self::CHUNK);
        write(emitter);
        frame_owners::emit_take_stack(emitter, RecordOffset::new(Self::CHUNK));
        emitter.emit_call_label("__rt_decref_any");
    }

    /// Detaches the drain and transfers an owned descriptor to the regular close path.
    pub fn emit_finish(emitter: &mut impl Emitter) {
        let done = "__rt_wrapper_stream_close_done";
        let record = emitter.secondary_scratch_reg();
        emitter.emit_temporary_stack_address(record, Self::ACTIVATION);
        owner_records::unlink_record(emitter, Self::CONTEXT.head);
        frame_owners::emit_take_stack(emitter, RecordOffset::new(Self::OWNED_FD));
        emitter.emit_branch_if_int_result_zero(done);
        let argument = emitter.int_arg_reg_name(0);
        let result = emitter.int_result_reg();
        if argument != result {
            emitter.emit_reg_move(argument, result);
        }
        emitter.emit_call_label("__rt_user_wrapper_fclose");
        emitter.label(done);
    }

    /// Emits unwind cleanup and the collector visitor for the owned byte slot.
    pub fn emit_callbacks(emitter: &mut impl Emitter) {
        frame_owners::emit_addressed_unwind_cleanup(
            emitter,
            Self::CONTEXT.cleanup,
            &[(Self::CHUNK, "__rt_decref_any"), (Self::OWNED_FD, Self::DETACH_FD)],
        );
        gc_frame_slots::emit_native_frame_owners(emitter, Self::CONTEXT.visitor, &[Self::CHUNK]);

        let done = "__rt_wrapper_stream_detach_fd_done";
        emitter.label_global(Self::DETACH_FD);
        stream_tables::emit_take_wrapper_owner(emitter, done);
        emitter.emit_jump("__rt_decref_object");
        emitter.label(done);
        emitter.emit_return();
    }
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
