//! Purpose:
//! Lowers PCNTL signal masks and synchronous waits through stable bridge buffers.
//!
//! Called from:
//! - `super::pcntl::lower()` for typed signal-mask and signal-wait EIR operations.
//!
//! Key details:
//! - Signal arrays use contiguous widened integer payloads on every supported target.
//! - By-reference outputs are replaced only after a successful OS operation.

use elephc_memoir::pcntl_storage::{
    SIGNAL_CAPACITY, SignalMaskField, SignalMaskFrame, SignalWaitField, SignalWaitFrame,
};

use crate::codegen::context::FunctionContext;
use crate::codegen::platform::{Arch, Platform};
use crate::codegen::{
    abi, emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed, CodegenIrError,
    Result,
};
use crate::ir::{Instruction, LocalSlotId};
use crate::types::PhpType;

use super::pcntl::{
    pcntl_optional_output_local_slot, pcntl_siginfo_output_local_slot, store_pcntl_siginfo_array,
};
use super::pcntl_signal_values::{
    load_signal_int_array, release_normalized_signal_array, store_normalized_signal_array,
};
use super::strings::load_as_int;
use super::{ensure_arg_count_between, expect_operand, store_if_result};


/// Lowers `pcntl_sigprocmask()` and conditionally writes the prior mask array.
pub(super) fn lower_sigprocmask(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "pcntl_sigprocmask", 2, 3)?;
    let old_slot = match inst.operands.get(2).copied() {
        Some(value) => pcntl_signal_array_output_local_slot(ctx, value, "pcntl_sigprocmask")?,
        None => None,
    };
    let failure = ctx.next_label("pcntl_sigprocmask_failure");
    let done = ctx.next_label("pcntl_sigprocmask_done");
    abi::emit_reserve_temporary_stack(ctx.emitter, SignalMaskFrame::BYTES);
    load_as_int(
        ctx,
        expect_operand(inst, 0)?,
        "pcntl_sigprocmask mode",
    )?;
    emit_validate_sigprocmask_mode(ctx);
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        SignalMaskField::Mode.offset(),
    );
    let signals = expect_operand(inst, 1)?;
    let normalized = load_signal_int_array(ctx, signals, "pcntl_sigprocmask", 2)?;
    store_normalized_signal_array(ctx, normalized, SignalMaskField::Normalized.offset());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // stage the selected signal count
            elephc_memoir::values::packed_slots::emit_packed_payload_aarch64(ctx.emitter, "x10", "x0");
            abi::emit_store_to_sp(ctx.emitter, "x9", SignalMaskField::Count.offset());
            abi::emit_store_to_sp(ctx.emitter, "x10", SignalMaskField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x9", SignalMaskField::Mode.offset());
            let setmask = match ctx.emitter.target.platform {
                Platform::MacOS => 3,
                Platform::Linux => 2,
                Platform::Windows => 0,
            };
            ctx.emitter.instruction(&format!("cmp x9, #{setmask}"));            // only SIG_SETMASK accepts an empty signal array
            ctx.emitter.instruction("cset x2, eq");                             // validation arg2 = whether emptiness is allowed
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", SignalMaskField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", SignalMaskField::Count.offset());
            emit_validate_signal_set(ctx, "pcntl_sigprocmask", 2, normalized.then_some(SignalMaskField::Normalized.offset()));
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", SignalMaskField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", SignalMaskField::Count.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", SignalMaskField::Mode.offset());
            if old_slot.is_some() {
                abi::emit_temporary_stack_address(ctx.emitter, "x3", 0);        // C arg3 = prior-mask output buffer
                abi::emit_load_int_immediate(ctx.emitter, "x4", SIGNAL_CAPACITY as i64);
            } else {
                ctx.emitter.instruction("mov x3, #0");                          // caller omitted the output
                ctx.emitter.instruction("mov x4, #0");                          // report no prior-mask output capacity
            }
            ctx.emitter.bl_c("elephc_pcntl_sigprocmask");
            abi::emit_store_to_sp(ctx.emitter, "x0", SignalMaskField::Result.offset());
            ctx.emitter.instruction("cmp x0, #0");                              // detect bridge failure before writing the old mask
            ctx.emitter.instruction(&format!("b.lt {failure}"));                // return false while preserving caller output
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r9, QWORD PTR [rax]");                 // stage the selected signal count
            elephc_memoir::values::packed_slots::emit_packed_payload_x86_64(ctx.emitter, "r10", "rax");
            abi::emit_store_to_sp(ctx.emitter, "r9", SignalMaskField::Count.offset());
            abi::emit_store_to_sp(ctx.emitter, "r10", SignalMaskField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r9", SignalMaskField::Mode.offset());
            ctx.emitter.instruction("cmp r9, 2");                               // Linux SIG_SETMASK alone accepts an empty array
            ctx.emitter.instruction("sete dl");                                 // materialize the validation allow-empty flag
            ctx.emitter.instruction("movzx edx, dl");                           // validation arg2 = normalized boolean
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", SignalMaskField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", SignalMaskField::Count.offset());
            emit_validate_signal_set(ctx, "pcntl_sigprocmask", 2, normalized.then_some(SignalMaskField::Normalized.offset()));
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", SignalMaskField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdx", SignalMaskField::Count.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", SignalMaskField::Mode.offset());
            if old_slot.is_some() {
                abi::emit_temporary_stack_address(ctx.emitter, "rcx", 0);       // C arg3 = prior-mask output buffer
                abi::emit_load_int_immediate(ctx.emitter, "r8", SIGNAL_CAPACITY as i64);
            } else {
                ctx.emitter.instruction("xor ecx, ecx");                        // caller omitted the output
                ctx.emitter.instruction("xor r8d, r8d");                        // report no prior-mask output capacity
            }
            ctx.emitter.bl_c("elephc_pcntl_sigprocmask");
            abi::emit_store_to_sp(ctx.emitter, "rax", SignalMaskField::Result.offset());
            ctx.emitter.instruction("test rax, rax");                           // detect bridge failure before writing the old mask
            ctx.emitter.instruction(&format!("js {failure}"));                  // return false while preserving caller output
        }
    }
    release_normalized_signal_array(ctx, normalized, SignalMaskField::Normalized.offset());
    if let Some(slot) = old_slot {
        emit_indexed_int_array_from_stack(ctx, 0, SignalMaskField::Result.offset());
        store_signal_array(ctx, slot)?;
    }
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("b {done}")),         // bypass the false failure result
        Arch::X86_64 => ctx.emitter.instruction(&format!("jmp {done}")),        // bypass the false failure result
    }
    ctx.emitter.label(&failure);
    release_normalized_signal_array(ctx, normalized, SignalMaskField::Normalized.offset());
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, SignalMaskFrame::BYTES);
    store_if_result(ctx, inst)
}

/// Lowers Linux `pcntl_sigwaitinfo()` or `pcntl_sigtimedwait()` with siginfo writeback.
pub(super) fn lower_signal_wait(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    timed: bool,
) -> Result<()> {
    let name = if timed {
        "pcntl_sigtimedwait"
    } else {
        "pcntl_sigwaitinfo"
    };
    ensure_arg_count_between(inst, name, 1, if timed { 4 } else { 2 })?;
    let info_slot = match inst.operands.get(1).copied() {
        Some(value) => pcntl_siginfo_output_local_slot(ctx, value, name)?,
        None => None,
    };
    let failure = ctx.next_label("pcntl_signal_wait_failure");
    let done = ctx.next_label("pcntl_signal_wait_done");
    abi::emit_reserve_temporary_stack(ctx.emitter, SignalWaitFrame::BYTES);
    let normalized = load_signal_int_array(ctx, expect_operand(inst, 0)?, name, 1)?;
    store_normalized_signal_array(ctx, normalized, SignalWaitField::Normalized.offset());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            elephc_memoir::values::packed_slots::emit_packed_payload_aarch64(ctx.emitter, "x9", "x0");
            ctx.emitter.instruction("ldr x10, [x0]");                           // preserve selected signal count
            abi::emit_store_to_sp(ctx.emitter, "x9", SignalWaitField::Signals.offset());
            abi::emit_store_to_sp(ctx.emitter, "x10", SignalWaitField::Count.offset());
        }
        Arch::X86_64 => {
            elephc_memoir::values::packed_slots::emit_packed_payload_x86_64(ctx.emitter, "r9", "rax");
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // preserve selected signal count
            abi::emit_store_to_sp(ctx.emitter, "r9", SignalWaitField::Signals.offset());
            abi::emit_store_to_sp(ctx.emitter, "r10", SignalWaitField::Count.offset());
        }
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", SignalWaitField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", SignalWaitField::Count.offset());
            ctx.emitter.instruction("mov x2, #0");                              // synchronous waits reject an empty signal set
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", SignalWaitField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", SignalWaitField::Count.offset());
            ctx.emitter.instruction("xor edx, edx");                            // synchronous waits reject an empty signal set
        }
    }
    emit_validate_signal_set(ctx, name, 1, normalized.then_some(SignalWaitField::Normalized.offset()));
    if timed {
        load_optional_int(ctx, inst.operands.get(2).copied(), 0, name)?;
        abi::emit_store_to_sp(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            SignalWaitField::Seconds.offset(),
        );
        load_optional_int(ctx, inst.operands.get(3).copied(), 0, name)?;
        abi::emit_store_to_sp(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            SignalWaitField::Nanoseconds.offset(),
        );
        emit_validate_sigtimedwait_timeout(
            ctx,
            normalized.then_some(SignalWaitField::Normalized.offset()),
        );
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", SignalWaitField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", SignalWaitField::Count.offset());
            ctx.emitter.instruction("mov x2, sp");                              // C arg2 = stable siginfo record
            if timed {
                abi::emit_load_temporary_stack_slot(ctx.emitter, "x3", SignalWaitField::Seconds.offset());
                abi::emit_load_temporary_stack_slot(ctx.emitter, "x4", SignalWaitField::Nanoseconds.offset());
            }
            ctx.emitter.bl_c(if timed {
                "elephc_pcntl_sigtimedwait"
            } else {
                "elephc_pcntl_sigwaitinfo"
            });
            abi::emit_store_to_sp(ctx.emitter, "x0", SignalWaitField::Result.offset());
            ctx.emitter.instruction("cmp x0, #-1");                             // detect a failed or timed-out signal wait
            ctx.emitter.instruction(&format!("b.eq {failure}"));                // return false without siginfo writeback
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", SignalWaitField::Signals.offset());
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", SignalWaitField::Count.offset());
            ctx.emitter.instruction("mov rdx, rsp");                            // C arg2 = stable siginfo record
            if timed {
                abi::emit_load_temporary_stack_slot(ctx.emitter, "rcx", SignalWaitField::Seconds.offset());
                abi::emit_load_temporary_stack_slot(ctx.emitter, "r8", SignalWaitField::Nanoseconds.offset());
            }
            ctx.emitter.bl_c(if timed {
                "elephc_pcntl_sigtimedwait"
            } else {
                "elephc_pcntl_sigwaitinfo"
            });
            abi::emit_store_to_sp(ctx.emitter, "rax", SignalWaitField::Result.offset());
            ctx.emitter.instruction("cmp rax, -1");                             // detect a failed or timed-out signal wait
            ctx.emitter.instruction(&format!("je {failure}"));                  // return false without siginfo writeback
        }
    }
    release_normalized_signal_array(ctx, normalized, SignalWaitField::Normalized.offset());
    if let Some(slot) = info_slot {
        match ctx.emitter.target.arch {
            Arch::AArch64 => ctx.emitter.instruction("mov x0, sp"),             // pass the stable siginfo record to the array builder
            Arch::X86_64 => ctx.emitter.instruction("mov rdi, rsp"),            // pass the stable siginfo record to the array builder
        }
        abi::emit_call_label(ctx.emitter, "__rt_pcntl_siginfo_array");
        store_pcntl_siginfo_array(ctx, slot)?;
    }
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        SignalWaitField::Result.offset(),
    );
    abi::emit_release_temporary_stack(ctx.emitter, SignalWaitFrame::BYTES);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("b {done}")),         // bypass the boxed false failure result
        Arch::X86_64 => ctx.emitter.instruction(&format!("jmp {done}")),        // bypass the boxed false failure result
    }
    ctx.emitter.label(&failure);
    release_normalized_signal_array(ctx, normalized, SignalWaitField::Normalized.offset());
    abi::emit_release_temporary_stack(ctx.emitter, SignalWaitFrame::BYTES);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Rejects a signal-mask mode outside the target's three PHP constants.
fn emit_validate_sigprocmask_mode(ctx: &mut FunctionContext<'_>) {
    let valid = ctx.next_label("pcntl_sigprocmask_valid_mode");
    let (minimum, maximum) = match ctx.emitter.target.platform {
        Platform::MacOS => (1, 3),
        Platform::Linux => (0, 2),
        Platform::Windows => (0, 0),
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp x0, #{minimum}"));            // compare against the target's first valid mask mode
            ctx.emitter.instruction(&format!("b.lt {valid}_error"));            // reject values below SIG_BLOCK/SIG_SETMASK range
            ctx.emitter.instruction(&format!("cmp x0, #{maximum}"));            // compare against the target's final valid mask mode
            ctx.emitter.instruction(&format!("b.le {valid}"));                  // accept SIG_BLOCK, SIG_UNBLOCK, or SIG_SETMASK
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp rax, {minimum}"));            // compare against the target's first valid mask mode
            ctx.emitter.instruction(&format!("jl {valid}_error"));              // reject values below SIG_BLOCK/SIG_SETMASK range
            ctx.emitter.instruction(&format!("cmp rax, {maximum}"));            // compare against the target's final valid mask mode
            ctx.emitter.instruction(&format!("jle {valid}"));                   // accept SIG_BLOCK, SIG_UNBLOCK, or SIG_SETMASK
        }
    }
    ctx.emitter.label(&format!("{valid}_error"));
    super::super::exceptions::emit_value_error(
        ctx,
        "pcntl_sigprocmask(): Argument #1 ($mode) must be one of SIG_BLOCK, SIG_UNBLOCK, or SIG_SETMASK",
    );
    ctx.emitter.label(&valid);
}

/// Calls the bridge's signal-set validator and raises PHP's array `ValueError`s.
fn emit_validate_signal_set(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    argument: usize,
    normalized_offset: Option<usize>,
) {
    let empty = ctx.next_label("pcntl_signal_set_empty");
    let range = ctx.next_label("pcntl_signal_set_range");
    let valid = ctx.next_label("pcntl_signal_set_valid");
    ctx.emitter.bl_c("elephc_pcntl_validate_signal_set");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sxtw x0, w0");                             // preserve negative C int validation results in x0
            ctx.emitter.instruction("cmp x0, #-1");                             // distinguish a forbidden empty signal array
            ctx.emitter.instruction(&format!("b.eq {empty}"));                  // raise PHP's non-empty argument ValueError
            ctx.emitter.instruction("cmp x0, #-2");                             // distinguish an out-of-range signal member
            ctx.emitter.instruction(&format!("b.eq {range}"));                  // raise PHP's signal-range ValueError
            ctx.emitter.instruction(&format!("b {valid}"));                     // continue after successful validation
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp eax, -1");                             // distinguish a forbidden empty signal array
            ctx.emitter.instruction(&format!("je {empty}"));                    // raise PHP's non-empty argument ValueError
            ctx.emitter.instruction("cmp eax, -2");                             // distinguish an out-of-range signal member
            ctx.emitter.instruction(&format!("je {range}"));                    // raise PHP's signal-range ValueError
            ctx.emitter.instruction(&format!("jmp {valid}"));                   // continue after successful validation
        }
    }
    ctx.emitter.label(&empty);
    if let Some(offset) = normalized_offset {
        release_normalized_signal_array(ctx, true, offset);
    }
    super::super::exceptions::emit_value_error(
        ctx,
        &format!("{name}(): Argument #{argument} ($signals) must not be empty"),
    );
    ctx.emitter.label(&range);
    if let Some(offset) = normalized_offset {
        release_normalized_signal_array(ctx, true, offset);
    }
    let maximum = match ctx.emitter.target.platform {
        Platform::MacOS => 31,
        Platform::Linux => 64,
        Platform::Windows => 0,
    };
    super::super::exceptions::emit_value_error(
        ctx,
        &format!(
            "{name}(): Argument #{argument} ($signals) signals must be between 1 and {maximum}"
        ),
    );
    ctx.emitter.label(&valid);
}

/// Raises PHP's runtime `ValueError`s for invalid dynamic timed-wait bounds.
fn emit_validate_sigtimedwait_timeout(
    ctx: &mut FunctionContext<'_>,
    normalized_offset: Option<usize>,
) {
    let invalid_seconds = ctx.next_label("pcntl_sigtimedwait_invalid_seconds");
    let invalid_nanoseconds = ctx.next_label("pcntl_sigtimedwait_invalid_nanoseconds");
    let zero_timeout = ctx.next_label("pcntl_sigtimedwait_zero_timeout");
    let valid = ctx.next_label("pcntl_sigtimedwait_valid_timeout");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x9", SignalWaitField::Seconds.offset());
            ctx.emitter.instruction("cmp x9, #0");                              // reject negative seconds supplied through dynamic storage
            ctx.emitter.instruction(&format!("b.lt {invalid_seconds}"));        // raise PHP's argument-three ValueError
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", SignalWaitField::Nanoseconds.offset());
            ctx.emitter.instruction("cmp x10, #0");                             // reject negative nanoseconds
            ctx.emitter.instruction(&format!("b.lt {invalid_nanoseconds}"));    // raise PHP's argument-four ValueError
            abi::emit_load_int_immediate(ctx.emitter, "x11", 1_000_000_000);
            ctx.emitter.instruction("cmp x10, x11");                            // enforce the exclusive one-billion nanosecond bound
            ctx.emitter.instruction(&format!("b.ge {invalid_nanoseconds}"));    // reject a non-normalized timespec
            ctx.emitter.instruction("orr x9, x9, x10");                         // test whether both timeout components are zero
            ctx.emitter.instruction(&format!("cbz x9, {zero_timeout}"));        // PHP forbids an entirely zero timeout
            ctx.emitter.instruction(&format!("b {valid}"));                     // continue to the bridge with validated values
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r9", SignalWaitField::Seconds.offset());
            ctx.emitter.instruction("cmp r9, 0");                               // reject negative seconds supplied through dynamic storage
            ctx.emitter.instruction(&format!("jl {invalid_seconds}"));          // raise PHP's argument-three ValueError
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r10", SignalWaitField::Nanoseconds.offset());
            ctx.emitter.instruction("cmp r10, 0");                              // reject negative nanoseconds
            ctx.emitter.instruction(&format!("jl {invalid_nanoseconds}"));      // raise PHP's argument-four ValueError
            ctx.emitter.instruction("cmp r10, 1000000000");                     // enforce the exclusive one-billion nanosecond bound
            ctx.emitter.instruction(&format!("jge {invalid_nanoseconds}"));     // reject a non-normalized timespec
            ctx.emitter.instruction("or r9, r10");                              // test whether both timeout components are zero
            ctx.emitter.instruction(&format!("jz {zero_timeout}"));             // PHP forbids an entirely zero timeout
            ctx.emitter.instruction(&format!("jmp {valid}"));                   // continue to the bridge with validated values
        }
    }
    ctx.emitter.label(&invalid_seconds);
    if let Some(offset) = normalized_offset {
        release_normalized_signal_array(ctx, true, offset);
    }
    super::super::exceptions::emit_value_error(
        ctx,
        "pcntl_sigtimedwait(): Argument #3 ($seconds) must be greater than or equal to 0",
    );
    ctx.emitter.label(&invalid_nanoseconds);
    if let Some(offset) = normalized_offset {
        release_normalized_signal_array(ctx, true, offset);
    }
    super::super::exceptions::emit_value_error(
        ctx,
        "pcntl_sigtimedwait(): Argument #4 ($nanoseconds) must be between 0 and 1e9",
    );
    ctx.emitter.label(&zero_timeout);
    if let Some(offset) = normalized_offset {
        release_normalized_signal_array(ctx, true, offset);
    }
    super::super::exceptions::emit_value_error(
        ctx,
        "pcntl_sigtimedwait(): At least one of argument #3 ($seconds) or argument #4 ($nanoseconds) must be greater than 0",
    );
    ctx.emitter.label(&valid);
}

/// Loads an integer array directly or normalizes PHP-coercible indexed/associative values.
/// Resolves an old-signal output to indexed integer or boxed local storage.
fn pcntl_signal_array_output_local_slot(
    ctx: &FunctionContext<'_>,
    value: crate::ir::ValueId,
    name: &str,
) -> Result<Option<LocalSlotId>> {
    let Some(slot) = pcntl_optional_output_local_slot(ctx, value)? else {
        return Ok(None);
    };
    match ctx.local_php_type(slot)?.codegen_repr() {
        PhpType::Array(element)
            if matches!(&*element, PhpType::Int | PhpType::Never) =>
        {
            Ok(Some(slot))
        }
        PhpType::Mixed => Ok(Some(slot)),
        other => Err(CodegenIrError::unsupported(format!(
            "{name} old_signals local with incompatible storage {other:?}",
        ))),
    }
}

/// Allocates and fills a fresh indexed integer array from one temporary stack buffer.
fn emit_indexed_int_array_from_stack(
    ctx: &mut FunctionContext<'_>,
    buffer_offset: usize,
    count_offset: usize,
) {
    let copy_loop = ctx.next_label("pcntl_signal_array_copy");
    let copy_done = ctx.next_label("pcntl_signal_array_copy_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", count_offset);
            elephc_memoir::values::packed_slots::emit_array_new_word_slot_width(ctx.emitter);
            abi::emit_call_label(ctx.emitter, "__rt_array_new");
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", count_offset);
            abi::emit_temporary_stack_address(ctx.emitter, "x11", buffer_offset);
            ctx.emitter.instruction("mov x13, #0");                             // copy index
            ctx.emitter.label(&copy_loop);
            ctx.emitter.instruction("cmp x13, x10");                            // test whether every signal was copied
            ctx.emitter.instruction(&format!("b.ge {copy_done}"));              // finish at the bridge-reported count
            ctx.emitter.instruction("ldr x14, [x11, x13, lsl #3]");             // load one stable signal number
            elephc_memoir::values::packed_slots::emit_store_indexed_word(
                ctx.emitter,
                "x0",
                "x13",
                "x14",
                "x12",
            );
            ctx.emitter.instruction("add x13, x13, #1");                        // advance the copy index
            ctx.emitter.instruction(&format!("b {copy_loop}"));                 // copy the next signal number
            ctx.emitter.label(&copy_done);
            elephc_memoir::values::packed_slots::emit_publish_length(ctx.emitter, "x0", "x10");
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", count_offset);
            elephc_memoir::values::packed_slots::emit_array_new_word_slot_width(ctx.emitter);
            abi::emit_call_label(ctx.emitter, "__rt_array_new");
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r10", count_offset);
            abi::emit_temporary_stack_address(ctx.emitter, "r11", buffer_offset);
            ctx.emitter.instruction("xor ecx, ecx");                            // copy index
            ctx.emitter.label(&copy_loop);
            ctx.emitter.instruction("cmp rcx, r10");                            // test whether every signal was copied
            ctx.emitter.instruction(&format!("jge {copy_done}"));               // finish at the bridge-reported count
            ctx.emitter.instruction("mov r9, QWORD PTR [r11 + rcx * 8]");       // load one stable signal number
            elephc_memoir::values::packed_slots::emit_store_indexed_word(
                ctx.emitter,
                "rax",
                "rcx",
                "r9",
                "r8",
            );
            ctx.emitter.instruction("add rcx, 1");                              // advance the copy index
            ctx.emitter.instruction(&format!("jmp {copy_loop}"));               // copy the next signal number
            ctx.emitter.label(&copy_done);
            elephc_memoir::values::packed_slots::emit_publish_length(ctx.emitter, "rax", "r10");
        }
    }
}

/// Stores a fresh indexed integer array into typed or boxed output storage.
fn store_signal_array(ctx: &mut FunctionContext<'_>, slot: LocalSlotId) -> Result<()> {
    if ctx.local_php_type(slot)?.codegen_repr() == PhpType::Mixed {
        emit_box_current_owned_value_as_mixed(
            ctx.emitter,
            &PhpType::Array(Box::new(PhpType::Int)),
        );
    }
    super::super::local_stores::publish_current_owned_output(ctx, slot, &PhpType::Array(Box::new(PhpType::Int)))
}

/// Loads an optional integer operand or a fixed PHP default.
fn load_optional_int(
    ctx: &mut FunctionContext<'_>,
    value: Option<crate::ir::ValueId>,
    default: i64,
    context: &str,
) -> Result<()> {
    match value {
        Some(value) => load_as_int(ctx, value, context),
        None => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), default);
            Ok(())
        }
    }
}
