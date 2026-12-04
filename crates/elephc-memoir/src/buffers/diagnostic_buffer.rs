//! Purpose:
//! Owns diagnostic fragments accumulated in a libc-allocated byte buffer.
//!
//! Called from:
//! - The compiler's warning dispatcher and request reset.
//!
//! Key details:
//! - The caller supplies its preserved input registers and working stack slots.
//! - Completed fragments leave the global pair before invoking reentrant handlers.
//! - This buffer is always freed with libc rather than the PHP heap allocator.

use crate::{abi, Arch, Emitter, RecordOffset, ValueTag, exception_state, frame_owners, gc_frame_slots, owner_records};

const PENDING_PTR: &str = "_rt_diag_pending_ptr";
const PENDING_LEN: &str = "_rt_diag_pending_len";

/// Stack slots used to append one fragment and park the resulting owner.
pub struct FragmentFrame {
    /// Incoming fragment pointer.
    pub input_ptr: usize,
    /// Incoming byte count.
    pub input_len: usize,
    /// Destination owner after successful allocation.
    pub buffer: usize,
    /// Updated buffer byte count.
    pub length: usize,
    /// Previous prefix byte count.
    pub prefix: usize,
}

/// Loads one captured fragment value into a native libc argument register.
fn arg(e: &mut impl Emitter, index: usize, offset: usize) {
    let register = e.int_arg_reg_name(index);
    e.emit_load_temporary_stack_slot(register, offset);
}

/// Appends a nonempty fragment to the pending buffer, growing it with checked size arithmetic.
pub fn emit_append(e: &mut impl Emitter, frame: FragmentFrame) {
    let arm = e.arch() == Arch::AArch64;
    let result = abi::int_result_reg(e);
    let a0 = e.int_arg_reg_name(0);
    let a1 = e.int_arg_reg_name(1);
    let scratch = if arm { "x10" } else { "r10" };
    arg(e, 0, frame.input_len);
    abi::emit_reg_move(e, result, a0);
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_done");
    abi::emit_load_symbol_to_reg(e, scratch, PENDING_LEN, 0);
    e.emit_store_to_sp(scratch, frame.prefix);
    arg(e, 1, frame.input_len);
    e.instruction(if arm { "adds x1, x1, x10" } else { "add rsi, r10" });       // add the fragment length and detect unsigned overflow
    e.instruction(if arm { "b.hs __rt_warning_allocation_failed" } else { "jc __rt_warning_allocation_failed" }); // retain the allocator failure path
    e.emit_store_to_sp(a1, frame.length);
    abi::emit_load_symbol_to_reg(e, a0, PENDING_PTR, 0);
    let realloc = e.extern_symbol("realloc");
    abi::emit_call_label(e, &realloc);
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_allocation_failed");
    e.emit_store_to_sp(result, frame.buffer);
    abi::emit_reg_move(e, a0, result);
    e.emit_load_temporary_stack_slot(scratch, frame.prefix);
    e.instruction(if arm { "add x0, x0, x10" } else { "add rdi, r10" });        // address the first byte past the prefix
    arg(e, 1, frame.input_ptr);
    arg(e, 2, frame.input_len);
    let memcpy = e.extern_symbol("memcpy");
    abi::emit_call_label(e, &memcpy);
    arg(e, 0, frame.buffer);
    arg(e, 1, frame.length);
    abi::emit_store_reg_to_symbol(e, a0, PENDING_PTR, 0);
    abi::emit_store_reg_to_symbol(e, a1, PENDING_LEN, 0);
}

/// Detaches a completed buffer so a nested warning starts with an empty pair.
pub fn emit_detach(e: &mut impl Emitter) {
    abi::emit_store_zero_to_symbol(e, PENDING_PTR, 0);
    abi::emit_store_zero_to_symbol(e, PENDING_LEN, 0);
}

/// Owns the detached message, partially built arguments and result of warning dispatch.
pub struct WarningOwners;

impl WarningOwners {
    /// Addressed native buffer containing the complete diagnostic line.
    pub const BUFFER: usize = 704;
    const ARRAY: usize = 736;
    const ARGS: usize = 744;
    const RESULT: usize = 752;
    const ACTIVATION: usize = 800;
    const CONTEXT: owner_records::Context<'static> = owner_records::Context {
        head: exception_state::CALL_FRAME_CHAIN.symbol(),
        cleanup: "__rt_warning_cleanup",
        visitor: "__rt_gc_warning_frame_owners",
    };

    /// Arms cleanup before constructing or calling a PHP warning handler.
    pub fn emit_publish(emitter: &mut impl Emitter) {
        emit_detach(emitter);
        let empty = emitter.int_result_reg();
        emitter.emit_load_int_immediate(empty, 0);
        for offset in [Self::ARRAY, Self::ARGS, Self::RESULT] {
            emitter.emit_store_to_sp(empty, offset);
        }
        emitter.emit_temporary_stack_address(empty, 0);
        owner_records::publish_stack(emitter, empty, Self::ACTIVATION, Self::CONTEXT);
    }

    /// Adopts the raw callback argument array during construction.
    pub fn emit_adopt_array(emitter: &mut impl Emitter) {
        emitter.emit_store_to_sp(emitter.int_result_reg(), Self::ARRAY);
    }

    /// Transfers a boxed value to the next argument and publishes its initialized slot.
    pub fn emit_store_argument(emitter: &mut impl Emitter, index: usize) {
        let array = emitter.secondary_scratch_reg();
        emitter.emit_load_temporary_stack_slot(array, Self::ARRAY);
        crate::callables::argument_storage::CallbackOwners::emit_store_element(
            emitter, array, emitter.int_result_reg(), index,
        );
    }

    /// Converts the argument array to its boxed owner before dispatch.
    pub fn emit_box_arguments(emitter: &mut impl Emitter) {
        let result = emitter.int_result_reg();
        emitter.emit_load_temporary_stack_slot(result, Self::ARRAY);
        crate::values::mixed_boxing::emit_pointer(emitter, ValueTag::INDEXED_ARRAY);
        emitter.emit_store_to_sp(result, Self::ARGS);
        frame_owners::emit_take_stack(emitter, RecordOffset::new(Self::ARRAY));
        emitter.emit_call_label("__rt_decref_any");
    }

    /// Borrows the argument box without transferring the warning frame's cleanup obligation.
    pub fn emit_borrow_arguments(emitter: &mut impl Emitter) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(1), Self::ARGS);
    }

    /// Adopts the result until the handler outcome has been classified.
    pub fn emit_adopt_result(emitter: &mut impl Emitter) {
        emitter.emit_store_to_sp(emitter.int_result_reg(), Self::RESULT);
    }

    /// Retires warning owners while the activation still covers any destructor that throws.
    pub fn emit_finish(emitter: &mut impl Emitter) {
        emitter.emit_temporary_stack_address(emitter.int_arg_reg_name(0), 0);
        emitter.emit_call_label("__rt_warning_cleanup_normal");
        let record = emitter.secondary_scratch_reg();
        emitter.emit_temporary_stack_address(record, Self::ACTIVATION);
        owner_records::unlink_record(emitter, Self::CONTEXT.head);
    }

    /// Emits unwind cleanup, normal cleanup and exact traversal of owned PHP values.
    pub fn emit_callbacks(emitter: &mut impl Emitter) {
        Self::emit_cleanup(emitter, "__rt_warning_cleanup_normal", false);
        Self::emit_cleanup(emitter, Self::CONTEXT.cleanup, true);
        gc_frame_slots::emit_native_frame_owners(
            emitter, Self::CONTEXT.visitor, &[Self::ARRAY, Self::ARGS, Self::RESULT],
        );
    }

    /// Frees native bytes before any destructor can interrupt PHP owner retirement.
    fn emit_cleanup(emitter: &mut impl Emitter, entry: &str, unwinding: bool) {
        let arg = emitter.int_arg_reg_name(0);
        let result = emitter.int_result_reg();
        let record = emitter.secondary_scratch_reg();
        emitter.label_global(entry);
        emitter.emit_frame_prologue(32);
        emitter.emit_store_to_sp(arg, 0);
        emitter.emit_reg_move(record, arg);
        frame_owners::emit_take_addressed(emitter, record, RecordOffset::new(Self::BUFFER));
        emitter.emit_reg_move(arg, result);
        emitter.emit_call_label(&emitter.extern_symbol("free"));
        for (offset, release) in [
            (Self::ARRAY, "__rt_decref_any"),
            (Self::ARGS, "__rt_decref_mixed"),
            (Self::RESULT, "__rt_decref_mixed"),
        ] {
            emitter.emit_load_temporary_stack_slot(record, 0);
            frame_owners::emit_take_addressed(emitter, record, RecordOffset::new(offset));
            if unwinding {
                crate::cleanup_preserve::emit_unary_cleanup_preserving_exception(emitter, release, result);
            } else {
                emitter.emit_call_label(release);
            }
        }
        emitter.emit_frame_restore(32);
        emitter.emit_return();
    }
}

/// Discards incomplete diagnostic fragments at request/process teardown.
pub fn emit_reset(e: &mut impl Emitter) {
    e.label_global("__rt_diag_reset");
    abi::emit_frame_prologue(e, 16);
    let a0 = e.int_arg_reg_name(0);
    abi::emit_load_symbol_to_reg(e, a0, PENDING_PTR, 0);
    let free = e.extern_symbol("free");
    abi::emit_call_label(e, &free);
    emit_detach(e);
    abi::emit_frame_restore(e, 16);
    e.instruction("ret");                                                       // never join warning fragments from distinct web requests
}

/// Appends the pending pointer and length in their existing fixed data order.
pub fn append_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    for symbol in [PENDING_PTR, PENDING_LEN] {
        out.push_str(&target.common(symbol, 8));
    }
}
