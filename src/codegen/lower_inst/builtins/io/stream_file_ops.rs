//! Purpose:
//! Stream close, read, write, formatted IO, and CSV calls.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

/// Lowers `fclose(stream)` after validating and unboxing the stream handle.
pub(crate) fn lower_fclose(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fclose", 1)?;
    let stream = expect_operand(inst, 0)?;
    let success_label = ctx.next_label("fclose_ok");
    let done_label = ctx.next_label("fclose_done");
    let user_wrapper_label = ctx.next_label("fclose_user_wrapper");
    let phar_label = ctx.next_label("fclose_phar");
    let not_phar_label = ctx.next_label("fclose_not_phar");
    let after_dispatch_label = ctx.next_label("fclose_after_dispatch");
    let not_popen_label = ctx.next_label("fclose_not_popen");
    // php REFUSES to close a stream from inside its own filter callback: the chain is running a
    // node whose `php_user_filter` instance must outlive the call, so closing would release it
    // mid-dispatch. MEASURED on `php -n` 8.5.6: `fclose($this->stream)` warns, answers false, and
    // leaves the stream open. The handle the running dispatch belongs to is published in
    // `_user_filter_current_stream`, so closing a DIFFERENT stream from a filter still works.
    let fclose_allowed = ctx.next_label("fclose_allowed");
    let fclose_refused = ctx.next_label("fclose_refused");
    load_stream_handle_to_result(ctx, stream, "fclose")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x9", "_user_filter_current_stream");
            ctx.emitter.instruction("ldr x9, [x9]");                            // the handle a filter is running for
            ctx.emitter.instruction(&format!("cbz x9, {fclose_allowed}"));      // no dispatch in flight
            ctx.emitter.instruction("cmp x0, x9");                              // is THIS the stream being filtered?
            ctx.emitter.instruction(&format!("b.ne {fclose_allowed}"));         // branch to {fclose_allowed}
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r9", "_user_filter_current_stream");
            ctx.emitter.instruction("mov r9, QWORD PTR [r9]");                  // move the value
            ctx.emitter.instruction("test r9, r9");                             // test the flag or mask
            ctx.emitter.instruction(&format!("jz {fclose_allowed}"));           // branch to {fclose_allowed}
            ctx.emitter.instruction("cmp rax, r9");                             // compare against the expected value
            ctx.emitter.instruction(&format!("jne {fclose_allowed}"));          // branch to {fclose_allowed}
        }
    }
    crate::codegen::lower_inst::runtime_class_messages::emit_static_diagnostic(
        ctx,
        "Warning: fclose(): cannot close the provided stream, as it must not be manually closed\n",
        true,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("mov x0, #0"),                 // php answers false
        Arch::X86_64 => ctx.emitter.instruction("xor eax, eax"),                // apply the arithmetic operation
    }
    // Straight to the result store: the refused close must not run `finish_stream_close`, which
    // would publish the exact-once Closing transition for a stream that stays open.
    abi::emit_jump(ctx.emitter, &fclose_refused);
    ctx.emitter.label(&fclose_allowed);
    begin_stream_close_from_result_handle(ctx, "fclose");
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // php gives every attached filter one last `filter(..., $closing = true)` call before
            // the stream goes away, and a filter that answered PSFS_FEED_ME until then has been
            // ACCUMULATING: that dispatch is the only chance its bytes have to reach the file.
            // It runs BEFORE the teardown below, which detaches the chains it has to walk.
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // the handle the closing flush walks
            abi::emit_call_label(ctx.emitter, "__rt_stream_write_chain_close_flush");
            // `tmpfile()` owns the file its URI names and php removes it on close. This route
            // closes the descriptor ITSELF further down, so the backend-close path — which every
            // other destruction goes through, including the shutdown at exit — never sees it.
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // the handle that may own a file
            abi::emit_call_label(ctx.emitter, "__rt_stream_unlink_if_owned");
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // resolve the opaque handle while preserving its descriptor
            abi::emit_call_label(ctx.emitter, "__rt_stream_state");
            // Publish the flush debt HERE, where the handle is still reachable: by the userspace
            // dispatch below, only the descriptor is left in a register.
            let debt_read = ctx.next_label("fclose_flush_debt");
            ctx.emitter.instruction("mov x9, #0");                              // no state: nothing is owed
            ctx.emitter.instruction(&format!("cbz x0, {}", debt_read));         // branch when the value is zero
            ctx.emitter.instruction(&format!("ldr x9, [x0, #{}]", crate::codegen_support::runtime::resources::layout::STREAM_WRITTEN_SINCE_FLUSH_OFFSET)); // load the field
            ctx.emitter.label(&debt_read);
            abi::emit_symbol_address(ctx.emitter, "x10", "_uw_pending_flush");
            ctx.emitter.instruction("str x9, [x10]");                           // move the value
            // PHP invalidates attached filter resources at fclose(), not when the
            // last reference to the stream goes away, so the chains are closed here
            // as well as from the state destructor.
            ctx.emitter.instruction("stp x0, x1, [sp, #-16]!");                 // preserve the resolved state across the teardown call
            abi::emit_call_label(ctx.emitter, "__rt_stream_close_filter_chains");
            ctx.emitter.instruction("ldp x0, x1, [sp], #16");                   // restore the resolved state
            ctx.emitter.instruction(&format!("cbz x0, {}", not_popen_label));   // retain defensive descriptor cleanup if state vanished
            ctx.emitter.instruction(&format!(
                "ldr x9, [x0, #{}]", STREAM_BACKEND_KIND_OFFSET
            ));                                                                 // select cleanup from the authoritative StreamState backend
            ctx.emitter.instruction(&format!("cmp x9, #{}", STREAM_BACKEND_POPEN)); // is this stream owned by libc popen?
            ctx.emitter.instruction(&format!("b.ne {}", not_popen_label));      // ordinary streams retain their existing flush and close path
            ctx.emitter.instruction(&format!(
                "ldr x10, [x0, #{}]", STREAM_BACKEND_AUX_OFFSET
            ));                                                                 // load the owning FILE* independently of the reusable fd
            ctx.emitter.instruction(&format!(
                "str xzr, [x0, #{}]", STREAM_BACKEND_AUX_OFFSET
            ));                                                                 // detach process ownership before re-entrant libc cleanup
            ctx.emitter.instruction("mov x0, x10");                             // pass the owning FILE* to pclose
            abi::emit_call_label(ctx.emitter, "__rt_pclose");
            ctx.emitter.instruction("cmn x0, #1");                              // did pclose report its -1 failure sentinel?
            ctx.emitter.instruction("cset x0, ne");                             // fclose(process pipe) returns a PHP boolean
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.instruction(&format!("b {}", after_dispatch_label));    // skip descriptor-only cleanup after pclose
            ctx.emitter.label(&not_popen_label);
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            // See the AArch64 counterpart: php's closing flush must run before the teardown
            // below detaches the very chains it walks.
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");           // the handle the closing flush walks
            abi::emit_call_label(ctx.emitter, "__rt_stream_write_chain_close_flush");
            // See the AArch64 counterpart: this route closes its own descriptor.
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");           // the handle that may own a file
            abi::emit_call_label(ctx.emitter, "__rt_stream_unlink_if_owned");
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");           // resolve the opaque handle while preserving its descriptor
            abi::emit_call_label(ctx.emitter, "__rt_stream_state");
            // See the AArch64 arm: publish the flush debt while the handle is still reachable.
            let debt_read = ctx.next_label("fclose_flush_debt");
            ctx.emitter.instruction("xor r9d, r9d");                            // no state: nothing is owed
            ctx.emitter.instruction("test rax, rax");                           // test the flag or mask
            ctx.emitter.instruction(&format!("jz {}", debt_read));              // branch to {}
            ctx.emitter.instruction(&format!("mov r9, QWORD PTR [rax + {}]", crate::codegen_support::runtime::resources::layout::STREAM_WRITTEN_SINCE_FLUSH_OFFSET)); // move the value
            ctx.emitter.label(&debt_read);
            abi::emit_symbol_address(ctx.emitter, "r10", "_uw_pending_flush");
            ctx.emitter.instruction("mov QWORD PTR [r10], r9");                 // move the value
            // PHP invalidates attached filter resources at fclose(), not when the
            // last reference to the stream goes away, so the chains are closed here
            // as well as from the state destructor.
            // `emit_push_reg` reserves a full 16-byte slot, so the teardown call still enters
            // with the SysV 16-byte alignment. A bare `push rax` left it 8 bytes off for every
            // `fclose()`, and the chain teardown reaches user `onClose()` code and libc.
            abi::emit_push_reg(ctx.emitter, "rax");                             // preserve the resolved state across the teardown call
            ctx.emitter.instruction("mov rdi, rax");                            // move the value
            abi::emit_call_label(ctx.emitter, "__rt_stream_close_filter_chains");
            abi::emit_pop_reg(ctx.emitter, "rax");                              // restore the resolved state
            ctx.emitter.instruction("test rax, rax");                           // did the Closing StreamState resolve?
            ctx.emitter.instruction(&format!("jz {}", not_popen_label));        // retain defensive descriptor cleanup if state vanished
            ctx.emitter.instruction(&format!(
                "mov r9, QWORD PTR [rax + {}]", STREAM_BACKEND_KIND_OFFSET
            ));                                                                 // select cleanup from the authoritative StreamState backend
            ctx.emitter.instruction(&format!("cmp r9, {}", STREAM_BACKEND_POPEN)); // is this stream owned by libc popen?
            ctx.emitter.instruction(&format!("jne {}", not_popen_label));       // ordinary streams retain their existing flush and close path
            ctx.emitter.instruction(&format!(
                "mov rdi, QWORD PTR [rax + {}]", STREAM_BACKEND_AUX_OFFSET
            ));                                                                 // load the owning FILE* independently of the reusable fd
            ctx.emitter.instruction(&format!(
                "mov QWORD PTR [rax + {}], 0", STREAM_BACKEND_AUX_OFFSET
            ));                                                                 // detach process ownership before re-entrant libc cleanup
            abi::emit_call_label(ctx.emitter, "__rt_pclose");
            ctx.emitter.instruction("cmp eax, -1");                             // did pclose report its failure sentinel?
            ctx.emitter.instruction("setne al");                                // fclose(process pipe) returns a PHP boolean
            ctx.emitter.instruction("movzx eax, al");                           // widen the strict boolean close result
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.instruction(&format!("jmp {}", after_dispatch_label));  // skip descriptor-only cleanup after pclose
            ctx.emitter.label(&not_popen_label);
            abi::emit_pop_reg(ctx.emitter, "rax");
        }
    }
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
    emit_zlib_flush_on_close_for_current_fd(ctx);
    emit_bz2_flush_on_close_for_current_fd(ctx);
    emit_iconv_flush_on_close_for_current_fd(ctx);
    emit_tls_session_teardown_for_handle(ctx, 0);
    if matches!(ctx.emitter.target.arch, Arch::X86_64) {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the descriptor to the user-filter teardown helper
    }
    abi::emit_call_label(ctx.emitter, "__rt_user_filter_release_fd");
    // The filter tables are growable, two bytes per descriptor. Address them through the
    // shared helper so a high descriptor still resolves to a slot instead of being skipped.
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            crate::codegen_support::fd_tables::emit_fd_slot_address(
                ctx.emitter, crate::codegen_support::fd_tables::FdTable::ReadFilters, "x0", "x9", "x10",
            );
            ctx.emitter.instruction("strb wzr, [x9]");                          // clear read filter slot 0 before reuse
            ctx.emitter.instruction("strb wzr, [x9, #1]");                      // and slot 1
            crate::codegen_support::fd_tables::emit_fd_slot_address(
                ctx.emitter, crate::codegen_support::fd_tables::FdTable::WriteFilters, "x0", "x9", "x10",
            );
            ctx.emitter.instruction("strb wzr, [x9]");                          // clear write filter slot 0 before reuse
            ctx.emitter.instruction("strb wzr, [x9, #1]");                      // and slot 1
        }
        Arch::X86_64 => {
            crate::codegen_support::fd_tables::emit_fd_slot_address(
                ctx.emitter, crate::codegen_support::fd_tables::FdTable::ReadFilters, "rax", "r9", "r10",
            );
            ctx.emitter.instruction("mov BYTE PTR [r9], 0");                    // clear read filter slot 0 before reuse
            ctx.emitter.instruction("mov BYTE PTR [r9 + 1], 0");                // and slot 1
            crate::codegen_support::fd_tables::emit_fd_slot_address(
                ctx.emitter, crate::codegen_support::fd_tables::FdTable::WriteFilters, "rax", "r9", "r10",
            );
            ctx.emitter.instruction("mov BYTE PTR [r9], 0");                    // clear write filter slot 0 before reuse
            ctx.emitter.instruction("mov BYTE PTR [r9 + 1], 0");                // and slot 1
        }
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // A non-blocking `stream_socket_enable_crypto()` that answered 0 left the bridge
            // owning a duplicated socket and an unfinished handshake, keyed by this descriptor.
            // Reusing the number for a new socket would RESUME that old handshake, so retire it
            // before the kernel can hand the number out again.
            let no_pending_tls = ctx.next_label("fclose_no_pending_tls");
            abi::emit_symbol_address(ctx.emitter, "x9", "_elephc_tls_abandon_pending_fd_fn");
            ctx.emitter.instruction("ldr x9, [x9]");                            // published abandon entry, 0 without TLS
            ctx.emitter.instruction(&format!("cbz x9, {no_pending_tls}"));      // no TLS bridge: nothing can be pending
            ctx.emitter.instruction("stp x0, xzr, [sp, #-16]!");                // preserve the descriptor across the call
            ctx.emitter.instruction("blr x9");                                  // drop the duplicated session and its socket
            ctx.emitter.instruction("ldp x0, xzr, [sp], #16");                  // restore the descriptor
            ctx.emitter.label(&no_pending_tls);
            ctx.emitter.syscall(6);
            ctx.emitter.instruction("cmp x0, #0");                              // test whether close() reported success
            ctx.emitter.instruction(&format!("b.eq {}", success_label));        // branch to the true result when the stream closed cleanly
            ctx.emitter.instruction("mov x0, #0");                              // return false when the stream close failed
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the success result on the failure path
            ctx.emitter.label(&success_label);
            ctx.emitter.instruction("mov x0, #1");                              // return true when the stream closed successfully
        }
        Arch::X86_64 => {
            // See the AArch64 arm: retire the bridge-owned pending handshake for this descriptor.
            let no_pending_tls = ctx.next_label("fclose_no_pending_tls_x");
            abi::emit_load_symbol_to_reg(ctx.emitter, "r9", "_elephc_tls_abandon_pending_fd_fn", 0);
            ctx.emitter.instruction("test r9, r9");                             // is the TLS bridge linked?
            ctx.emitter.instruction(&format!("jz {no_pending_tls}"));           // no bridge: nothing can be pending
            abi::emit_push_reg(ctx.emitter, "rax");                             // preserve the descriptor across the call
            ctx.emitter.instruction("mov rdi, rax");                            // the descriptor whose handshake is abandoned
            ctx.emitter.instruction("call r9");                                 // drop the duplicated session and its socket
            abi::emit_pop_reg(ctx.emitter, "rax");                              // restore the descriptor
            ctx.emitter.label(&no_pending_tls);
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
    finish_stream_close(ctx);
    // A throwing onClose() is deferred by the filter release so the descriptor and stream state
    // are gone before the throwable escapes; this is the point php lets it out.
    abi::emit_call_label(ctx.emitter, "__rt_user_filter_rethrow_pending");
    ctx.emitter.label(&fclose_refused);
    store_if_result(ctx, inst)
}

/// Lowers `fread(stream, length)` using the shared runtime file-read helper.
/// php-src's verbatim `ValueError` wording for `fread()` with a non-positive `$length`.
const FREAD_NON_POSITIVE_LENGTH_MESSAGE: &str =
    "fread(): Argument #2 ($length) must be greater than 0";

/// Lowers `fread()` with its required length and boxes the bytes or PHP's false result.
pub(crate) fn lower_fread(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fread", 2)?;
    let stream = expect_operand(inst, 0)?;
    let length = expect_operand(inst, 1)?;
    load_open_stream_handle_to_result(ctx, stream, "fread")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    // The length resolves like any other integer operand, so a runtime `mixed`/`union`
    // value (the hash prelude's `$_want`, an untyped callback parameter minus 10) is unboxed
    // through `__rt_mixed_cast_int` instead of failing the compile.
    crate::codegen::lower_inst::call_operands::resolve_int_operand_to_result(
        ctx,
        length,
        "fread length",
    )?;
    let length_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x1, x0");                              // pass the requested byte count to the fread runtime helper
            abi::emit_pop_reg(ctx.emitter, "x0");
            "x1"
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rsi, rax");                            // pass the requested byte count to the fread runtime helper
            abi::emit_pop_reg(ctx.emitter, "rdi");
            "rsi"
        }
    };
    // php-src rejects zero and negatives outright, before it reads anything. elephc accepted
    // both and answered "", which reads as a legitimate empty result.
    super::super::exceptions::emit_value_error_unless(
        ctx,
        super::super::exceptions::ValueGuard::SignedAtLeast(length_reg, 1),
        FREAD_NON_POSITIVE_LENGTH_MESSAGE,
    );
    abi::emit_call_label(ctx.emitter, "__rt_fread");
    // php-src advances a userspace wrapper's position by whatever the read moved, and reports
    // THAT from ftell() — it never asks the wrapper. See __rt_stream_wrapper_pos.
    emit_advance_wrapper_position(ctx, stream, "fread")?;
    // An exhausted stream answers "" and a FAILED read answers false, so emptiness cannot
    // decide this: the helper reports which one it was in x0/rcx.
    box_stream_string_or_false_on_unconsumed_result(ctx, "fread");
    store_if_result(ctx, inst)
}

/// Moves a userspace wrapper's PHP-side position by the bytes a read just produced.
///
/// php-src keeps `stream->position` for these streams itself and advances it on every read and
/// write; `stream_tell` is consulted only from inside the seek op. Doing the same here is what
/// lets `ftell()` answer 7 after seven bytes rather than whatever the wrapper's own
/// `stream_tell()` chooses to return. The helper is a no-op for a stream with no state, and the
/// field it moves is read only on the wrapper path, so a file stream is unaffected.
pub(super) fn emit_advance_wrapper_position(
    ctx: &mut FunctionContext<'_>,
    stream: ValueId,
    name: &str,
) -> Result<()> {
    match ctx.emitter.target.arch {
        // The result travels on an explicit frame rather than in a scratch register: materializing
        // the handle clobbers the ones a caller would reach for, which showed up as a position
        // advanced by the handle instead of by the bytes read.
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #32");                         // adjust the value
            ctx.emitter.instruction("stp x1, x2, [sp, #0]");                    // the string pair the caller is owed
            ctx.emitter.instruction("str x0, [sp, #16]");                       // and the success flag beside it
            load_stream_handle_to_result(ctx, stream, name)?;
            ctx.emitter.instruction("ldr x1, [sp, #8]");                        // the bytes this read produced
            abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_pos_advance");
            ctx.emitter.instruction("ldp x1, x2, [sp, #0]");                    // restore the saved pair
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // load the field
            ctx.emitter.instruction("add sp, sp, #32");                         // compute the address or sum
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 32");                             // adjust the value
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // the string pair the caller is owed
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // move the value
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rcx");           // and the success flag beside it
            load_stream_handle_to_result(ctx, stream, name)?;
            ctx.emitter.instruction("mov rdi, rax");                            // move the value
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");            // the bytes this read produced
            abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_pos_advance");
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // move the value
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // move the value
            ctx.emitter.instruction("mov rcx, QWORD PTR [rsp + 16]");           // move the value
            ctx.emitter.instruction("add rsp, 32");                             // compute the address or sum
        }
    }
    Ok(())
}

/// Advances a userspace wrapper's position by the byte count a WRITE just returned.
///
/// The sibling above does the same for a read, whose result is a string pair. A write answers a
/// COUNT in the int-result register, and answers a NEGATIVE one when it failed — which must move
/// nothing, exactly as php leaves the position alone when `stream_write` reports failure.
///
/// Like its sibling, the count travels on an explicit frame: materializing the handle clobbers the
/// register it would otherwise sit in, and the position would then advance by the handle.
pub(super) fn emit_advance_wrapper_position_by_written(
    ctx: &mut FunctionContext<'_>,
    stream: ValueId,
    name: &str,
) -> Result<()> {
    let skip = ctx.next_label("wrapper_pos_write_failed");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #16");                         // adjust the value
            ctx.emitter.instruction("str x0, [sp, #0]");                        // the byte count the caller is owed
            load_stream_handle_to_result(ctx, stream, name)?;
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // the bytes this write produced
            ctx.emitter.instruction("cmp x1, #0");                              // a failed write moves nothing
            ctx.emitter.instruction(&format!("b.lt {}", skip));                 // branch to {}
            abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_pos_advance");
            ctx.emitter.label(&skip);
            ctx.emitter.instruction("ldr x0, [sp, #0]");                        // load the field
            ctx.emitter.instruction("add sp, sp, #16");                         // compute the address or sum
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 16");                             // adjust the value
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // the byte count the caller is owed
            load_stream_handle_to_result(ctx, stream, name)?;
            ctx.emitter.instruction("mov rdi, rax");                            // move the value
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp]");                // the bytes this write produced
            ctx.emitter.instruction("cmp rsi, 0");                              // a failed write moves nothing
            ctx.emitter.instruction(&format!("jl {}", skip));                   // branch to {}
            abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_pos_advance");
            ctx.emitter.label(&skip);
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");                // move the value
            ctx.emitter.instruction("add rsp, 16");                             // compute the address or sum
        }
    }
    Ok(())
}

/// Lowers `fwrite(stream, data, length?)` and boxes a byte count or PHP `false` on error.
///
/// php's third argument caps the write at `max(0, min($length, strlen($data)))` bytes and is
/// NOT an error when non-positive: `fwrite($h, "hello", 0)` and `fwrite($h, "hello", -1)` both
/// write nothing and answer `0`. `__rt_fwrite_filtered(stream, ptr, len)` already takes the byte
/// count in its own register, so the cap is a clamp on that register rather than a truncated
/// copy — which also keeps an attached write filter seeing exactly the bytes php gives it
/// (`fwrite($h, "abcdef", 4)` through `string.toupper` yields `ABCD`, not `ABCDEF`).
pub(crate) fn lower_fwrite(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count_between(inst, "fwrite", 2, 3)?;
    let stream = expect_operand(inst, 0)?;
    let data = expect_operand(inst, 1)?;
    // An explicit `null` is php's "no cap", the same as omitting the argument, and it carries no
    // integer to resolve — so it is settled here rather than materialised and clamped.
    let length = match inst.operands.get(2).copied() {
        Some(operand)
            if !matches!(
                ctx.value_php_type(operand)?.codegen_repr(),
                PhpType::Void | PhpType::Never
            ) =>
        {
            Some(operand)
        }
        _ => None,
    };
    load_open_stream_handle_to_result(ctx, stream, "fwrite")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg(ctx.emitter, "x0");
            load_string_to_result(ctx, data, "fwrite data")?;
            if let Some(length) = length {
                // The string view lives in x1/x2 and `$length` is evaluated after it, in source
                // order, through a resolver that may call out and clobber both.
                ctx.emitter.instruction("stp x1, x2, [sp, #-16]!");             // spill the string pointer and byte length
                resolve_nullable_int_operand_to_result(ctx, length, "fwrite length")?;
                ctx.emitter.instruction("ldp x1, x2, [sp], #16");               // restore the string pointer and byte length
                ctx.emitter.instruction("cmp x0, #0");                          // a negative cap writes nothing
                ctx.emitter.instruction("csel x0, xzr, x0, lt");                // clamp it up to zero
                ctx.emitter.instruction("cmp x0, x2");                          // is the cap shorter than the data?
                ctx.emitter.instruction("csel x2, x0, x2, lt");                 // write min(cap, strlen($data)) bytes
            }
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_fwrite_filtered");
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, "rax");
            load_string_to_result(ctx, data, "fwrite data")?;
            if let Some(length) = length {
                ctx.emitter.instruction("push rax");                            // spill the string pointer
                ctx.emitter.instruction("push rdx");                            // and its byte length
                resolve_nullable_int_operand_to_result(ctx, length, "fwrite length")?;
                ctx.emitter.instruction("mov rcx, rax");                        // hold the requested cap
                ctx.emitter.instruction("pop rdx");                             // restore the byte length
                ctx.emitter.instruction("pop rax");                             // restore the string pointer
                ctx.emitter.instruction("xor r8d, r8d");                        // a negative cap writes nothing
                ctx.emitter.instruction("cmp rcx, 0");                          // compare against the expected value
                ctx.emitter.instruction("cmovl rcx, r8");                       // clamp it up to zero
                ctx.emitter.instruction("cmp rcx, rdx");                        // is the cap shorter than the data?
                ctx.emitter.instruction("cmovl rdx, rcx");                      // write min(cap, strlen($data)) bytes
            }
            abi::emit_pop_reg(ctx.emitter, "rdi");
            ctx.emitter.instruction("mov rsi, rax");                            // pass the string pointer to the runtime fwrite helper
            abi::emit_call_label(ctx.emitter, "__rt_fwrite_filtered");
        }
    }
    // php advances the position it keeps for a userspace stream by what the write moved; ftell()
    // reports THAT and never asks the wrapper. Every read path already did this.
    emit_advance_wrapper_position_by_written(ctx, stream, "fwrite")?;
    box_negative_int_or_false_result(ctx, "fwrite");
    store_if_result(ctx, inst)
}

/// Lowers `fprintf(stream, format, values...)` as `sprintf()` plus stream write.
pub(crate) fn lower_fprintf(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fprintf", 2, usize::MAX)?;
    let stream = expect_operand(inst, 0)?;
    let format = expect_operand(inst, 1)?;
    let spec_cats = super::super::strings::sprintf_spec_cats_for_format(ctx, format)?;
    load_open_stream_handle_to_result(ctx, stream, "fprintf")?;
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
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rsi, rax");                            // pass the formatted string pointer to fwrite
            abi::emit_pop_reg(ctx.emitter, "rdi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fwrite_filtered");
    store_if_result(ctx, inst)
}

/// Lowers `vfprintf(stream, format, values)` through `__rt_vsprintf` then fwrite.
pub(crate) fn lower_vfprintf(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "vfprintf", 3)?;
    let stream = expect_operand(inst, 0)?;
    let format = expect_operand(inst, 1)?;
    let values = expect_operand(inst, 2)?;
    load_open_stream_handle_to_result(ctx, stream, "vfprintf")?;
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
            abi::emit_call_label(ctx.emitter, "__rt_fwrite_filtered");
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
            abi::emit_call_label(ctx.emitter, "__rt_fwrite_filtered");
            ctx.emitter.instruction("add rsp, 32");                             // release vfprintf scratch storage
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `fgets(stream)` through the shared line-read runtime helper.
/// php-src's verbatim `ValueError` wording for `fgets()` with a non-positive `$length`.
const FGETS_NON_POSITIVE_LENGTH_MESSAGE: &str =
    "fgets(): Argument #2 ($length) must be greater than 0";

/// Lowers `fgets()` with an optional length bound and boxes the line or false result.
pub(crate) fn lower_fgets(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count_between(inst, "fgets", 1, 2)?;
    let stream = expect_operand(inst, 0)?;
    // PHP's optional `$length` bounds the line at `$length - 1` bytes. Zero means unbounded here,
    // which is what an omitted argument resolves to, so the helper needs no separate flag.
    match inst.operands.get(1).copied() {
        None => {
            load_open_stream_handle_to_result(ctx, stream, "fgets")?;
            match ctx.emitter.target.arch {
                Arch::AArch64 => ctx.emitter.instruction("mov x1, #0"),         // no bound
                Arch::X86_64 => {
                    ctx.emitter.instruction("mov rdi, rax");                    // the opaque stream handle
                    ctx.emitter.instruction("xor esi, esi");                    // no bound
                }
            }
        }
        Some(length) => {
            resolve_nullable_int_operand_to_result(ctx, length, "fgets length")?;
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            load_open_stream_handle_to_result(ctx, stream, "fgets")?;
            let bound_reg = match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    abi::emit_pop_reg(ctx.emitter, "x1");                        // the requested bound
                    "x1"
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("mov rdi, rax");                    // the opaque stream handle
                    abi::emit_pop_reg(ctx.emitter, "rsi");                       // the requested bound
                    "rsi"
                }
            };
            // A null `$length` is php's "no bound", which is the helper's zero — and must reach
            // it WITHOUT passing through the guard below, whose zero is the rejected case. The
            // sentinel only appears when the argument arrived as a boxed null.
            let unbounded = ctx.next_label("fgets_unbounded");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    abi::emit_load_int_immediate(ctx.emitter, "x9", NULL_SENTINEL);
                    ctx.emitter.instruction(&format!("cmp {}, x9", bound_reg)); // was the length null?
                    ctx.emitter.instruction(&format!("b.ne {}", unbounded));    // a real length still faces the guard
                    ctx.emitter.instruction(&format!("mov {}, #0", bound_reg)); // null → the helper's unbounded read
                }
                Arch::X86_64 => {
                    abi::emit_load_int_immediate(ctx.emitter, "r10", NULL_SENTINEL);
                    ctx.emitter.instruction(&format!("cmp {}, r10", bound_reg)); // was the length null?
                    ctx.emitter.instruction(&format!("jne {}", unbounded));     // a real length still faces the guard
                    ctx.emitter.instruction(&format!("xor {}, {}", bound_reg, bound_reg)); // null → unbounded
                }
            }
            let bounded = ctx.next_label("fgets_bounded");
            match ctx.emitter.target.arch {
                Arch::AArch64 => ctx.emitter.instruction(&format!("b {}", bounded)), // branch to {}
                Arch::X86_64 => ctx.emitter.instruction(&format!("jmp {}", bounded)), // branch to {}
            }
            ctx.emitter.label(&unbounded);
            // Zero is what an omitted argument means to the helper, so a caller-supplied zero
            // must never reach it. php-src rejects zero and negatives outright.
            super::super::exceptions::emit_value_error_unless(
                ctx,
                super::super::exceptions::ValueGuard::SignedAtLeast(bound_reg, 1),
                FGETS_NON_POSITIVE_LENGTH_MESSAGE,
            );
            ctx.emitter.label(&bounded);
        }
    }
    with_read_fn_name(ctx, "fgets", |ctx| {
        abi::emit_call_label(ctx.emitter, "__rt_fgets");
        Ok(())
    })?;
    emit_advance_wrapper_position(ctx, stream, "fgets")?;
    box_stream_string_or_false_on_empty_result(ctx, "fgets");
    store_if_result(ctx, inst)
}

/// Names the php function a failed read belongs to, for the length of one runtime call.
///
/// php reports `Notice: fgets(): Read of 8192 bytes failed with errno=9 …` naming the function
/// the USER called, and `fgets()` and `fgetc()` both reach `__rt_fread` through helpers of their
/// own. The runtime reads the name out of `_io_fail_fn_ptr`, where zero stands for `fread` on the read side and `fwrite` on the write side, so
/// only a builtin that is NOT fread writes anything — and it clears it again so a later plain
/// `fread()` cannot inherit the name.
pub(super) fn with_read_fn_name<F>(ctx: &mut FunctionContext<'_>, name: &str, emit_call: F) -> Result<()>
where
    F: FnOnce(&mut FunctionContext<'_>) -> Result<()>,
{
    let (symbol, len) = ctx.data.add_string(name.as_bytes());
    crate::codegen_support::runtime::io::emit_announce_read_fn_name(ctx.emitter, &symbol, len);
    emit_call(ctx)?;
    crate::codegen_support::runtime::io::emit_clear_read_fn_name(ctx.emitter);
    Ok(())
}

/// Lowers `fgetc(stream)` and boxes the one-byte string or PHP false result.
pub(crate) fn lower_fgetc(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fgetc", 1)?;
    let stream = expect_operand(inst, 0)?;
    load_open_stream_handle_to_result(ctx, stream, "fgetc")?;
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the opaque stream handle to the x86_64 fgetc helper
    }
    with_read_fn_name(ctx, "fgetc", |ctx| {
        abi::emit_call_label(ctx.emitter, "__rt_fgetc");
        Ok(())
    })?;
    emit_advance_wrapper_position(ctx, stream, "fgetc")?;
    box_stream_string_or_false_on_empty_result(ctx, "fgetc");
    store_if_result(ctx, inst)
}

/// One CSV control argument, as the three CSV builtins each spell it.
///
/// php-src validates every one of them BEFORE it reads a byte: a separator or enclosure has to
/// be exactly one character, an escape has to be empty or one character, and anything else is a
/// catchable `ValueError` naming that function's own argument position. elephc used to take the
/// first byte and drop the rest in silence, so `fgetcsv($h, 0, "::")` quietly parsed on `:`.
struct CsvControl {
    /// Operand index of this control in the lowered instruction.
    operand: usize,
    /// Byte handed to the runtime when the argument is ABSENT.
    ///
    /// The runtime reads a zero separator/enclosure as "use my default" and a zero escape as
    /// RFC 4180 doubling mode, which is what php reaches through an EMPTY `$escape` — never
    /// through an omitted one. The default therefore has to be spelled out here.
    default: u8,
    /// Context string for the string-load diagnostic.
    context: &'static str,
    /// php-src's `Argument #N` position for this function.
    position: usize,
    /// The php parameter name, without its `$`.
    parameter: &'static str,
    /// Whether an EMPTY string is accepted (true only for `$escape`).
    empty_allowed: bool,
}

/// Materializes the three CSV control bytes on the stack, in `separator, enclosure, escape`
/// order, rejecting any that is not the single character php-src requires.
///
/// Each byte is pushed as it is produced; the packing step that follows pops them in reverse.
fn emit_csv_control_bytes(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    function: &str,
    controls: &[CsvControl; 3],
) -> Result<()> {
    let arch = ctx.emitter.target.arch;
    for control in controls {
        if inst.operands.len() > control.operand {
            let value = expect_operand(inst, control.operand)?;
            load_string_to_result(ctx, value, control.context)?;
            // The length is still in the string ABI's second register, which is exactly what
            // php-src measures: it counts CHARACTERS, so a two-byte separator and an empty one
            // are the same rejection. `$escape` alone accepts the empty string, because that is
            // how a caller asks for RFC 4180 doubling.
            let (minimum, message) = if control.empty_allowed {
                (
                    0,
                    format!(
                        "{function}(): Argument #{} (${}) must be empty or a single character",
                        control.position, control.parameter
                    ),
                )
            } else {
                (
                    1,
                    format!(
                        "{function}(): Argument #{} (${}) must be a single character",
                        control.position, control.parameter
                    ),
                )
            };
            let length_reg = abi::string_result_regs(ctx.emitter).1;
            super::super::exceptions::emit_value_error_unless(
                ctx,
                super::super::exceptions::ValueGuard::SignedInRange(length_reg, minimum, 1),
                &message,
            );
            let empty_label = ctx.next_label("csv_empty");
            let done_label = ctx.next_label("csv_done");
            match arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cbz x2, {}", empty_label)); // only `$escape` can still be empty here
                    ctx.emitter.instruction("ldrb w0, [x1]");                   // load first byte of the CSV delimiter string
                    ctx.emitter.instruction(&format!("b {}", done_label));      // skip the empty-string fallback
                    ctx.emitter.label(&empty_label);
                    ctx.emitter.instruction("mov w0, #256");                    // 256 = php's no-escape marker: never matches a byte
                    ctx.emitter.label(&done_label);
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("test rdx, rdx");                   // only `$escape` can still be empty here
                    ctx.emitter.instruction(&format!("jz {}", empty_label));    // branch if string is empty
                    ctx.emitter.instruction("movzx eax, BYTE PTR [rax]");       // load first byte of the CSV delimiter string
                    ctx.emitter.instruction(&format!("jmp {}", done_label));    // skip the empty-string fallback
                    ctx.emitter.label(&empty_label);
                    ctx.emitter.instruction("mov eax, 256");                    // 256 = php's no-escape marker: never matches a byte
                    ctx.emitter.label(&done_label);
                }
            }
        } else {
            match arch {
                Arch::AArch64 => {
                    ctx.emitter
                        .instruction(&format!("mov w0, #{}", control.default)); // use default CSV delimiter byte
                }
                Arch::X86_64 => {
                    ctx.emitter
                        .instruction(&format!("mov eax, {}", control.default)); // use default CSV delimiter byte
                }
            }
        }
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));        // save extracted delimiter byte
    }
    Ok(())
}

/// The `fgetcsv()` and `fputcsv()` control arguments — both name them `#3`, `#4` and `#5`.
const STREAM_CSV_CONTROLS: [CsvControl; 3] = [
    CsvControl { operand: 2, default: b',', context: "csv separator", position: 3, parameter: "separator", empty_allowed: false },
    CsvControl { operand: 3, default: b'"', context: "csv enclosure", position: 4, parameter: "enclosure", empty_allowed: false },
    CsvControl { operand: 4, default: b'\\', context: "csv escape", position: 5, parameter: "escape", empty_allowed: true },
];

/// The `str_getcsv()` control arguments, one position earlier: it has no `$length`.
const STRING_CSV_CONTROLS: [CsvControl; 3] = [
    CsvControl { operand: 1, default: b',', context: "str_getcsv separator", position: 2, parameter: "separator", empty_allowed: false },
    CsvControl { operand: 2, default: b'"', context: "str_getcsv enclosure", position: 3, parameter: "enclosure", empty_allowed: false },
    CsvControl { operand: 3, default: b'\\', context: "str_getcsv escape", position: 4, parameter: "escape", empty_allowed: true },
];

/// Lowers `fgetcsv(stream, length?, separator?, enclosure?, escape?)` through the CSV row
/// runtime helper, passing separator/enclosure/escape as a packed `csv_opts` word.
/// Resolves `fgetcsv()`'s `$length` into the runtime's first-line bound, in the result register.
///
/// php-src refuses a negative length with a `ValueError`, reads without limit for `0` or `null`,
/// and otherwise reads the FIRST physical line into a `$length + 1` buffer — at most `$length`
/// bytes, the rest staying in the stream for the next call. Quoted continuation lines are read
/// whole. `__rt_fgets` takes php's `fgets()` bound, which reads `bound - 1` bytes, hence `+ 1`.
fn emit_fgetcsv_line_bound(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    let Some(length) = inst.operands.get(1).copied() else {
        abi::emit_load_int_immediate(ctx.emitter, result, 0);
        return Ok(());
    };
    resolve_nullable_int_operand_to_result(ctx, length, "fgetcsv length")?;
    let checked = ctx.next_label("fgetcsv_bound_checked");
    let done = ctx.next_label("fgetcsv_bound_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x9", NULL_SENTINEL);
            ctx.emitter.instruction("cmp x0, x9");                              // was the length null?
            ctx.emitter.instruction(&format!("b.ne {}", checked));              // a real length faces the guard
            ctx.emitter.instruction("mov x0, #0");                              // null is php's unbounded read
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the guard for null
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "r10", NULL_SENTINEL);
            ctx.emitter.instruction("cmp rax, r10");                            // was the length null?
            ctx.emitter.instruction(&format!("jne {}", checked));               // a real length faces the guard
            ctx.emitter.instruction("xor eax, eax");                            // null is php's unbounded read
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the guard for null
        }
    }
    ctx.emitter.label(&checked);
    super::super::exceptions::emit_value_error_unless(
        ctx,
        super::super::exceptions::ValueGuard::SignedAtLeast(result, 0),
        "fgetcsv(): Argument #2 ($length) must be between 0 and 9223372036854775806",
    );
    // php-src rejects `PHP_INT_MAX` too: it reads into a `$length + 1` buffer, so the bound must
    // leave room for that + 1 without wrapping (file.c: `len > ZEND_LONG_MAX - 1`).
    super::super::exceptions::emit_value_error_unless(
        ctx,
        super::super::exceptions::ValueGuard::SignedAtMost(result, i64::MAX - 1),
        "fgetcsv(): Argument #2 ($length) must be between 0 and 9223372036854775806",
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {}", done));              // zero stays the unbounded read
            ctx.emitter.instruction("add x0, x0, #1");                          // fgets reads bound - 1 bytes; php reads $length
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // is the length zero?
            ctx.emitter.instruction(&format!("jz {}", done));                   // zero stays the unbounded read
            ctx.emitter.instruction("add rax, 1");                              // fgets reads bound - 1 bytes; php reads $length
        }
    }
    ctx.emitter.label(&done);
    Ok(())
}

pub(crate) fn lower_fgetcsv(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fgetcsv", 1, 5)?;
    let stream = expect_operand(inst, 0)?;
    let arch = ctx.emitter.target.arch;

    // php-src validates `$separator`, `$enclosure` and `$escape` BEFORE `$length` (file.c parses
    // every control, and raises the `$escape` deprecation, ahead of the length range check), so a
    // call with both a bad control and a bad length must report the control.
    emit_csv_control_bytes(ctx, inst, "fgetcsv", &STREAM_CSV_CONTROLS)?;
    emit_csv_escape_deprecation(ctx, inst, "fgetcsv", 4);

    emit_fgetcsv_line_bound(ctx, inst)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));            // save the first-line bound above the controls
    load_open_stream_handle_to_result(ctx, stream, "fgetcsv")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));            // save the opaque stream handle on stack

    // -- pack csv_opts = (esc << 16) | (enc << 8) | sep --
    match arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x0");                                // the opaque stream handle
            abi::emit_pop_reg(ctx.emitter, "x2");                                // the first-line bound
            abi::emit_pop_reg(ctx.emitter, "x1");                                // escape byte
            ctx.emitter.instruction("lsl x1, x1, #16");                         // shift escape to bits 16..23
            abi::emit_pop_reg(ctx.emitter, "x9");                                // enclosure byte
            ctx.emitter.instruction("orr x1, x1, x9, lsl #8");                  // include enclosure in csv_opts
            abi::emit_pop_reg(ctx.emitter, "x9");                                // separator byte
            ctx.emitter.instruction("orr x1, x1, x9");                          // complete csv_opts in x1
        }
        Arch::X86_64 => {
            abi::emit_pop_reg(ctx.emitter, "rdi");                               // the opaque stream handle
            abi::emit_pop_reg(ctx.emitter, "rdx");                               // the first-line bound
            abi::emit_pop_reg(ctx.emitter, "rsi");                               // escape byte
            ctx.emitter.instruction("shl rsi, 16");                             // shift escape to bits 16..23
            abi::emit_pop_reg(ctx.emitter, "rax");                               // enclosure byte
            ctx.emitter.instruction("shl rax, 8");                              // shift enclosure to bits 8..15
            ctx.emitter.instruction("or rsi, rax");                             // include enclosure in csv_opts
            abi::emit_pop_reg(ctx.emitter, "rax");                               // separator byte
            ctx.emitter.instruction("or rsi, rax");                             // complete csv_opts in rsi
        }
    }
    with_read_fn_name(ctx, "fgetcsv", |ctx| {
        abi::emit_call_label(ctx.emitter, "__rt_fgetcsv");                       // call the CSV row parser runtime
        Ok(())
    })?;
    if arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // 0 (EOF), 1 (blank record), or the parsed row
    }
    // php-src splits "no line at all" from "a line with no fields": the first is `false`, the
    // second is `php_bc_fgetcsv_empty_line()` — `[null]`. This helper keeps the EOF null pointer
    // for the boxer below and turns the blank sentinel into that `[null]`, widening every other
    // row to boxed Mixed cells so the null is representable at all.
    abi::emit_call_label(ctx.emitter, "__rt_fgetcsv_row_to_mixed");
    // The OWNED boxer, as scandir/glob/file use: every non-null answer here is a FRESHLY created
    // array — the widened row, or the substituted `[null]` — so the box must become its sole
    // owner. The plain boxer only retains, leaving the creation reference alive; that leaked the
    // whole row per call, and boxing the cells made each leaked row one block per field heavier.
    box_listing_or_false_result(ctx, "fgetcsv");                                 // EOF is the null pointer, and PHP calls that false
    store_if_result(ctx, inst)
}

/// Lowers `str_getcsv(string, separator?, enclosure?, escape?)` through the shared CSV
/// state machine, packing separator/enclosure/escape into the same `csv_opts` word
/// `fgetcsv()` uses.
///
/// The parser unescapes IN PLACE, so the runtime helper copies the subject first — the
/// argument here may be a literal in read-only memory.
pub(crate) fn lower_str_getcsv(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "str_getcsv", 1, 4)?;
    let subject = expect_operand(inst, 0)?;
    let arch = ctx.emitter.target.arch;

    // -- pack csv_opts: (esc << 16) | (enc << 8) | sep --
    //
    // The DEFAULT escape is spelled out rather than left as the zero the runtime reads as RFC
    // 4180 doubling: php's `str_getcsv($s)` uses `"\\"`, the same byte `fgetcsv()` defaults to,
    // and only an explicitly EMPTY `$escape` asks for doubling.
    emit_csv_control_bytes(ctx, inst, "str_getcsv", &STRING_CSV_CONTROLS)?;
    emit_csv_escape_deprecation(ctx, inst, "str_getcsv", 3);
    match arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x0");                                // escape byte
            ctx.emitter.instruction("lsl x0, x0, #16");                         // shift or extract the bits
            ctx.emitter.instruction("mov x9, x0");                              // move the value
            abi::emit_pop_reg(ctx.emitter, "x0");                                // enclosure byte
            ctx.emitter.instruction("lsl x0, x0, #8");                          // shift or extract the bits
            ctx.emitter.instruction("orr x9, x9, x0");                          // combine the bit fields
            abi::emit_pop_reg(ctx.emitter, "x0");                                // separator byte
            ctx.emitter.instruction("orr x9, x9, x0");                          // combine the bit fields
            abi::emit_push_reg(ctx.emitter, "x9");                               // hold csv_opts across the subject load
            load_string_to_result(ctx, subject, "str_getcsv string")?;
            abi::emit_pop_reg(ctx.emitter, "x0");                                // csv_opts, with the subject in x1/x2
        }
        Arch::X86_64 => {
            abi::emit_pop_reg(ctx.emitter, "rax");                               // escape byte
            ctx.emitter.instruction("shl rax, 16");                             // shift or extract the bits
            ctx.emitter.instruction("mov r9, rax");                             // move the value
            abi::emit_pop_reg(ctx.emitter, "rax");                               // enclosure byte
            ctx.emitter.instruction("shl rax, 8");                              // shift or extract the bits
            ctx.emitter.instruction("or r9, rax");                              // or operation
            abi::emit_pop_reg(ctx.emitter, "rax");                               // separator byte
            ctx.emitter.instruction("or r9, rax");                              // or operation
            abi::emit_push_reg(ctx.emitter, "r9");                               // hold csv_opts across the subject load
            load_string_to_result(ctx, subject, "str_getcsv string")?;
            ctx.emitter.instruction("mov rsi, rax");                            // subject pointer
            ctx.emitter.instruction("mov rdx, rdx");                            // subject length already in rdx
            abi::emit_pop_reg(ctx.emitter, "rdi");                               // csv_opts
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_str_getcsv");
    if arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // the parsed row, or the null pointer for no record
    }
    // php-src substitutes `php_bc_fgetcsv_empty_line()` — a one-element array holding null —
    // when the parser reports no record, and the row widens to boxed Mixed cells so that null
    // survives the read back. An `array<string>` slot cannot: the sentinel reaches the slot but
    // nothing reads it as null.
    abi::emit_call_label(ctx.emitter, "__rt_csv_row_to_mixed");
    store_if_result(ctx, inst)
}

/// Lowers `fputcsv(stream, fields, separator?, enclosure?, escape?, eol?)` for string arrays,
/// The `$escape` argument index for each CSV function that takes one.
///
/// PHP 8.4 deprecates omitting it, because 9.0 changes the default from `"\\"` to `""` —
/// a silent behaviour change for anyone relying on today's value. The notice fires on the
/// ARGUMENT being absent, not on its value, so passing the default explicitly is quiet.
///
/// It is also VERSION-GATED, which the rest of the diagnostic surface already is and this was
/// not: PHP 8.2 and 8.3 print nothing here, so `--php-version 8.3` printing the notice made
/// elephc noisier than the interpreter it is asked to imitate.
///
/// And it comes LAST, after the control characters are validated. php checks the separator, the
/// enclosure and the escape for being a single character before it reaches the notice, so a call
/// that throws `ValueError` never prints one: `fgetcsv($h, 0, ";;")` is one line on `php -n`
/// 8.5.6 and was two here. Every caller must emit it after `emit_csv_control_bytes()`.
fn emit_csv_escape_deprecation(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    function: &str,
    escape_index: usize,
) {
    if inst.operands.len() > escape_index {
        return;
    }
    if crate::codegen::compile_php_version() < crate::php_version::PhpVersion::Php84 {
        return;
    }
    let symbol = format!("_diag_csv_escape_deprecated_{function}_msg");
    let length = format!(
        "Deprecated: {function}(): the $escape parameter must be provided as its default value will change\n"
    )
    .len();
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.adrp("x1", &symbol);
            ctx.emitter.add_lo12("x1", "x1", &symbol);
            ctx.emitter.instruction(&format!("mov x2, #{length}"));             // the notice byte length
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("lea rdi, [rip + {symbol}]"));             // the notice pointer
            ctx.emitter.instruction(&format!("mov esi, {length}"));             // the notice byte length
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");                      // stderr, and `@` suppresses it
}

/// php-src's wording when `$fields` is not an array — the only other thing an
/// `array<string>|false` value can be at run time.
const FPUTCSV_FIELDS_NOT_ARRAY_MESSAGE: &str =
    "fputcsv(): Argument #2 ($fields) must be of type array, false given";

/// Reports whether a declared type is a boxed union whose only non-`false` member is a
/// string array — the shape `scandir()`, `glob()` and `file()` return.
///
/// `fgetcsv()` no longer qualifies: its rows are `array<mixed>|false`, because php answers
/// `[null]` for a blank line. Those take the branch below that reads the element lane from the
/// array HEADER at run time, which is what an `array<mixed>` needs anyway.
fn boxed_string_array_union(ty: &PhpType) -> bool {
    let PhpType::Union(members) = ty else {
        return false;
    };
    let mut saw_string_array = false;
    for member in members {
        match member {
            PhpType::False => {}
            PhpType::Array(element) if element.codegen_repr() == PhpType::Str => {
                saw_string_array = true;
            }
            _ => return false,
        }
    }
    saw_string_array
}

/// Replaces a boxed array in the result register with the array pointer it carries.
///
/// A value that is not an array at run time has no row to write, which PHP reports as a
/// `TypeError` rather than writing an empty row. Reaching this with the box still on would be
/// worse than a wrong row: the cell's tag word reads as a length, so a two-field row renders as
/// four fields of raw header bytes.
fn emit_unwrap_boxed_string_array(ctx: &mut FunctionContext<'_>, label_prefix: &str) {
    let ok = ctx.next_label(&format!("{}_fields_array", label_prefix));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // the boxed value's runtime tag
            ctx.emitter.instruction("cmp x9, #4");                              // tag 4 = indexed array
            ctx.emitter.instruction(&format!("b.eq {}", ok));                   // branch to {}
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // the boxed value's runtime tag
            ctx.emitter.instruction("cmp r10, 4");                              // tag 4 = indexed array
            ctx.emitter.instruction(&format!("je {}", ok));                     // branch to {}
        }
    }
    super::super::super::exceptions::emit_type_error(ctx, FPUTCSV_FIELDS_NOT_ARRAY_MESSAGE);
    ctx.emitter.label(&ok);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("ldr x0, [x0, #8]"),           // the array the box carries
        Arch::X86_64 => ctx.emitter.instruction("mov rax, QWORD PTR [rax + 8]"), // the array the box carries
    }
}

/// The `value_type` an element layout of PHP strings carries — the only layout that stores
/// 16-byte `(ptr, len)` slots rather than 8-byte payloads.
const CSV_FIELD_TAG_STRING: u8 = 1;

/// Returns the runtime `value_type` tag `__rt_fputcsv` needs to read a field array's elements.
///
/// PHP casts every field to string (`php_fputcsv` calls `zval_get_tmp_string` per field), so the
/// question a CSV writer must answer is not "is this a string array?" but "how are its elements
/// stored?". The tags below are the subset of the indexed-array `value_type` numbering that can
/// appear in a CSV row, and they MUST keep agreeing with `emit_array_value_type_stamp`, which is
/// what writes them into the array header — the runtime reuses each tag directly as the Mixed
/// cell tag it builds to format the field.
///
/// Objects, nested arrays and resources are deliberately absent: PHP warns and renders those
/// ("Array to string conversion"), which is a separate behaviour this writer does not yet carry,
/// so they stay a lowering-time refusal rather than becoming a silently wrong field.
/// `None` means the element layout is not knowable at compile time and the array header — the
/// same authority `__rt_implode` consults — must be read at run time instead.
fn csv_field_value_type_tag(ty: &PhpType, name: &str) -> Result<Option<u8>> {
    let element = match ty {
        PhpType::Array(element) => element.codegen_repr(),
        // A gradually-typed value carries no element type here, but the array it points at still
        // carries its stamped `value_type`. Reading the header keeps those rows writable rather
        // than guessing a layout that a wrong guess would misread as raw memory.
        PhpType::Mixed | PhpType::Union(_) => return Ok(None),
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "{} for PHP type {:?}",
                name, other
            )));
        }
    };
    match element {
        PhpType::Str => Ok(Some(CSV_FIELD_TAG_STRING)),
        PhpType::Int => Ok(Some(0)),
        PhpType::Float => Ok(Some(2)),
        PhpType::Bool => Ok(Some(3)),
        PhpType::Mixed | PhpType::Union(_) => Ok(Some(7)),
        // An empty array literal carries an uninhabited element type. No element is ever
        // dereferenced, so the string layout is the safe choice and keeps `fputcsv($f, [])`
        // from being rejected at lowering time.
        PhpType::Void | PhpType::Never => Ok(Some(CSV_FIELD_TAG_STRING)),
        other => Err(CodegenIrError::unsupported(format!(
            "{} for PHP element type {:?}",
            name, other
        ))),
    }
}

/// Reads the loaded array's stamped `value_type` and leaves it in the CSV element-tag position.
///
/// Emitted only when the lowering could not name the element layout. The array pointer is in the
/// result register; the tag lands in the scratch register the packing step ORs into `csv_opts`.
fn emit_csv_field_tag_from_header(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0, #-8]");                       // load the packed array kind word
            ctx.emitter.instruction("lsr x9, x9, #8");                          // move the value_type tag into the low bits
            ctx.emitter.instruction("and x9, x9, #0xf");                        // isolate the 4-bit element value_type tag
            ctx.emitter.instruction("lsl x9, x9, #24");                         // park it in the csv_opts element lane
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r9, QWORD PTR [rax - 8]");             // load the packed array kind word
            ctx.emitter.instruction("shr r9, 8");                               // move the value_type tag into the low bits
            ctx.emitter.instruction("and r9, 0xf");                             // isolate the 4-bit element value_type tag
            ctx.emitter.instruction("shl r9, 24");                              // park it in the csv_opts element lane
        }
    }
}

/// passing separator/enclosure/escape as a packed `csv_opts` word and eol as (ptr, len).
pub(crate) fn lower_fputcsv(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fputcsv", 2, 6)?;
    let stream = expect_operand(inst, 0)?;
    let fields = expect_operand(inst, 1)?;
    let arch = ctx.emitter.target.arch;

    // php's `fclose()` flushes a wrapper it OWES a flush, and a write through `fputcsv()` owes one
    // exactly as `fwrite()` does — MEASURED, `fputcsv($h, ["a","b"]); fclose($h);` calls `flush`
    // then `close`. This wrote through the descriptor helper, which cannot reach the debt: it
    // lives on the StreamState, and only the HANDLE resolves that.
    load_stream_handle_to_result(ctx, stream, "fputcsv")?;
    let debt_marked = ctx.next_label("fputcsv_debt_marked");
    match arch {
        Arch::AArch64 => {
            abi::emit_call_label(ctx.emitter, "__rt_stream_state");
            ctx.emitter.instruction(&format!("cbz x0, {}", debt_marked));       // branch when the value is zero
            ctx.emitter.instruction("mov x9, #1");                              // move the value
            ctx.emitter.instruction(&format!(
                "str x9, [x0, #{}]",
                crate::codegen_support::runtime::resources::layout::STREAM_WRITTEN_SINCE_FLUSH_OFFSET
            ));                                                                 // emit the instruction
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // move the value
            abi::emit_call_label(ctx.emitter, "__rt_stream_state");
            ctx.emitter.instruction("test rax, rax");                           // test the flag or mask
            ctx.emitter.instruction(&format!("jz {}", debt_marked));            // branch to {}
            ctx.emitter.instruction(&format!(
                "mov QWORD PTR [rax + {}], 1",
                crate::codegen_support::runtime::resources::layout::STREAM_WRITTEN_SINCE_FLUSH_OFFSET
            ));                                                                 // emit the instruction
        }
    }
    ctx.emitter.label(&debt_marked);

    load_stream_fd_to_result(ctx, stream, "fputcsv")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));            // save stream fd on stack
    // `scandir()`, `glob()` and `file()` answer `array<string>|false`, which is stored boxed, so
    // the boxed form is unwrapped here rather than rejected: the union guarantees the payload IS
    // a string array and the existing writer works on it unchanged once the box is off.
    // `fgetcsv()` reaches the `else` arm instead — its rows are `array<mixed>|false` so that a
    // blank line can come back as php's `[null]` — and the element lane is then read from the
    // array header at run time. `while (($row = fgetcsv($in)) !== false) fputcsv($out, $row);`
    // is the whole point of the pair and still round-trips, blank lines included.
    let field_tag = if boxed_string_array_union(&ctx.raw_value_php_type(fields)?) {
        ctx.load_value_to_result(fields)?;
        emit_unwrap_boxed_string_array(ctx, "fputcsv");
        Some(CSV_FIELD_TAG_STRING)
    } else {
        let declared = ctx.value_php_type(fields)?;
        ctx.load_value_to_result(fields)?;
        let tag = csv_field_value_type_tag(&declared, "fputcsv fields")?;
        if tag.is_none() {
            // A gradually-typed row arrives BOXED — `foreach ([[1, 2]] as $row)` hands over a
            // Mixed cell, not the inner array. The header read below must see the array itself.
            emit_unwrap_boxed_string_array(ctx, "fputcsv");
        }
        tag
    };
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));            // save fields array pointer
    if field_tag.is_none() {
        // The element lane is pushed ON TOP of the array pointer so the packing step, which pops
        // the three delimiter bytes it pushed after this, finds the tag waiting directly beneath.
        emit_csv_field_tag_from_header(ctx);
        let tag_reg = match arch {
            Arch::AArch64 => "x9",
            Arch::X86_64 => "r9",
        };
        abi::emit_push_reg(ctx.emitter, tag_reg);                                 // save the element value_type read from the header
    }

    // -- extract first byte of separator / enclosure / escape (or default) --
    //
    // The DEFAULT escape is `"\\"`, not the zero byte that means RFC 4180 doubling. Defaulting
    // to doubling made `fputcsv($h, ['a\\"b'])` write `"a\""b"` where php writes `"a\"b"`: the
    // escape already neutralizes the quote, so php never doubles it.
    emit_csv_control_bytes(ctx, inst, "fputcsv", &STREAM_CSV_CONTROLS)?;
    emit_csv_escape_deprecation(ctx, inst, "fputcsv", 4);

    // -- pack csv_opts = (esc << 16) | (enc << 8) | sep --
    match arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x2");                                // pop escape byte
            ctx.emitter.instruction("lsl x2, x2, #16");                         // shift escape to bits 16..23
            abi::emit_pop_reg(ctx.emitter, "x0");                                // pop enclosure byte
            ctx.emitter.instruction("orr x2, x2, x0, lsl #8");                  // include enclosure in csv_opts
            abi::emit_pop_reg(ctx.emitter, "x0");                                // pop separator byte
            ctx.emitter.instruction("orr x2, x2, x0");                          // complete csv_opts in x2
            match field_tag {
                // Tag 0 (int) is already the cleared lane, and AArch64 cannot encode `orr #0`.
                Some(0) => {}
                Some(tag) => ctx
                    .emitter
                    .instruction(&format!("orr x2, x2, #{}", (tag as i64) << 24)), // stamp the element value_type into bits 24..27
                None => {
                    abi::emit_pop_reg(ctx.emitter, "x0");                        // pop the element value_type read from the header
                    ctx.emitter.instruction("orr x2, x2, x0");                  // it arrives already shifted into bits 24..27
                }
            }
            abi::emit_push_reg(ctx.emitter, "x2");                              // save packed csv_opts
        }
        Arch::X86_64 => {
            abi::emit_pop_reg(ctx.emitter, "rax");                               // pop escape byte
            ctx.emitter.instruction("shl rax, 16");                             // shift escape to bits 16..23
            ctx.emitter.instruction("mov rdx, rax");                            // start accumulating csv_opts
            abi::emit_pop_reg(ctx.emitter, "rax");                               // pop enclosure byte
            ctx.emitter.instruction("shl rax, 8");                              // shift enclosure to bits 8..15
            ctx.emitter.instruction("or rdx, rax");                             // include enclosure in csv_opts
            abi::emit_pop_reg(ctx.emitter, "rax");                               // pop separator byte
            ctx.emitter.instruction("or rdx, rax");                             // complete csv_opts in rdx
            match field_tag {
                // Tag 0 (int) is already the cleared lane; mirror the AArch64 skip so both
                // architectures emit the same packing for an int-array row.
                Some(0) => {}
                Some(tag) => ctx
                    .emitter
                    .instruction(&format!("or rdx, {}", (tag as i64) << 24)),   // stamp the element value_type into bits 24..27
                None => {
                    abi::emit_pop_reg(ctx.emitter, "rax");                       // pop the element value_type read from the header
                    ctx.emitter.instruction("or rdx, rax");                     // it arrives already shifted into bits 24..27
                }
            }
            abi::emit_push_reg(ctx.emitter, "rdx");                             // save packed csv_opts
        }
    }

    // -- push eol (ptr, len) or (0, 0) for default --
    if inst.operands.len() > 5 {
        let eol = expect_operand(inst, 5)?;
        load_string_to_result(ctx, eol, "fputcsv eol")?;
        match arch {
            Arch::AArch64 => {
                abi::emit_push_reg(ctx.emitter, "x1");                          // save eol string pointer
                abi::emit_push_reg(ctx.emitter, "x2");                          // save eol string length
            }
            Arch::X86_64 => {
                abi::emit_push_reg(ctx.emitter, "rax");                         // save eol string pointer
                abi::emit_push_reg(ctx.emitter, "rdx");                         // save eol string length
            }
        }
    } else {
        // An ABSENT `$eol` is php's `"\n"`, but an EMPTY one writes no terminator at all —
        // `fputcsv($h, ["a", "b"], ",", '"', "\\", "")` answers 3, not 4. A zero LENGTH cannot
        // tell the two apart, and neither can the pointer: a materialized empty string leaves
        // it undefined. The absent case is therefore marked by a NEGATIVE length, which no
        // real string can have, and the helper reads the sign rather than the pointer.
        match arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x0, #0");                          // no eol string to point at
                abi::emit_push_reg(ctx.emitter, "x0");                          // push eol ptr
                ctx.emitter.instruction("mov x0, #-1");                         // a negative length means the ARGUMENT was absent
                abi::emit_push_reg(ctx.emitter, "x0");                          // push eol len
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("mov rax, 0");                          // no eol string to point at
                abi::emit_push_reg(ctx.emitter, "rax");                         // push eol ptr
                ctx.emitter.instruction("mov rax, -1");                         // a negative length means the ARGUMENT was absent
                abi::emit_push_reg(ctx.emitter, "rax");                         // push eol len
            }
        }
    }

    // -- pop all into ABI registers: fd, arr, csv_opts, eol_ptr, eol_len --
    match arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x4");                                // eol length -> arg5
            abi::emit_pop_reg(ctx.emitter, "x3");                                // eol pointer -> arg4
            abi::emit_pop_reg(ctx.emitter, "x2");                                // csv_opts -> arg3
            abi::emit_pop_reg(ctx.emitter, "x1");                                // fields array -> arg2
            abi::emit_pop_reg(ctx.emitter, "x0");                                // stream fd -> arg1
        }
        Arch::X86_64 => {
            abi::emit_pop_reg(ctx.emitter, "r8");                                // eol length -> arg5
            abi::emit_pop_reg(ctx.emitter, "rcx");                               // eol pointer -> arg4
            abi::emit_pop_reg(ctx.emitter, "rdx");                               // csv_opts -> arg3
            abi::emit_pop_reg(ctx.emitter, "rsi");                               // fields array -> arg2
            abi::emit_pop_reg(ctx.emitter, "rdi");                               // stream fd -> arg1
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fputcsv");                           // call the CSV row writer runtime
    store_if_result(ctx, inst)
}

/// Lowers `fpassthru(stream)` through the remaining-bytes stream runtime helper.
pub(crate) fn lower_fpassthru(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "fpassthru", 1)?;
    let stream = expect_operand(inst, 0)?;
    load_open_stream_handle_to_result(ctx, stream, "fpassthru")?;
    emit_fpassthru_dispatch(ctx);
    store_if_result(ctx, inst)
}

/// Publishes an assembly-only callback so implicit close never enters PHP through a Rust frame.
///
/// The web bridge installs this entry in `_web_application_stream_close` and calls it with a
/// native C descriptor while resetting a request. It must not touch the resource registry: the
/// inventory reset has already marked the leaked node and the descriptor is the only thing left
/// to close. Standard descriptors and synthetic handles are left alone.
pub(crate) fn emit_application_stream_closer(ctx: &mut FunctionContext<'_>) {
    ctx.emitter
        .label_global(crate::codegen_support::runtime::data::WEB_STREAM_CLOSE_ENTRY);
    abi::emit_frame_prologue(ctx.emitter, 16);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #2");                              // standard descriptors belong to the process
            ctx.emitter.instruction("b.ls __rt_web_stream_close_done");         // keep stdin/stdout/stderr open across requests
            ctx.emitter.instruction("mov x9, #0x40000000");                     // synthetic stream handles start at this value
            ctx.emitter.instruction("cmp x0, x9");                              // is this a synthetic stream handle?
            ctx.emitter.instruction("b.hs __rt_web_stream_close_done");         // no operating-system descriptor to close
            ctx.emitter.syscall(6);                                            // close the leaked descriptor
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rdi, 2");                              // standard descriptors belong to the process
            ctx.emitter.instruction("jbe __rt_web_stream_close_done");          // keep stdin/stdout/stderr open across requests
            ctx.emitter.instruction("mov rax, 0x40000000");                     // synthetic stream handles start at this value
            ctx.emitter.instruction("cmp rdi, rax");                            // is this a synthetic stream handle?
            ctx.emitter.instruction("jae __rt_web_stream_close_done");          // no operating-system descriptor to close
            abi::emit_call_label(ctx.emitter, "close");                       // release the leaked descriptor through libc
        }
    }
    ctx.emitter.label("__rt_web_stream_close_done");
    abi::emit_frame_restore(ctx.emitter, 16);
    abi::emit_return(ctx.emitter);
}
