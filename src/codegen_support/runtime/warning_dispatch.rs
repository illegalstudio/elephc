//! Purpose:
//! Routes ordinary runtime warning lines through PHP error handlers and reporting masks.
//!
//! Called from:
//! - Existing runtime warning producers through __rt_diag_warning.
//!
//! Key details:
//! - Fragments are joined before dispatch, and detached before a reentrant warning.
//! - Producers explicitly finish a diagnostic; newlines inside data never delimit it. A piece sent
//!   through the complete entry finishes it only when it ends the line.
//! - Volatile registers are preserved because legacy producers used a leaf writer.
//! - Every completed diagnostic publishes cleanup before native or host callbacks can throw.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch,
    emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed};
use crate::types::PhpType;

/// Set after a direct mask change until an INI write provides a new raw spelling.
pub(crate) const REPORTING_TEXT_INVALIDATED: &str = "__elephc_ini_reporting_changed";

/// A write of the current severity mask preserves PHP's configured INI spelling.
pub(crate) fn replace_reporting_mask(emitter: &mut Emitter, register: &str, unchanged: &str) {
    abi::emit_cmp_reg_to_symbol(emitter, register, "_php_error_reporting");
    abi::emit_branch_if_equal_wide(emitter, unchanged);
    abi::emit_store_reg_to_symbol(emitter, register, "_php_error_reporting", 0);
    let flag = emitter.target.extern_symbol(REPORTING_TEXT_INVALIDATED);
    let scratch = match emitter.target.arch {
        Arch::AArch64 => "x12",
        Arch::X86_64 => "r11",
    };
    abi::emit_load_int_immediate(emitter, scratch, 1);
    abi::emit_store_reg_to_symbol(emitter, scratch, &flag, 0);
}

const FRAME: usize = 1024;
const BUFFER: usize = 704;
const LENGTH: usize = 712;
const LEVEL: usize = 720;
const PREFIX: usize = 728;
const ARRAY: usize = 736;
const ARGS: usize = 744;
const RESULT: usize = 752;
const HANDLED: usize = 760;
const COMPLETE: usize = 768;
const ACTIVATION: usize = 800;

/// Selects one instruction while keeping all control-flow and ownership steps shared.
fn ins(e: &mut Emitter, arm: &str, x86: &str) {
    e.instruction(if e.target.arch == Arch::AArch64 { arm } else { x86 });      // emit the matching target instruction for this shared warning step
}

/// Loads one local scratch word into a C argument register.
pub(crate) fn arg(e: &mut Emitter, index: usize, offset: usize) {
    abi::emit_load_temporary_stack_slot(e, abi::int_arg_reg_name(e.target, index), offset);
}

/// Stores the current integer result in the warning frame.
fn save(e: &mut Emitter, offset: usize) {
    abi::emit_store_to_sp(e, abi::int_result_reg(e), offset);
}

/// Preserves or restores every volatile general/SIMD register used by legacy warning producers.
pub(crate) fn volatile_registers(e: &mut Emitter, restore: bool) {
    let arm = e.target.arch == Arch::AArch64;
    let registers = if arm {
        (0..19).map(|index| format!("x{index}")).collect::<Vec<_>>()
    } else {
        ["rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11"].into_iter().map(str::to_string).collect()
    };
    for (index, register) in registers.iter().enumerate() {
        if restore { abi::emit_load_temporary_stack_slot(e, register, index * 8); }
        else { abi::emit_store_to_sp(e, register, index * 8); }
    }
    for index in 0..if arm { 32 } else { 16 } {
        let offset = 160 + index * 16;
        let instruction = if arm {
            format!("{} q{index}, [sp, #{offset}]", if restore { "ldr" } else { "str" })
        } else if restore {
            format!("movdqu xmm{index}, XMMWORD PTR [rsp + {offset}]")
        } else {
            format!("movdqu XMMWORD PTR [rsp + {offset}], xmm{index}")
        };
        e.instruction(&instruction);                                            // preserve the complete SIMD value across user callbacks and libc calls
    }
}

/// Saves producer registers before publishing whether this call finishes the diagnostic.
fn emit_entry(e: &mut Emitter, complete: bool) {
    e.label_global(if complete { "__rt_diag_warning" } else { "__rt_diag_warning_fragment" });
    if e.target.arch == Arch::AArch64 {
        // A generic large-frame prologue borrows x9 for its distant footer.
        // Preserve every producer register by using directly addressable single stores.
        e.instruction("sub sp, sp, #1024");                                     // reserve the complete warning frame without scratch registers
        e.instruction("str x29, [sp, #1008]");                                  // preserve caller linkage without borrowing a volatile register
        e.instruction("str x30, [sp, #1016]");                                  // preserve the return address at the fixed frame footer
        e.instruction("add x29, sp, #1008");                                    // establish the standard frame pointer for unwind cleanup
    } else {
        abi::emit_frame_prologue(e, FRAME);
    }
    volatile_registers(e, false);
    abi::emit_load_int_immediate(e, abi::int_result_reg(e), i64::from(complete));
    save(e, COMPLETE);
    abi::emit_jump(e, "__rt_warning_append");
}

/// Joins explicit fragments and dispatches each completed diagnostic exactly once.
pub(super) fn emit_warning_dispatch(e: &mut Emitter) {
    let arm = e.target.arch == Arch::AArch64;
    let result = abi::int_result_reg(e);
    let a0 = abi::int_arg_reg_name(e.target, 0);
    let a1 = abi::int_arg_reg_name(e.target, 1);
    let scratch = if arm { "x10" } else { "r10" };
    let input_ptr = if arm { 8 } else { 32 };
    let input_len = if arm { 16 } else { 24 };
    emit_entry(e, false);
    emit_entry(e, true);
    // Both entries arrive with the same live frame. Keep this continuation in
    // the full-warning atom so ABI analysis starts at its actual prologue.
    // The fragment entry crosses atoms through an unconditional jump only.
    e.label_shared("__rt_warning_append");
    arg(e, 0, input_len);
    abi::emit_reg_move(e, result, a0);
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_done");
    abi::emit_load_symbol_to_reg(e, scratch, "_rt_diag_pending_len", 0);
    abi::emit_store_to_sp(e, scratch, PREFIX);
    arg(e, 1, input_len);
    ins(e, "adds x1, x1, x10", "add rsi, r10");
    ins(e, "b.hs __rt_warning_allocation_failed", "jc __rt_warning_allocation_failed");
    abi::emit_store_to_sp(e, a1, LENGTH);
    abi::emit_load_symbol_to_reg(e, a0, "_rt_diag_pending_ptr", 0);
    abi::emit_call_label(e, &e.target.extern_symbol("realloc"));
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_allocation_failed");
    save(e, BUFFER);
    abi::emit_reg_move(e, a0, result);
    abi::emit_load_temporary_stack_slot(e, scratch, PREFIX);
    ins(e, "add x0, x0, x10", "add rdi, r10");
    arg(e, 1, input_ptr);
    arg(e, 2, input_len);
    abi::emit_call_label(e, &e.target.extern_symbol("memcpy"));
    arg(e, 0, BUFFER);
    arg(e, 1, LENGTH);
    abi::emit_store_reg_to_symbol(e, a0, "_rt_diag_pending_ptr", 0);
    abi::emit_store_reg_to_symbol(e, a1, "_rt_diag_pending_len", 0);
    abi::emit_load_temporary_stack_slot(e, result, COMPLETE);
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_done");
    // A "complete" piece that does not end the line is still a fragment. The stream layer builds
    // one diagnostic from several complete-entry calls (head, path, tail) and relies on the line
    // terminator to close it; dispatching each piece would hand an error handler three partial
    // messages. Every complete diagnostic ends in a newline, so this only ever joins.
    arg(e, 0, BUFFER);
    arg(e, 1, LENGTH);
    ins(e, "add x10, x0, x1", "lea r10, [rdi + rsi]");
    ins(e, "ldrb w10, [x10, #-1]", "movzx r10d, BYTE PTR [r10 - 1]");
    ins(e, "cmp w10, #10", "cmp r10d, 10");
    ins(e, "b.ne __rt_warning_done", "jne __rt_warning_done");
    abi::emit_store_zero_to_symbol(e, "_rt_diag_pending_ptr", 0);
    abi::emit_store_zero_to_symbol(e, "_rt_diag_pending_len", 0);
    for offset in [ARGS, RESULT, HANDLED, PREFIX] {
        abi::emit_load_int_immediate(e, result, 0);
        save(e, offset);
    }
    emit_activation(e);
    abi::emit_load_int_immediate(e, result, 2);
    save(e, LEVEL);
    // Match complete prefixes before stripping them from the handler's message.
    for (symbol, level, prefix, next) in [
        ("_rt_warning_prefix", 2, 9, "__rt_warning_notice"),
        ("_rt_notice_prefix", 8, 8, "__rt_warning_deprecated"),
        ("_rt_deprecated_prefix", 8192, 12, "__rt_warning_category_ready"),
    ] {
        abi::emit_load_temporary_stack_slot(e, result, LENGTH);
        ins(e, &format!("cmp x0, #{prefix}"), &format!("cmp rax, {prefix}"));
        ins(e, &format!("b.lo {next}"), &format!("jb {next}"));
        arg(e, 0, BUFFER);
        abi::emit_symbol_address(e, a1, symbol);
        abi::emit_load_int_immediate(e, abi::int_arg_reg_name(e.target, 2), prefix);
        abi::emit_call_label(e, &e.target.extern_symbol("memcmp"));
        ins(e, "cmp x0, #0", "test eax, eax");
        ins(e, &format!("b.ne {next}"), &format!("jne {next}"));
        abi::emit_load_int_immediate(e, result, level);
        save(e, LEVEL);
        abi::emit_load_int_immediate(e, result, prefix);
        save(e, PREFIX);
        abi::emit_jump(e, "__rt_warning_category_ready");
        e.label(next);
    }
    abi::emit_load_symbol_to_reg(e, result, "_php_error_handler_callable", 0);
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_default");
    abi::emit_load_symbol_to_reg(e, result, "_php_error_handler_mask", 0);
    abi::emit_load_temporary_stack_slot(e, scratch, LEVEL);
    ins(e, "and x0, x0, x10", "and rax, r10");
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_default");
    emit_arguments(e);
    abi::emit_load_symbol_to_reg(e, a0, "_php_error_handler_callable", 0);
    arg(e, 1, ARGS);
    abi::emit_call_label(e, "__rt_error_handler_invoke");
    save(e, RESULT);
    // Only the exact PHP boolean false selects the default warning path.
    ins(e, "ldr x10, [x0]", "mov r10, QWORD PTR [rax]");
    ins(e, "cmp x10, #3", "cmp r10, 3");
    ins(e, "b.ne __rt_warning_handled", "jne __rt_warning_handled");
    ins(e, "ldr x10, [x0, #8]", "mov r10, QWORD PTR [rax + 8]");
    ins(e, "cbz x10, __rt_warning_default", "test r10, r10");
    if !arm {
        e.instruction("jz __rt_warning_default");                              // boolean false selects default output with its cleanup still published
    }
    e.label("__rt_warning_handled");
    abi::emit_load_int_immediate(e, result, 1);
    save(e, HANDLED);
    e.label("__rt_warning_default");
    abi::emit_load_temporary_stack_slot(e, result, HANDLED);
    abi::emit_branch_if_int_result_nonzero(e, "__rt_warning_release");
    emit_record_last_error(e);
    abi::emit_load_symbol_to_reg(e, result, "_php_error_reporting", 0);
    abi::emit_load_temporary_stack_slot(e, scratch, LEVEL);
    ins(e, "and x0, x0, x10", "and rax, r10");
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_release");
    if e.phpext_output {
        // Under `--emit phpext`, `__rt_diag_write_raw` forwards each write to the host
        // PHP error handler. The host adds the newline and source location itself,
        // exactly as for an internal PHP diagnostic, so send only the raw message.
        abi::emit_jump(e, "__rt_warning_plain_message");
    } else {
    // The raw write path bypasses `__rt_diag_write`'s own gates, so the dispatcher
    // applies `@`-suppression and the filter-scope counter here: a suppressed
    // warning must render nothing at all.
    abi::emit_load_symbol_to_reg(e, result, "_rt_diag_suppression", 0);
    abi::emit_branch_if_int_result_nonzero(e, "__rt_warning_release");
    abi::emit_load_symbol_to_reg(e, result, "_php_filter_suppression", 0);
    abi::emit_branch_if_int_result_nonzero(e, "__rt_warning_release");
    // php-src prefixes every displayed diagnostic with one newline.
    if arm {
        abi::emit_symbol_address(e, a1, "_rt_diag_leading_newline");
        abi::emit_load_int_immediate(e, abi::int_arg_reg_name(e.target, 2), 1);
    } else {
        abi::emit_symbol_address(e, a0, "_rt_diag_leading_newline");
        abi::emit_load_int_immediate(e, a1, 1);
    }
    abi::emit_call_label(e, "__rt_diag_write_raw");
    // A warning producer's message is a complete line. PHP adds the caller location itself.
    // The dispatcher's own location is `_php_diagnostic_line`; when it is unpublished, the
    // pre-merge publishers leave only the legacy ` on line N\n` tail (`publish_diagnostic_line`
    // stores `_rt_diag_loc_ptr`/`_rt_diag_loc_len`), so honor those instead of dropping the
    // suffix php prints.
    abi::emit_load_symbol_to_reg(e, result, "_php_diagnostic_line", 0);
    abi::emit_branch_if_int_result_nonzero(e, "__rt_warning_php_location");
    abi::emit_load_symbol_to_reg(e, result, "_rt_diag_loc_len", 0);
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_plain_message");
    abi::emit_load_symbol_to_reg(e, result, "_script_source_file_len", 0);
    abi::emit_branch_if_int_result_zero(e, "__rt_warning_plain_message");
    if arm {
        arg(e, 1, BUFFER);
        arg(e, 2, LENGTH);
        e.instruction("sub x2, x2, #1");                                    // omit the line terminator before the location suffix
    } else {
        arg(e, 0, BUFFER);
        arg(e, 1, LENGTH);
        e.instruction("sub rsi, 1");                                        // omit the line terminator before the location suffix
    }
    abi::emit_call_label(e, "__rt_diag_write_raw");
    emit_diag_static(e, "_rt_diag_in", 4);
    if arm {
        abi::emit_symbol_address(e, "x1", "_script_source_file");           // the path bytes themselves
        abi::emit_load_symbol_to_reg(e, "x2", "_script_source_file_len", 0);
    } else {
        abi::emit_symbol_address(e, "rdi", "_script_source_file");          // the path bytes themselves
        abi::emit_load_symbol_to_reg(e, "rsi", "_script_source_file_len", 0);
    }
    abi::emit_call_label(e, "__rt_diag_write_raw");
    if arm {
        abi::emit_load_symbol_to_reg(e, "x1", "_rt_diag_loc_ptr", 0);       // the published ` on line N\n` tail: its stored value IS the pointer
        abi::emit_load_symbol_to_reg(e, "x2", "_rt_diag_loc_len", 0);
    } else {
        abi::emit_load_symbol_to_reg(e, "rdi", "_rt_diag_loc_ptr", 0);
        abi::emit_load_symbol_to_reg(e, "rsi", "_rt_diag_loc_len", 0);
    }
    abi::emit_call_label(e, "__rt_diag_write_raw");                          // the legacy tail carries its own newline
    abi::emit_jump(e, "__rt_warning_release");
    e.label("__rt_warning_php_location");
    if arm {
        arg(e, 1, BUFFER);
        arg(e, 2, LENGTH);
        e.instruction("sub x2, x2, #1");                                    // omit the line terminator before the location suffix
    } else {
        arg(e, 0, BUFFER);
        arg(e, 1, LENGTH);
        e.instruction("sub rsi, 1");                                        // omit the line terminator before the location suffix
    }
    abi::emit_call_label(e, "__rt_diag_write_raw");
    abi::emit_load_temporary_stack_slot(e, scratch, LENGTH);
    ins(e, "sub x10, x10, #1", "sub r10, 1");
    abi::emit_store_reg_to_symbol(e, scratch, "_rt_diag_warning_message_len", 0);
    emit_diag_static(e, "_rt_diag_in", 4);
    if arm {
        abi::emit_load_symbol_to_reg(e, "x1", "_php_diagnostic_file", 0);
        abi::emit_load_symbol_to_reg(e, "x2", "_php_diagnostic_file_len", 0);
    } else {
        abi::emit_load_symbol_to_reg(e, "rdi", "_php_diagnostic_file", 0);
        abi::emit_load_symbol_to_reg(e, "rsi", "_php_diagnostic_file_len", 0);
    }
    abi::emit_call_label(e, "__rt_diag_write_raw");
    emit_diag_static(e, "_rt_diag_on_line", 9);
    abi::emit_load_symbol_to_reg(e, result, "_php_diagnostic_line", 0);
    abi::emit_call_label(e, "__rt_itoa");
    if !arm {
        e.instruction("mov rdi, rax");                                      // pass the formatted line-number pointer
        e.instruction("mov rsi, rdx");                                      // pass its byte length
    }
    abi::emit_call_label(e, "__rt_diag_write_raw");
    emit_diag_static(e, "_rt_diag_newline", 1);
    abi::emit_jump(e, "__rt_warning_release");
    }
    e.label("__rt_warning_plain_message");
    if arm {
        arg(e, 1, BUFFER);
        arg(e, 2, LENGTH);
    } else {
        arg(e, 0, BUFFER);
        arg(e, 1, LENGTH);
    }
    abi::emit_call_label(e, "__rt_diag_write_raw");
    e.label("__rt_warning_release");
    abi::emit_store_zero_to_symbol(e, "_rt_diag_warning_message_len", 0);
    abi::emit_load_temporary_stack_slot(e, scratch, ACTIVATION);
    abi::emit_store_reg_to_symbol(e, scratch, "_exc_call_frame_top", 0);
    abi::emit_temporary_stack_address(e, a0, 0);
    abi::emit_call_label(e, "__rt_warning_cleanup");
    e.label("__rt_warning_done");
    volatile_registers(e, true);
    if arm {
        e.instruction("ldr x30, [sp, #1016]");                                  // restore linkage without clobbering the producer's saved x9
        e.instruction("ldr x29, [sp, #1008]");                                  // reload the caller frame pointer from the fixed footer
        e.instruction("add sp, sp, #1024");                                     // release the frame while preserving every volatile register
    } else {
        abi::emit_frame_restore(e, FRAME);
    }
    e.instruction("ret");                                                       // preserve the legacy warning producer's live registers
    // Conditional branches stay inside this helper's Mach-O atom. Only the
    // unconditional jump crosses to the allocator's shared recovery entry.
    e.label("__rt_warning_allocation_failed");
    abi::emit_jump(e, "__rt_heap_allocation_failed");
    emit_cleanup(e);
    super::arrays::emit_native_frame_owners(e, "__rt_gc_warning_frame_owners", &[ARGS, RESULT]);
    emit_reset(e);
}

/// Records the diagnostic for `error_get_last()`.
///
/// Reached only on php-src's default path (no handler, a mask that excludes the level, or a
/// handler that returned `false`), and before `error_reporting` and `@` are read, because
/// `php_error_cb` stores the last error ahead of both. The message is the one a handler
/// receives: without the level prefix, the location suffix and the line terminator.
fn emit_record_last_error(e: &mut Emitter) {
    let arm = e.target.arch == Arch::AArch64;
    let scratch = if arm { "x10" } else { "r10" };
    abi::emit_load_symbol_to_reg(e, scratch, "_rt_diag_warning_message_len", 0);
    ins(e, "cbnz x10, __rt_warning_record_length_ready", "test r10, r10");
    if !arm {
        e.instruction("jnz __rt_warning_record_length_ready");                  // keep the length recorded before the location suffix
    }
    abi::emit_load_temporary_stack_slot(e, scratch, LENGTH);
    e.label("__rt_warning_record_length_ready");
    arg(e, 1, BUFFER);
    abi::emit_load_temporary_stack_slot(e, if arm { "x11" } else { "r11" }, PREFIX);
    ins(e, "add x1, x1, x11", "add rsi, r11");
    ins(e, "sub x2, x10, x11", "mov rdx, r10");
    if !arm {
        e.instruction("sub rdx, r11");                                          // drop the level prefix from the recorded length
    }
    ins(e, "cbz x2, __rt_warning_record_message_ready", "test rdx, rdx");
    if !arm {
        e.instruction("jz __rt_warning_record_message_ready");                  // an empty message has no terminator to strip
    }
    ins(e, "add x11, x1, x2", "lea r11, [rsi + rdx]");
    ins(e, "ldrb w11, [x11, #-1]", "movzx r11d, BYTE PTR [r11 - 1]");
    ins(e, "cmp w11, #10", "cmp r11d, 10");
    ins(e, "b.ne __rt_warning_record_message_ready", "jne __rt_warning_record_message_ready");
    ins(e, "sub x2, x2, #1", "sub rdx, 1");
    e.label("__rt_warning_record_message_ready");
    arg(e, 0, LEVEL);
    for (index, symbol) in [(3, "_php_diagnostic_file"), (4, "_php_diagnostic_file_len"), (5, "_php_diagnostic_line")] {
        abi::emit_load_symbol_to_reg(e, abi::int_arg_reg_name(e.target, index), symbol, 0);
    }
    abi::emit_call_label(e, "__rt_last_error_record");
}

/// Writes one static diagnostic fragment through the target's diagnostic ABI.
fn emit_diag_static(e: &mut Emitter, symbol: &str, len: usize) {
    match e.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(e, "x1", symbol);
            abi::emit_load_int_immediate(e, "x2", len as i64);
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(e, "rdi", symbol);
            abi::emit_load_int_immediate(e, "rsi", len as i64);
        }
    }
    abi::emit_call_label(e, "__rt_diag_write_raw");
}

/// Builds the four handler arguments with copied strings and owned boxed cells.
fn emit_arguments(e: &mut Emitter) {
    let arm = e.target.arch == Arch::AArch64;
    let result = abi::int_result_reg(e);
    let scratch = if arm { "x10" } else { "r10" };
    for (index, value) in [(0, 4), (1, 8)] {
        abi::emit_load_int_immediate(e, abi::int_arg_reg_name(e.target, index), value);
    }
    abi::emit_call_label(e, "__rt_array_new");
    crate::codegen_support::emit_array_value_type_stamp(e, result, &PhpType::Mixed);
    save(e, ARRAY);
    for index in 0..4 {
        match index {
            0 => {
                abi::emit_load_temporary_stack_slot(e, result, LEVEL);
                emit_box_current_value_as_mixed(e, &PhpType::Int);
            }
            1 => {
                let (ptr, len) = abi::string_result_regs(e);
                abi::emit_load_temporary_stack_slot(e, ptr, BUFFER);
                // A producer may append ` in <file> on line <n>` for the default output.
                // PHP's error handler receives the message alone, so prefer the length the
                // producer recorded before appending that suffix; otherwise use the whole
                // buffered diagnostic.
                abi::emit_load_symbol_to_reg(e, scratch, "_rt_diag_warning_message_len", 0);
                ins(e, "cbnz x10, __rt_warning_message_length_ready", "test r10, r10");
                if !arm { e.instruction("jnz __rt_warning_message_length_ready"); } // keep a recorded message length
                abi::emit_load_temporary_stack_slot(e, scratch, LENGTH);
                e.label("__rt_warning_message_length_ready");
                abi::emit_reg_move(e, len, scratch);
                abi::emit_load_temporary_stack_slot(e, scratch, PREFIX);
                ins(e, "add x1, x1, x10", "add rax, r10");
                ins(e, "sub x2, x2, x10", "sub rdx, r10");
                ins(e, "cbz x2, __rt_warning_message_ready", "test rdx, rdx");
                if !arm {
                    e.instruction("jz __rt_warning_message_ready");             // an empty message has no terminal byte to strip
                }
                ins(e, "add x10, x1, x2", "lea r10, [rax + rdx]");
                ins(e, "ldrb w10, [x10, #-1]", "movzx r10d, BYTE PTR [r10 - 1]");
                ins(e, "cmp w10, #10", "cmp r10d, 10");
                ins(e, "b.ne __rt_warning_message_ready", "jne __rt_warning_message_ready");
                ins(e, "sub x2, x2, #1", "sub rdx, 1");
                e.label("__rt_warning_message_ready");
                emit_box_current_value_as_mixed(e, &PhpType::Str);
            }
            2 => {
                let (ptr, len) = abi::string_result_regs(e);
                abi::emit_load_symbol_to_reg(e, ptr, "_php_diagnostic_file", 0);
                abi::emit_load_symbol_to_reg(e, len, "_php_diagnostic_file_len", 0);
                emit_box_current_value_as_mixed(e, &PhpType::Str);
            }
            _ => {
                abi::emit_load_symbol_to_reg(e, result, "_php_diagnostic_line", 0);
                emit_box_current_value_as_mixed(e, &PhpType::Int);
            }
        }
        abi::emit_load_temporary_stack_slot(e, scratch, ARRAY);
        abi::emit_store_to_address(e, result, scratch, 24 + index * 8);
    }
    abi::emit_load_temporary_stack_slot(e, result, ARRAY);
    abi::emit_load_int_immediate(e, scratch, 4);
    abi::emit_store_to_address(e, scratch, result, 0);
    emit_box_current_owned_value_as_mixed(e, &PhpType::Array(Box::new(PhpType::Mixed)));
    save(e, ARGS);
}

/// Publishes an owning cleanup activation before entering arbitrary user code.
fn emit_activation(e: &mut Emitter) {
    let scratch = if e.target.arch == Arch::AArch64 { "x10" } else { "r10" };
    abi::emit_load_symbol_to_reg(e, scratch, "_exc_call_frame_top", 0);
    abi::emit_store_to_sp(e, scratch, ACTIVATION);
    abi::emit_symbol_address(e, scratch, "__rt_warning_cleanup");
    abi::emit_store_to_sp(e, scratch, ACTIVATION + 8);
    abi::emit_temporary_stack_address(e, scratch, 0);
    abi::emit_store_to_sp(e, scratch, ACTIVATION + 16);
    abi::emit_load_int_immediate(e, scratch, 0);
    abi::emit_store_to_sp(e, scratch, ACTIVATION + 24);
    abi::emit_store_to_sp(e, scratch, ACTIVATION + 32);
    abi::emit_symbol_address(e, scratch, "__rt_gc_warning_frame_owners");
    abi::emit_store_to_sp(e, scratch, ACTIVATION + 40);
    abi::emit_temporary_stack_address(e, scratch, ACTIVATION);
    abi::emit_store_reg_to_symbol(e, scratch, "_exc_call_frame_top", 0);
}

/// Releases the detached warning buffer and any constructed callback/result boxes.
fn emit_cleanup(e: &mut Emitter) {
    let a0 = abi::int_arg_reg_name(e.target, 0);
    let result = abi::int_result_reg(e);
    e.label_global("__rt_warning_cleanup");
    abi::emit_frame_prologue(e, 32);
    abi::emit_store_to_sp(e, a0, 0);
    for (offset, helper) in [(ARGS, "__rt_decref_mixed"), (RESULT, "__rt_decref_mixed")] {
        abi::emit_load_temporary_stack_slot(e, result, 0);
        let record = if e.target.arch == Arch::AArch64 { "x10" } else { "r10" };
        abi::emit_reg_move(e, record, result);
        abi::emit_load_from_address(e, result, record, offset);
        abi::emit_load_int_immediate(e, if e.target.arch == Arch::AArch64 { "x11" } else { "r11" }, 0);
        abi::emit_store_to_address(e, if e.target.arch == Arch::AArch64 { "x11" } else { "r11" }, record, offset);
        abi::emit_call_label(e, helper);
    }
    abi::emit_load_temporary_stack_slot(e, a0, 0);
    abi::emit_load_from_address(e, a0, a0, BUFFER);
    abi::emit_call_label(e, &e.target.extern_symbol("free"));
    abi::emit_frame_restore(e, 32);
    e.instruction("ret");                                                       // release warning-owned state on normal return and native unwind
}

/// Discards incomplete diagnostic fragments at request/process teardown.
fn emit_reset(e: &mut Emitter) {
    e.label_global("__rt_diag_reset");
    abi::emit_frame_prologue(e, 16);
    let a0 = abi::int_arg_reg_name(e.target, 0);
    abi::emit_load_symbol_to_reg(e, a0, "_rt_diag_pending_ptr", 0);
    abi::emit_call_label(e, &e.target.extern_symbol("free"));
    abi::emit_store_zero_to_symbol(e, "_rt_diag_pending_ptr", 0);
    abi::emit_store_zero_to_symbol(e, "_rt_diag_pending_len", 0);
    abi::emit_frame_restore(e, 16);
    e.instruction("ret");                                                       // never join warning fragments from distinct web requests
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// All supported targets emit the owning dispatcher, full register saves, and mangled libc calls.
    #[test]
    fn warning_dispatch_emits_every_supported_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_warning_dispatch(&mut emitter);
            let asm = emitter.output();
            for symbol in ["__rt_diag_warning:", "__rt_diag_warning_fragment:", "__rt_warning_append:", "__rt_warning_cleanup:", "__rt_diag_reset:", "__rt_error_handler_invoke"] {
                assert!(asm.contains(symbol), "{target:?}: {symbol}");
            }
            assert!(asm.contains(&target.extern_symbol("realloc")), "{target:?}");
            assert!(!asm.contains(".globl __rt_warning_append"), "{target:?}: continuation is not a call entry");
            assert!(!asm.contains(".text.__rt_warning_append"), "{target:?}: continuation must inherit its frame");
            assert!(asm.contains(if target.arch == Arch::AArch64 { "str q31" } else { "movdqu XMMWORD PTR" }), "{target:?}");
            assert!(asm.contains("__rt_warning_allocation_failed:"), "{target:?}");
            assert!(asm.contains(if target.arch == Arch::AArch64 {
                "b __rt_heap_allocation_failed"
            } else {
                "jmp __rt_heap_allocation_failed"
            }), "{target:?}");
            assert!(!asm.contains("__rt_heap_exhausted"), "{target:?}: allocator-local label escaped");
        }
    }
}
