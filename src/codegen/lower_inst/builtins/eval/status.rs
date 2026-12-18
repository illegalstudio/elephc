//! Purpose:
//! Handles eval bridge statuses, thrown values, and fatal diagnostics.
//!
//! Called from:
//! - The eval lowering facade and sibling eval support modules.
//!
//! Key details:
//! - Diagnostics and process exit remain target-aware and ABI-stable.

use super::*;

/// Preserves an escaping eval Throwable while allowing committed scope changes to be reloaded.
pub(super) fn prepare_eval_scope_reload(ctx: &mut FunctionContext<'_>) {
    let thrown = ctx.next_label("eval_reload_captured_throwable");
    let ready = ctx.next_label("eval_reload_scope_ready");
    let result = abi::int_result_reg(ctx.emitter);
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, scratch, 0);
    abi::emit_store_to_sp(ctx.emitter, scratch, EVAL_RELOAD_THROWABLE_OFFSET);
    emit_branch_if_eval_status(ctx, EVAL_STATUS_UNCAUGHT_THROWABLE, &thrown);
    emit_eval_status_check(ctx);
    abi::emit_jump(ctx.emitter, &ready);
    ctx.emitter.label(&thrown);
    EvalResultWords::emit_take_stack_throwable(ctx.emitter, EVAL_RESULT_RECORD);
    abi::emit_store_to_sp(ctx.emitter, result, EVAL_RELOAD_THROWABLE_OFFSET);
    ctx.emitter.label(&ready);
}

/// Roots both outcome owners if scope conversion itself throws before writeback can finish.
pub(super) fn protect_eval_reload_owners(ctx: &mut FunctionContext<'_>) {
    let address = abi::tertiary_scratch_reg(ctx.emitter);
    for (owner, record) in [
        (EVAL_RELOAD_THROWABLE_OFFSET, EVAL_RELOAD_THROW_OWNER_OFFSET),
        (EVAL_TEMP_CELL_OFFSET, EVAL_RELOAD_VALUE_OWNER_OFFSET),
    ] {
        abi::emit_temporary_stack_address(ctx.emitter, address, owner);
        abi::emit_link_call_operand_owner_at_stack(ctx.emitter, address, false, record);
    }
}

/// Retires local and global snapshots after their native destinations have been updated.
pub(super) fn release_reloaded_eval_snapshots(ctx: &mut FunctionContext<'_>) {
    let distinct_global_scope = (!ctx.is_main).then_some(EVAL_GLOBAL_SCOPE_HANDLE_OFFSET);
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_release_native_snapshots_v1");
    for offset in [Some(EVAL_SCOPE_HANDLE_OFFSET), distinct_global_scope].into_iter().flatten() {
        let input_ready = ctx.next_label("eval_reload_boxed_pending_ready");
        let output_ready = ctx.next_label("eval_reload_native_pending_ready");
        elephc_memoir::foreign_pending::emit_boxed_call(
            ctx.emitter,
            RecordOffset::new(EVAL_RELOAD_THROWABLE_OFFSET),
            elephc_memoir::foreign_pending::Labels {
                input_ready: &input_ready,
                output_ready: &output_ready,
            },
            |emitter| {
                let scope = abi::int_arg_reg_name(emitter.target, 0);
                let pending = abi::int_arg_reg_name(emitter.target, 1);
                abi::emit_load_temporary_stack_slot(emitter, scope, offset);
                abi::emit_temporary_stack_address(emitter, pending, EVAL_RELOAD_THROWABLE_OFFSET);
                abi::emit_call_label(emitter, &symbol);
            },
        );
    }
}

/// Propagates an accumulated Throwable only after all synchronized locals and globals are current.
pub(super) fn finish_eval_scope_reload(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.comment("finish guarded eval scope writeback");
    abi::emit_unlink_call_operand_owner_at_stack(ctx.emitter, EVAL_RELOAD_VALUE_OWNER_OFFSET);
    abi::emit_unlink_call_operand_owner_at_stack(ctx.emitter, EVAL_RELOAD_THROW_OWNER_OFFSET);
    let done = ctx.next_label("eval_reload_without_throwable");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, EVAL_RELOAD_THROWABLE_OFFSET);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    // Cleanup can replace a successful eval return, so retire that otherwise-unobserved owner too.
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, EVAL_TEMP_CELL_OFFSET);
    scope_reload::retire_eval_replacement_owner(
        ctx.emitter, &PhpType::Mixed, Some(EVAL_RELOAD_THROWABLE_OFFSET),
    );
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, EVAL_RELOAD_THROWABLE_OFFSET);
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_publish(ctx.emitter, result);
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_BRIDGE_STACK_BYTES);
    abi::emit_call_label(ctx.emitter, "__rt_throw_current");
    ctx.emitter.label(&done);
}

/// Dispatches a non-zero eval bridge status to its throw or fatal handler.
///
/// Argument register 1 addresses the caller's result record. Only the
/// UncaughtThrowable status gives the shared helper an owner to read there.
pub(super) fn emit_eval_status_check(ctx: &mut FunctionContext<'_>) {
    let record_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_temporary_stack_address(ctx.emitter, record_arg, EVAL_RESULT_RECORD.bytes());
    let label = crate::codegen::eval_status_helper::EVAL_STATUS_LABEL;
    abi::emit_call_label(ctx.emitter, label);
}

/// Takes and raises the Throwable from the supplied result record.
fn emit_shared_eval_throw_current(ctx: &mut FunctionContext<'_>) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let record_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    EvalResultWords::emit_take_addressed_throwable(ctx.emitter, record_arg);
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_publish(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_throw_current");
}

/// Emits the body of the shared eval status dispatch.
///
/// The status arrives in the result register, exactly where the inline check
/// expected it, and integer argument register 1 points to the caller's result
/// record. The helper never returns for a non-zero status: every branch
/// either throws or exits.
pub(in crate::codegen) fn emit_eval_status_helper_body(ctx: &mut FunctionContext<'_>) {
    let ok_label = ctx.next_label("eval_status_ok");
    let parse_error_label = ctx.next_label("eval_status_parse_error");
    let throwable_label = ctx.next_label("eval_status_throwable");
    let unsupported_label = ctx.next_label("eval_status_unsupported");
    let escaping_pcntl_label = ctx.next_label("eval_status_escaping_pcntl_callable");
    let user_fatal_label = ctx.next_label("eval_status_user_fatal");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &ok_label);
    emit_branch_if_eval_status(ctx, EVAL_STATUS_PARSE_ERROR, &parse_error_label);
    emit_branch_if_eval_status(ctx, EVAL_STATUS_UNCAUGHT_THROWABLE, &throwable_label);
    emit_branch_if_eval_status(ctx, EVAL_STATUS_UNSUPPORTED, &unsupported_label);
    emit_branch_if_eval_status(
        ctx,
        EVAL_STATUS_ESCAPING_PCNTL_CALLABLE,
        &escaping_pcntl_label,
    );
    emit_branch_if_eval_status(ctx, EVAL_STATUS_USER_FATAL, &user_fatal_label);
    // Only a `--web` handler tells the interpreter to hand `exit()` back (the status never
    // arrives elsewhere), so only a web module carries the request-ending unwind.
    let exit_label = ctx.next_label("eval_status_exit");
    if ctx.module.web {
        emit_branch_if_eval_status(ctx, EVAL_STATUS_EXIT, &exit_label);
    }
    emit_eval_fatal_message(ctx, EVAL_RUNTIME_FATAL_MESSAGE);
    ctx.emitter.label(&parse_error_label);
    emit_eval_fatal_message(ctx, EVAL_PARSE_ERROR_MESSAGE);
    ctx.emitter.label(&throwable_label);
    emit_shared_eval_throw_current(ctx);
    ctx.emitter.label(&unsupported_label);
    emit_eval_fatal_message(ctx, EVAL_UNSUPPORTED_MESSAGE);
    ctx.emitter.label(&escaping_pcntl_label);
    emit_eval_fatal_message(ctx, EVAL_ESCAPING_PCNTL_CALLABLE_MESSAGE);
    if ctx.module.web {
        ctx.emitter.label(&exit_label);
        // The interpreter already echoed a string status; the request ends like a compiled exit.
        super::super::system::emit_exit_zero(ctx);
    }
    ctx.emitter.label(&user_fatal_label);
    abi::emit_exit(ctx.emitter, 255);
    ctx.emitter.label(&ok_label);
}

/// Branches to a label when the eval bridge returned a specific status code.
pub(super) fn emit_branch_if_eval_status(ctx: &mut FunctionContext<'_>, status: i64, label: &str) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, #{}", result_reg, status)); // compare the eval bridge status against the handled code
            ctx.emitter.instruction(&format!("b.eq {}", label));                // branch to the matching eval status handler
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", result_reg, status)); // compare the eval bridge status against the handled code
            ctx.emitter.instruction(&format!("je {}", label));                  // branch to the matching eval status handler
        }
    }
}

/// Returns the low payload register produced by `__rt_mixed_unbox` for eval status handling.
pub(super) fn eval_mixed_unbox_low_payload_reg(ctx: &FunctionContext<'_>) -> &'static str {
    match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    }
}

/// Emits an eval diagnostic message and exits the process.
pub(super) fn emit_eval_fatal_message(ctx: &mut FunctionContext<'_>, message: &str) {
    let (message_label, message_len) = ctx.data.add_string(message.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #2");                              // write the eval runtime diagnostic to stderr
            ctx.emitter.adrp("x1", &message_label);
            ctx.emitter.add_lo12("x1", "x1", &message_label);
            ctx.emitter
                .instruction(&format!("mov x2, #{}", message_len)); // pass the eval runtime diagnostic byte length
            ctx.emitter.syscall(4);
            abi::emit_exit(ctx.emitter, 1);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov edi, 2");                              // write the eval runtime diagnostic to Linux stderr
            abi::emit_symbol_address(ctx.emitter, "rsi", &message_label);
            ctx.emitter
                .instruction(&format!("mov edx, {}", message_len)); // pass the eval runtime diagnostic byte length
            ctx.emitter.instruction("mov eax, 1");                              // Linux x86_64 syscall 1 = write
            ctx.emitter.instruction("syscall");                                 // emit the eval runtime diagnostic before exiting
            abi::emit_exit(ctx.emitter, 1);
        }
    }
}
