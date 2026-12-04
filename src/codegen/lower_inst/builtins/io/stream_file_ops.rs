//! Purpose:
//! Stream close, read, write, formatted IO, and CSV calls.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;
use crate::codegen_support::fd_tables::{self, FdTable};

/// Lowers `fclose(stream)` after validating and unboxing the stream handle.
pub(crate) fn lower_fclose(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fclose", 1)?;
    let stream = expect_operand(inst, 0)?;
    let captured = capture_resource_box_for_release(ctx, stream)?;
    load_stream_fd_to_result(ctx, stream, "fclose")?;
    let blocked = ctx.next_label("fclose_active_callback");
    let allowed = ctx.next_label("fclose_allowed");
    let done = ctx.next_label("fclose_callback_check_done");
    elephc_memoir::buffers::wrapper_handle_owners::emit_branch_if_manual_close_blocked(
        ctx.emitter, &blocked, &allowed,
    );
    ctx.emitter.label(&allowed);
    apply_resource_release_sentinel(ctx, captured);
    emit_close_loaded_stream_fd(ctx);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&blocked);
    if captured {
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    }
    crate::codegen::lower_inst::runtime_class_messages::emit_static_diagnostic(
        ctx, "Warning: fclose(): cannot close the provided stream, as it must not be manually closed\n", true,
    );
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Emits the same descriptor teardown for explicit fclose and application last-owner cleanup.
fn emit_close_loaded_stream_fd(ctx: &mut FunctionContext<'_>) {
    let success_label = ctx.next_label("fclose_ok");
    let done_label = ctx.next_label("fclose_done");
    let user_wrapper_label = ctx.next_label("fclose_user_wrapper");
    let phar_label = ctx.next_label("fclose_phar");
    let not_phar_label = ctx.next_label("fclose_not_phar");
    let after_dispatch_label = ctx.next_label("fclose_after_dispatch");
    let native_close_label = ctx.next_label("fclose_native_close");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov w9, #0x5000");                         // low half of the phar-write descriptor base 0x50000000
            ctx.emitter.instruction("lsl w9, w9, #16");                         // form the phar-write synthetic descriptor base
            ctx.emitter.instruction("cmp x0, x9");                              // is the descriptor below the phar-write range?
            ctx.emitter.instruction(&format!("b.lt {}", not_phar_label));       // below the PHAR range: continue with normal dispatch
            ctx.emitter.instruction("add x10, x9, #32");                        // upper bound for the 32 buffered PHAR write descriptors
            ctx.emitter.instruction("cmp x0, x10");                             // is this inside the phar-write descriptor range?
            ctx.emitter.instruction(&format!("b.lt {}", phar_label));           // finalize phar writes instead of closing a real fd
            ctx.emitter.label(&not_phar_label);
            ctx.emitter.instruction("mov w9, #0x4000");                         // materialize the high half of USER_WRAPPER_FD_BASE
            ctx.emitter.instruction("lsl w9, w9, #16");                         // form the synthetic wrapper fd base 0x40000000
            ctx.emitter.instruction("cmp x0, x9");                              // test whether this is a userspace-wrapper stream
            ctx.emitter.instruction(&format!("b.ge {}", user_wrapper_label));   // dispatch synthetic handles without indexing fd tables
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r9d, 0x50000000");                     // materialize the phar-write synthetic descriptor base
            ctx.emitter.instruction("cmp rax, r9");                             // is the descriptor below the phar-write range?
            ctx.emitter.instruction(&format!("jl {}", not_phar_label));         // below the PHAR range: continue with normal dispatch
            ctx.emitter.instruction("lea r10, [r9 + 32]");                      // upper bound for the 32 buffered PHAR write descriptors
            ctx.emitter.instruction("cmp rax, r10");                            // is this inside the phar-write descriptor range?
            ctx.emitter.instruction(&format!("jl {}", phar_label));             // finalize phar writes instead of closing a real fd
            ctx.emitter.label(&not_phar_label);
            ctx.emitter.instruction("mov r9d, 0x40000000");                     // materialize USER_WRAPPER_FD_BASE for synthetic handles
            ctx.emitter.instruction("cmp rax, r9");                             // test whether this is a userspace-wrapper stream
            ctx.emitter.instruction(&format!("jge {}", user_wrapper_label));    // dispatch synthetic handles without indexing fd tables
        }
    }
    // -- drop buffered filtered bytes first: nothing below may skip it by throwing --
    if matches!(ctx.emitter.target.arch, Arch::X86_64) {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the descriptor to the read-ahead release helper
    }
    abi::emit_call_label(ctx.emitter, "__rt_ra_release");                       // free buffered filtered bytes; the fd comes back in the result register
    emit_zlib_flush_on_close_for_current_fd(ctx);
    emit_bz2_flush_on_close_for_current_fd(ctx);
    emit_iconv_flush_on_close_for_current_fd(ctx);
    emit_tls_session_teardown_for_current_fd(ctx);
    if ctx.module.web_application { retire_fd_metadata(ctx); }
    emit_forget_stream_origin(ctx);
    if matches!(ctx.emitter.target.arch, Arch::X86_64) {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the descriptor to the user-filter teardown helper
    }
    abi::emit_call_label(ctx.emitter, "__rt_user_filter_close_fd");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::ReadFilters, "x0", "x9", "x10");
            ctx.emitter.instruction("strb wzr, [x9]");                          // clear any read filter before the descriptor can be reused
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::WriteFilters, "x0", "x9", "x10");
            ctx.emitter.instruction("strb wzr, [x9]");                          // clear any write filter before the descriptor can be reused
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::EofFlags, "x0", "x9", "x10");
            ctx.emitter.instruction("strb wzr, [x9]");                          // the next stream on this fd number must not inherit EOF
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::ChunkSize, "x0", "x9", "x10");
            ctx.emitter.instruction("str xzr, [x9]");                           // nor this stream's configured chunk size
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::PhpWrapperFds, "x0", "x9", "x10");
            ctx.emitter.instruction("strb wzr, [x9]");                          // nor its php:// wrapper (non-greedy read) marker
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::DirHandles, "x0", "x9", "x10");
            ctx.emitter.instruction("ldr x9, [x9]");                            // DIR* recorded by opendir() for this fd, if any
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::GlobHandles, "x0", "x11", "x12");
            ctx.emitter.instruction("ldr x11, [x11]");                          // glob:// state recorded for this fd, if any
            ctx.emitter.instruction("orr x9, x9, x11");                         // is this a directory handle of either kind?
            ctx.emitter.instruction(&format!("cbz x9, {}", native_close_label)); // no: close the plain descriptor
            abi::emit_call_label(ctx.emitter, "__rt_closedir");                 // close it as closedir() does, clearing its table entry
            ctx.emitter.instruction("mov x0, #1");                              // the directory handle is closed
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the plain close of a descriptor closedir() released
            ctx.emitter.label(&native_close_label);
            ctx.emitter.syscall(6);
            ctx.emitter.instruction("cmp x0, #0");                              // test whether close() reported success
            ctx.emitter.instruction(&format!("b.eq {}", success_label));        // branch to the true result when the stream closed cleanly
            ctx.emitter.instruction("mov x0, #0");                              // return false when the stream close failed
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the success result on the failure path
            ctx.emitter.label(&success_label);
            ctx.emitter.instruction("mov x0, #1");                              // return true when the stream close succeeded
        }
        Arch::X86_64 => {
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::ReadFilters, "rax", "r9", "r10");
            ctx.emitter.instruction("mov BYTE PTR [r9], 0");                    // clear any read filter before the descriptor can be reused
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::WriteFilters, "rax", "r9", "r10");
            ctx.emitter.instruction("mov BYTE PTR [r9], 0");                    // clear any write filter before the descriptor can be reused
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::EofFlags, "rax", "r9", "r10");
            ctx.emitter.instruction("mov BYTE PTR [r9], 0");                    // the next stream on this fd number must not inherit EOF
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::ChunkSize, "rax", "r9", "r10");
            ctx.emitter.instruction("mov QWORD PTR [r9], 0");                   // nor this stream's configured chunk size
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::PhpWrapperFds, "rax", "r9", "r10");
            ctx.emitter.instruction("mov BYTE PTR [r9], 0");                    // nor its php:// wrapper (non-greedy read) marker
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::DirHandles, "rax", "r9", "r10");
            ctx.emitter.instruction("mov r9, QWORD PTR [r9]");                  // DIR* recorded by opendir() for this fd, if any
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::GlobHandles, "rax", "r11", "r10");
            ctx.emitter.instruction("or r9, QWORD PTR [r11]");                  // or the glob:// state recorded for this fd
            ctx.emitter.instruction(&format!("jz {}", native_close_label));     // neither: close the plain descriptor
            ctx.emitter.instruction("mov rdi, rax");                            // pass the directory descriptor to closedir
            abi::emit_call_label(ctx.emitter, "__rt_closedir");                 // close it as closedir() does, clearing its table entry
            ctx.emitter.instruction("mov rax, 1");                              // the directory handle is closed
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the plain close of a descriptor closedir() released
            ctx.emitter.label(&native_close_label);
            ctx.emitter.instruction("mov rdi, rax");                            // pass the stream fd to libc close()
            ctx.emitter.instruction("call close");                              // close the requested stream descriptor
            ctx.emitter.instruction("cmp rax, 0");                              // test whether close() reported success
            ctx.emitter.instruction(&format!("je {}", success_label));          // branch to the true result when the stream closed cleanly
            ctx.emitter.instruction("xor eax, eax");                            // return false when the stream close failed
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the success result on the failure path
            ctx.emitter.label(&success_label);
            ctx.emitter.instruction("mov rax, 1");                              // return true when the stream close succeeded
        }
    }
    ctx.emitter.label(&done_label);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", after_dispatch_label));    // skip synthetic close handlers after the native fd path
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", after_dispatch_label));  // skip synthetic close handlers after the native fd path
        }
    }
    ctx.emitter.label(&user_wrapper_label);
    if matches!(ctx.emitter.target.arch, Arch::X86_64) {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the synthetic wrapper descriptor to the close helper
    }
    abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_fclose");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", after_dispatch_label));    // skip phar finalization after wrapper close dispatch
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", after_dispatch_label));  // skip phar finalization after wrapper close dispatch
        }
    }
    ctx.emitter.label(&phar_label);
    if matches!(ctx.emitter.target.arch, Arch::X86_64) {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the PHAR write descriptor to the finalizer
    }
    abi::emit_call_label(ctx.emitter, "__rt_phar_write_finalize");
    ctx.emitter.label(&after_dispatch_label);
}

/// Clears `_stream_origin[fd]` for the descriptor in the result register on every build.
///
/// `retire_fd_metadata()` runs only for web applications, but a CLI program reuses
/// descriptor numbers too: without this, the next socket, pipe or `php://` duplicate that
/// receives a closed `php://memory`/`php://temp` descriptor number would report
/// `MEMORY`/`TEMP` from `stream_get_meta_data()`.
fn emit_forget_stream_origin(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::StreamOrigin, "x0", "x9", "x10");
            ctx.emitter.instruction("strb wzr, [x9]");                          // forget the php:// origin before the fd number is reused
        }
        Arch::X86_64 => {
            fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::StreamOrigin, "rax", "r9", "r10");
            ctx.emitter.instruction("mov BYTE PTR [r9], 0");                    // forget the php:// origin before the fd number is reused
        }
    }
}

/// Detaches descriptor metadata before a user filter close hook can throw.
fn retire_fd_metadata(ctx: &mut FunctionContext<'_>) {
    // -- retire the independently persisted connection host while preserving the descriptor --
    let fd = abi::int_result_reg(ctx.emitter);
    let arm = ctx.emitter.target.arch == Arch::AArch64;
    let (base, scratch) = if arm { ("x9", "x10") } else { ("r9", "r10") };
    abi::emit_push_reg(ctx.emitter, fd);
    fd_tables::emit_fd_slot_address(ctx.emitter, FdTable::ConnectHost, fd, base, scratch);
    abi::emit_load_from_address(ctx.emitter, fd, base, 0);
    abi::emit_store_zero_to_address(ctx.emitter, base, 0);
    abi::emit_store_zero_to_address(ctx.emitter, base, 8);
    abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    abi::emit_pop_reg(ctx.emitter, fd);
    // -- clear scalar state before the operating system can reuse the descriptor number --
    for table in [
        FdTable::ReadFilters,
        FdTable::WriteFilters,
        FdTable::EofFlags,
        FdTable::ChunkSize,
        FdTable::PhpWrapperFds,
        FdTable::StreamOrigin,
    ] {
        fd_tables::emit_fd_slot_address(ctx.emitter, table, fd, base, scratch);
        if table == FdTable::ChunkSize {
            ctx.emitter.instruction(if arm { "str xzr, [x9]" } else { "mov QWORD PTR [r9], 0" }); // retire the stream's configured chunk size
        } else {
            ctx.emitter.instruction(if arm { "strb wzr, [x9]" } else { "mov BYTE PTR [r9], 0" }); // retire filter IDs, EOF, php:// wrapper and origin state with this descriptor
        }
    }
}

/// Publishes an assembly-only callback so implicit close never enters PHP through a Rust frame.
pub(crate) fn emit_application_stream_closer(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.label_global(crate::codegen_support::runtime::data::WEB_STREAM_CLOSE_ENTRY);
    abi::emit_frame_prologue(ctx.emitter, 16);
    emit_close_loaded_stream_fd(ctx);
    abi::emit_frame_restore(ctx.emitter, 16);
    abi::emit_return(ctx.emitter);
}

/// Lowers `fread(stream, length)` using the shared runtime file-read helper.
pub(crate) fn lower_fread(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fread", 2)?;
    let stream = expect_operand(inst, 0)?;
    let length = expect_operand(inst, 1)?;
    load_stream_fd_to_result(ctx, stream, "fread")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    // The length resolves like any other integer operand, so a runtime `mixed`/`union`
    // value (an untyped callback parameter minus 10, say) is unboxed through
    // `__rt_mixed_cast_int` instead of failing the compile.
    crate::codegen::lower_inst::call_operands::resolve_int_operand_to_result(
        ctx,
        length,
        "fread length",
    )?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x1, x0");                              // pass the requested byte count to the fread runtime helper
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rsi, rax");                            // pass the requested byte count to the fread runtime helper
            abi::emit_pop_reg(ctx.emitter, "rdi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fread");
    store_if_result(ctx, inst)
}

/// Lowers `fwrite(stream, data)` and boxes a byte count or PHP `false` on error.
pub(crate) fn lower_fwrite(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fwrite", 2)?;
    let stream = expect_operand(inst, 0)?;
    let data = expect_operand(inst, 1)?;
    load_stream_fd_to_result(ctx, stream, "fwrite")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg(ctx.emitter, "x0");
            load_string_to_result(ctx, data, "fwrite data")?;
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_fwrite");
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, "rax");
            load_string_to_result(ctx, data, "fwrite data")?;
            abi::emit_pop_reg(ctx.emitter, "rdi");
            ctx.emitter.instruction("mov rsi, rax");                            // pass the string pointer to the runtime fwrite helper
            abi::emit_call_label(ctx.emitter, "__rt_fwrite");
        }
    }
    emit_write_failure_notice(ctx, "fwrite");
    box_negative_int_or_false_result(ctx, "fwrite");
    store_if_result(ctx, inst)
}

/// Emits PHP's "Write of N bytes failed" notice when `__rt_fwrite` returned a negative
/// result, preserving that result in the integer result register.
///
/// The runtime helper reports only failures of a raw descriptor write (it reads the errno
/// `__rt_fwrite`/`__rt_fputcsv` recorded). User-wrapper, phar, TLS, and zlib/bzip2/iconv
/// filter-helper failures record no errno and stay silent, as do `EAGAIN` and `EINTR`.
pub(super) fn emit_write_failure_notice(ctx: &mut FunctionContext<'_>, name: &str) {
    let ok_label = ctx.next_label(&format!("{name}_write_ok"));
    let (label, len) = ctx.data.add_string(name.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // did the stream write fail?
            ctx.emitter.instruction(&format!("b.ge {}", ok_label));             // no: keep the byte count without a notice
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_symbol_address(ctx.emitter, "x0", &label);
            ctx.emitter.instruction(&format!("mov x1, #{}", len));              // byte length of the PHP function name
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // did the stream write fail?
            ctx.emitter.instruction(&format!("jns {}", ok_label));              // no: keep the byte count without a notice
            abi::emit_push_reg(ctx.emitter, "rax");
            abi::emit_symbol_address(ctx.emitter, "rdi", &label);
            ctx.emitter.instruction(&format!("mov esi, {}", len));              // byte length of the PHP function name
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_write_notice");
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    ctx.emitter.label(&ok_label);
}

/// Lowers `fprintf(stream, format, values...)` as `sprintf()` plus stream write.
pub(crate) fn lower_fprintf(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fprintf", 2, usize::MAX)?;
    let stream = expect_operand(inst, 0)?;
    let format = expect_operand(inst, 1)?;
    let spec_cats = super::super::strings::sprintf_spec_cats_for_format(ctx, format)?;
    load_stream_fd_to_result(ctx, stream, "fprintf")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    for index in (2..inst.operands.len()).rev() {
        let value = expect_operand(inst, index)?;
        let spec_cat = spec_cats.get(index - 2).copied();
        super::super::strings::pack_sprintf_like_arg(ctx, value, spec_cat, "fprintf")?;
    }
    load_string_to_result(ctx, format, "fprintf format")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(
                &format!("mov x0, #{}", inst.operands.len() - 2)
            );                                                                  // pass the number of packed fprintf operands
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdi", (inst.operands.len() - 2) as i64);
        }
    }
    let context_arg = match ctx.emitter.target.arch {
        Arch::AArch64 => 3,
        Arch::X86_64 => 1,
    };
    super::super::strings::load_optional_sprintf_eval_context(ctx, context_arg)?;
    abi::emit_call_label(ctx.emitter, "__rt_sprintf");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_push_reg(ctx.emitter, "x2");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rsi, rax");                            // pass the formatted string pointer to fwrite
            abi::emit_pop_reg(ctx.emitter, "rdi");
            abi::emit_push_reg(ctx.emitter, "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fwrite");
    emit_write_failure_notice(ctx, "fprintf");
    // PHP's fprintf() returns the formatted length whatever the write reported.
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    store_if_result(ctx, inst)
}

/// Lowers `vfprintf(stream, format, values)` through `__rt_vsprintf` then fwrite.
pub(crate) fn lower_vfprintf(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "vfprintf", 3)?;
    let stream = expect_operand(inst, 0)?;
    let format = expect_operand(inst, 1)?;
    let values = expect_operand(inst, 2)?;
    load_stream_fd_to_result(ctx, stream, "vfprintf")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #32");                         // reserve fd and format scratch storage
            ctx.emitter.instruction("str x0, [sp, #0]");                        // save the descriptor across formatting
            load_string_to_result(ctx, format, "vfprintf format")?;
            ctx.emitter.instruction("stp x1, x2, [sp, #8]");                    // save the format pointer and length
            ctx.load_value_to_result(values)?;
            ctx.emitter.instruction("ldp x1, x2, [sp, #8]");                    // restore the format pointer and length
            super::super::strings::load_optional_sprintf_eval_context(ctx, 3)?;
            abi::emit_call_label(ctx.emitter, "__rt_vsprintf");
            ctx.emitter.instruction("ldr x0, [sp, #0]");                        // reload the destination descriptor
            ctx.emitter.instruction("str x2, [sp, #24]");                       // keep the formatted length: PHP returns it whatever the write reports
            abi::emit_call_label(ctx.emitter, "__rt_fwrite");
            emit_write_failure_notice(ctx, "vfprintf");
            ctx.emitter.instruction("ldr x0, [sp, #24]");                       // return the formatted length
            ctx.emitter.instruction("add sp, sp, #32");                         // release vfprintf scratch storage
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 32");                             // reserve fd and format scratch storage
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // save the descriptor across formatting
            load_string_to_result(ctx, format, "vfprintf format")?;
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rax");            // save the format pointer
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rdx");           // save the format byte length
            ctx.load_value_to_result(values)?;
            ctx.emitter.instruction("mov rdi, rax");                            // pass the values array to vsprintf
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 8]");            // restore the format pointer
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 16]");           // restore the format byte length
            super::super::strings::load_optional_sprintf_eval_context(ctx, 1)?;
            abi::emit_call_label(ctx.emitter, "__rt_vsprintf");
            ctx.emitter.instruction("mov rsi, rax");                            // pass the formatted string pointer to fwrite
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp]");                // reload the destination descriptor
            ctx.emitter.instruction("mov QWORD PTR [rsp + 24], rdx");           // keep the formatted length: PHP returns it whatever the write reports
            abi::emit_call_label(ctx.emitter, "__rt_fwrite");
            emit_write_failure_notice(ctx, "vfprintf");
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 24]");           // return the formatted length
            ctx.emitter.instruction("add rsp, 32");                             // release vfprintf scratch storage
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `fscanf(stream, format)` through `__rt_fgets` and `__rt_sscanf`.
pub(crate) fn lower_fscanf(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fscanf", 2, usize::MAX)?;
    let stream = expect_operand(inst, 0)?;
    let format = expect_operand(inst, 1)?;
    load_stream_fd_to_result(ctx, stream, "fscanf")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_call_label(ctx.emitter, "__rt_fgets");
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            load_string_to_result(ctx, format, "fscanf format")?;
            ctx.emitter.instruction("mov x3, x1");                              // pass the format pointer as the secondary string argument
            ctx.emitter.instruction("mov x4, x2");                              // pass the format length as the secondary string argument
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the descriptor to fgets
            abi::emit_call_label(ctx.emitter, "__rt_fgets");
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            load_string_to_result(ctx, format, "fscanf format")?;
            ctx.emitter.instruction("mov rdi, rax");                            // pass the format pointer as the secondary string argument
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the format length as the secondary string argument
            abi::emit_pop_reg_pair(ctx.emitter, "rax", "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_sscanf");
    store_if_result(ctx, inst)
}

/// Lowers `fgets(stream)` through the shared line-read runtime helper.
pub(crate) fn lower_fgets(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fgets", 1)?;
    let stream = expect_operand(inst, 0)?;
    load_stream_fd_to_result(ctx, stream, "fgets")?;
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the stream fd to the x86_64 fgets runtime helper
    }
    abi::emit_call_label(ctx.emitter, "__rt_fgets");
    box_stream_string_or_false_on_empty_result(ctx, "fgets");
    store_if_result(ctx, inst)
}

/// Lowers `fgetc(stream)` and boxes the one-byte string or PHP false result.
pub(crate) fn lower_fgetc(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fgetc", 1)?;
    let stream = expect_operand(inst, 0)?;
    load_stream_fd_to_result(ctx, stream, "fgetc")?;
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the stream fd to the x86_64 fgetc runtime helper
    }
    abi::emit_call_label(ctx.emitter, "__rt_fgetc");
    box_stream_string_or_false_on_empty_result(ctx, "fgetc");
    store_if_result(ctx, inst)
}

/// Lowers `fpassthru(stream)` through the remaining-bytes stream runtime helper.
pub(crate) fn lower_fpassthru(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fpassthru", 1)?;
    let stream = expect_operand(inst, 0)?;
    load_stream_fd_to_result(ctx, stream, "fpassthru")?;
    emit_fpassthru_dispatch(ctx);
    store_if_result(ctx, inst)
}
