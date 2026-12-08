//! Purpose:
//! Target-specific seek, rewind, file write, and hash_file ABI lowering.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

/// Emits the ARM64 `fseek()` syscall path after fd, offset, and whence are staged.
pub(super) fn lower_fseek_aarch64(
    ctx: &mut FunctionContext<'_>,
    success_label: &str,
    done_label: &str,
    refused_label: &str,
) {
    let wrapper_label = ctx.next_label("fseek_user_wrapper");
    let after_dispatch_label = ctx.next_label("fseek_after_dispatch");
    ctx.emitter.instruction("mov x2, x0");                                      // move whence into the third lseek syscall argument
    abi::emit_pop_reg(ctx.emitter, "x1");
    abi::emit_pop_reg(ctx.emitter, "x0");
    ctx.emitter.instruction("sub sp, sp, #32");                                 // preserve handle, offset, and whence across descriptor lookup
    ctx.emitter.instruction("str x0, [sp, #0]");                                // save the opaque stream handle
    ctx.emitter.instruction("str x1, [sp, #8]");                                // save the requested seek offset
    ctx.emitter.instruction("str x2, [sp, #16]");                               // save the requested whence value

    // -- php resolves a seek against the bytes it has ALREADY CONVERTED --
    //
    // A filtered read pulls ahead: the buffered wrapper reads a whole source chunk, the filter
    // turns it into parked output, and the descriptor is past everything the program consumed.
    // php's `_php_stream_seek()` first tries the buffered cursor: a forward `SEEK_CUR` and a
    // forward `SEEK_SET` inside those parked bytes only move the read cursor and php's position.
    // Beyond them, `SEEK_CUR` becomes an ABSOLUTE seek to `position + offset`; treating it as
    // descriptor-relative lands where the read-ahead stopped — on a 26-byte file read through
    // `string.toupper`, one forward byte answered 27 where php answers 4.
    let adjusted_label = ctx.next_label("fseek_cur_adjusted");
    let unfiltered_label = ctx.next_label("fseek_unfiltered_stream");
    let filtered_handled_label = ctx.next_label("fseek_filtered_handled");
    let seek_failed_label = ctx.next_label("fseek_seek_failed");
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // the opaque stream handle
    ctx.emitter.instruction("ldr x1, [sp, #8]");                                // the requested seek offset
    ctx.emitter.instruction("ldr x2, [sp, #16]");                               // the requested whence value
    abi::emit_call_label(ctx.emitter, "__rt_stream_filtered_seek");
    ctx.emitter.instruction("cmp x0, #1");                                      // did the parked bytes absorb the seek?
    ctx.emitter.instruction(&format!("b.eq {filtered_handled_label}"));         // yes: the descriptor stays put
    ctx.emitter.instruction("cmp x0, #0");                                      // is this a stream without a filtered buffer?
    ctx.emitter.instruction(&format!("b.eq {unfiltered_label}"));               // yes: count from the pending buffer
    ctx.emitter.instruction("cmp x0, #2");                                      // a filtered seek outside the parked bytes?
    ctx.emitter.instruction(&format!("b.ne {seek_failed_label}"));              // no: php refused a negative target
    ctx.emitter.instruction("str x1, [sp, #8]");                                // the absolute target the helper chose
    ctx.emitter.instruction("str x2, [sp, #16]");                               // the descriptor whence it chose
    ctx.emitter.instruction(&format!("b {adjusted_label}"));                    // skip the pending-buffer adjustment
    ctx.emitter.label(&filtered_handled_label);
    ctx.emitter.instruction("mov x0, #0");                                      // fseek succeeds without moving the descriptor
    ctx.emitter.instruction(&format!("b {after_dispatch_label}"));              // keep the parked bytes and skip the EOF reset
    ctx.emitter.label(&unfiltered_label);
    // A buffered read leaves the descriptor ahead by whatever it kept, and the kernel's
    // SEEK_CUR starts from there; php counts from the position it reports.
    ctx.emitter.instruction("ldr x9, [sp, #16]");                               // load the field
    ctx.emitter.instruction("cmp x9, #1");                                      // SEEK_CUR
    ctx.emitter.instruction(&format!("b.ne {adjusted_label}"));                 // branch to {}
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // the opaque stream handle
    abi::emit_call_label(ctx.emitter, "__rt_stream_pending_held");
    ctx.emitter.instruction("ldr x1, [sp, #8]");                                // load the field
    ctx.emitter.instruction("sub x1, x1, x0");                                  // rewind the offset by what is still held
    ctx.emitter.instruction("str x1, [sp, #8]");                                // move the value
    ctx.emitter.label(&adjusted_label);
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // the handle the descriptor lookup takes
    abi::emit_call_label(ctx.emitter, "__rt_stream_fd");
    ctx.emitter.instruction("ldr x1, [sp, #8]");                                // restore the requested seek offset
    ctx.emitter.instruction("ldr x2, [sp, #16]");                               // restore the requested whence value
    ctx.emitter.instruction("mov w9, #0x4000");                                 // materialize the high half of USER_WRAPPER_FD_BASE
    ctx.emitter.instruction("lsl w9, w9, #16");                                 // form the synthetic wrapper fd base 0x40000000
    ctx.emitter.instruction("cmp x0, x9");                                      // test whether this stream is a userspace-wrapper handle
    ctx.emitter.instruction(&format!("b.lo {}", success_label));                // descriptors below the wrapper range use native lseek
    crate::codegen_support::runtime::io::emit_load_handles_cap(ctx.emitter, "x10");
    ctx.emitter.instruction("add x10, x9, x10");                                // wrapper range end = USER_WRAPPER_FD_BASE + handle capacity
    ctx.emitter.instruction("cmp x0, x10");                                     // is the backend above the wrapper range?
    ctx.emitter.instruction(&format!("b.lo {}", wrapper_label));                // dispatch wrapper backends to stream_seek
    ctx.emitter.label(success_label);
    ctx.emitter.syscall(199);
    if ctx.emitter.platform.needs_cmp_before_error_branch() {
        ctx.emitter.instruction("cmp x0, #0");                                  // Linux reports lseek failure as a negative result
    }
    ctx.emitter.instruction(&ctx.emitter.platform.branch_on_syscall_success(done_label)); // continue only when lseek succeeds
    ctx.emitter.label(&seek_failed_label);
    ctx.emitter.instruction("mov x0, #-1");                                     // fseek returns -1 when lseek fails
    ctx.emitter.instruction(&format!("b {}", after_dispatch_label));            // skip EOF reset after a failed seek
    ctx.emitter.label(done_label);
    // php's position restarts from wherever the seek landed: `fread($f,3)`, `fseek($f,10)`,
    // `fread($f,4)` through a read filter answers 3, 10, 14. lseek's own result IS that offset,
    // and the EOF clear below discards the bytes the filter had read ahead.
    ctx.emitter.instruction("str x0, [sp, #24]");                               // the absolute offset lseek moved to
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // reload the opaque stream handle
    ctx.emitter.instruction("ldr x1, [sp, #24]");                               // the offset the filtered position restarts from
    abi::emit_call_label(ctx.emitter, "__rt_stream_filtered_pos_set");
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // reload the opaque stream handle
    ctx.emitter.instruction("mov x1, #0");                                      // clear the EOF state after repositioning
    abi::emit_call_label(ctx.emitter, "__rt_stream_eof_set");
    ctx.emitter.instruction("mov x0, #0");                                      // fseek returns 0 after a successful seek
    ctx.emitter.instruction(&format!("b {}", after_dispatch_label));            // skip wrapper stream_seek after the native path
    ctx.emitter.label(&wrapper_label);
    // php-src reconciles the position it keeps for a wrapper stream after a SUCCESSFUL seek — the
    // ONE place `main/streams/userspace.c` calls `stream_tell`. It uses what that method reports,
    // not the offset that was asked for, and a wrapper with no `stream_tell` cannot seek at all.
    ctx.emitter.instruction("str x0, [sp, #24]");                               // the synthetic wrapper fd
    abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_fseek");
    let wrapper_ok_label = ctx.next_label("fseek_wrapper_ok");
    ctx.emitter.instruction("cmp x0, #0");                                      // the wrapper's stream_seek reports 0 on success
    ctx.emitter.instruction(&format!("b.eq {}", wrapper_ok_label));             // success: reconcile the position
    // A refused direct zip stream (`zip://...#entry`) is php's "no seek op" case: the runtime
    // owns that warning because php names the CALLER, not stream_seek. Every other wrapper
    // warns in its own words and only needs the failure value.
    ctx.emitter.instruction("str x0, [sp, #24]");                               // park the wrapper's refusal value across the lookup
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // the opaque stream handle
    abi::emit_call_label(ctx.emitter, "__rt_stream_state");                     // resolve its recorded wrapper identity
    ctx.emitter.instruction(&format!("cbz x0, {after_dispatch_label}"));        // stale handle: the refusal value is parked
    ctx.emitter.instruction(&format!(
        "ldr x9, [x0, #{}]",
        crate::codegen_support::runtime::resources::layout::STREAM_WRAPPER_ID_OFFSET
    ));                                                                         // which wrapper opened it
    ctx.emitter.instruction(&format!("cmp x9, {}", crate::codegen_support::runtime::io::WRAPPER_ID_ZIP)); // the direct zip wrapper?
    let other_wrapper_label = ctx.next_label("fseek_other_wrapper_refusal");
    ctx.emitter.instruction(&format!("b.ne {other_wrapper_label}"));            // other wrappers already warned
    // The caller's refusal line lives OUTSIDE this helper's frame, so release the 32-byte seek
    // scratch before taking it: a loop of refused seeks would otherwise grow the stack by 32
    // bytes per iteration and crash long before the surrounding function returned.
    ctx.emitter.instruction("add sp, sp, #32");                                 // release the seek scratch before the refusal
    ctx.emitter.instruction(&format!("b {refused_label}"));                     // → php's caller-named refusal line
    ctx.emitter.label(&other_wrapper_label);
    ctx.emitter.instruction("ldr x0, [sp, #24]");                               // other wrappers already warned: -1
    ctx.emitter.instruction(&format!("b {after_dispatch_label}"));              // keep the failure value
    ctx.emitter.label(&wrapper_ok_label);
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // the opaque stream handle
    ctx.emitter.instruction("ldr x1, [sp, #24]");                               // the synthetic wrapper fd
    emit_wrapper_seek_head_aarch64(ctx, false);
    abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_seek_reconcile");      // 0, or -1 with php's warning
    // A seek starts the reading again, so php discards the end-of-file answer the read left
    // behind — the native path above has always done this, and the wrapper path never did.
    // The verdict rides in the slot the descriptor used; x19/rbx hold live allocator state.
    ctx.emitter.instruction("str x0, [sp, #24]");                               // the reconciliation verdict
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // the opaque stream handle
    ctx.emitter.instruction("mov x1, #0");                                      // move the value
    abi::emit_call_label(ctx.emitter, "__rt_stream_eof_set");
    ctx.emitter.instruction("ldr x0, [sp, #24]");                               // load the field
    ctx.emitter.label(&after_dispatch_label);
    ctx.emitter.instruction("add sp, sp, #32");                                 // release seek scratch storage
}

/// Loads the head of php's `stream_tell is not implemented!` warning for the seek reconciliation.
///
/// php names the function the USER called — `fseek()` or `rewind()` — not the method it reached,
/// so the caller supplies it and the shared composer prints `<head><Class><tail>`.
fn emit_wrapper_seek_head_aarch64(ctx: &mut FunctionContext<'_>, rewind: bool) {
    let (symbol, len) = wrapper_seek_head(rewind);
    abi::emit_symbol_address(ctx.emitter, "x2", symbol);
    ctx.emitter.instruction(&format!("mov x3, #{}", len));                      // move the value
}

/// The x86_64 half of [`emit_wrapper_seek_head_aarch64`].
fn emit_wrapper_seek_head_x86_64(ctx: &mut FunctionContext<'_>, rewind: bool) {
    let (symbol, len) = wrapper_seek_head(rewind);
    abi::emit_symbol_address(ctx.emitter, "rdx", symbol);
    ctx.emitter.instruction(&format!("mov rcx, {}", len));                      // move the value
}

/// The literal and length php's warning starts with, per caller.
fn wrapper_seek_head(rewind: bool) -> (&'static str, usize) {
    use crate::codegen_support::runtime::data::{
        WRAPPER_MISSING_HOOK_HEAD_FSEEK, WRAPPER_MISSING_HOOK_HEAD_REWIND,
    };
    if rewind {
        ("_uwmh_head_rewind", WRAPPER_MISSING_HOOK_HEAD_REWIND.len())
    } else {
        ("_uwmh_head_fseek", WRAPPER_MISSING_HOOK_HEAD_FSEEK.len())
    }
}

/// Emits the Linux x86_64 `fseek()` libc path after fd, offset, and whence are staged.
pub(super) fn lower_fseek_x86_64(
    ctx: &mut FunctionContext<'_>,
    success_label: &str,
    done_label: &str,
    refused_label: &str,
) {
    let wrapper_label = ctx.next_label("fseek_user_wrapper");
    let after_dispatch_label = ctx.next_label("fseek_after_dispatch");
    ctx.emitter.instruction("mov rdx, rax");                                    // move whence into the third lseek argument
    abi::emit_pop_reg(ctx.emitter, "rsi");
    abi::emit_pop_reg(ctx.emitter, "rdi");
    ctx.emitter.instruction("sub rsp, 32");                                     // preserve handle, offset, and whence across descriptor lookup
    ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rdi");                    // save the opaque stream handle
    ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                    // save the requested seek offset
    ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rdx");                   // save the requested whence value

    // See the AArch64 counterpart: php resolves a filtered seek against the bytes it has
    // already converted, and only SEEK_CUR beyond them becomes an absolute descriptor seek.
    let adjusted_label = ctx.next_label("fseek_cur_adjusted");
    let unfiltered_label = ctx.next_label("fseek_unfiltered_stream_x86");
    let filtered_handled_label = ctx.next_label("fseek_filtered_handled_x86");
    let seek_failed_label = ctx.next_label("fseek_seek_failed_x86");
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the opaque stream handle
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                    // the requested seek offset
    ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 16]");                   // the requested whence value
    abi::emit_call_label(ctx.emitter, "__rt_stream_filtered_seek");
    ctx.emitter.instruction("cmp rax, 1");                                      // did the parked bytes absorb the seek?
    ctx.emitter.instruction(&format!("je {filtered_handled_label}"));           // yes: the descriptor stays put
    ctx.emitter.instruction("cmp rax, 0");                                      // is this a stream without a filtered buffer?
    ctx.emitter.instruction(&format!("je {unfiltered_label}"));                 // yes: count from the pending buffer
    ctx.emitter.instruction("cmp rax, 2");                                      // a filtered seek outside the parked bytes?
    ctx.emitter.instruction(&format!("jne {seek_failed_label}"));               // no: php refused a negative target
    ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                    // the absolute target the helper chose
    ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rdx");                   // the descriptor whence it chose
    ctx.emitter.instruction(&format!("jmp {adjusted_label}"));                  // skip the pending-buffer adjustment
    ctx.emitter.label(&filtered_handled_label);
    ctx.emitter.instruction("xor eax, eax");                                    // fseek succeeds without moving the descriptor
    ctx.emitter.instruction(&format!("jmp {after_dispatch_label}"));            // keep the parked bytes and skip the EOF reset
    ctx.emitter.label(&unfiltered_label);
    // See the AArch64 counterpart: SEEK_CUR counts from where the PROGRAM is, and a buffered
    // read leaves the descriptor ahead by whatever it kept.
    ctx.emitter.instruction("cmp QWORD PTR [rsp + 16], 1");                     // SEEK_CUR
    ctx.emitter.instruction(&format!("jne {adjusted_label}"));                  // branch to {}
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the opaque stream handle
    abi::emit_call_label(ctx.emitter, "__rt_stream_pending_held");
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                    // move the value
    ctx.emitter.instruction("sub rsi, rax");                                    // rewind the offset by what is still held
    ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                    // move the value
    ctx.emitter.label(&adjusted_label);
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the handle the descriptor lookup takes
    ctx.emitter.instruction("mov rax, rdi");                                    // move the value
    abi::emit_call_label(ctx.emitter, "__rt_stream_fd");
    ctx.emitter.instruction("mov rdi, rax");                                    // pass the resolved backend descriptor to lseek
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                    // restore the requested seek offset
    ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 16]");                   // restore the requested whence value
    ctx.emitter.instruction("mov r9d, 0x40000000");                             // materialize USER_WRAPPER_FD_BASE for synthetic handles
    ctx.emitter.instruction("cmp rdi, r9");                                     // test whether this stream is a userspace-wrapper handle
    ctx.emitter.instruction(&format!("jb {}", success_label));                  // descriptors below the wrapper range use native lseek
    crate::codegen_support::runtime::io::emit_load_handles_cap(ctx.emitter, "r10");
    ctx.emitter.instruction("add r10, r9");                                     // wrapper range end = USER_WRAPPER_FD_BASE + handle capacity
    ctx.emitter.instruction("cmp rdi, r10");                                    // is the backend above the wrapper range?
    ctx.emitter.instruction(&format!("jb {}", wrapper_label));                  // dispatch wrapper backends to stream_seek
    ctx.emitter.label(success_label);
    ctx.emitter.instruction("call lseek");                                      // reposition the stream through libc lseek()
    ctx.emitter.instruction("cmp rax, 0");                                      // test whether lseek returned a non-negative offset
    ctx.emitter.instruction(&format!("jge {}", done_label));                    // continue only when lseek succeeds
    ctx.emitter.label(&seek_failed_label);
    ctx.emitter.instruction("mov rax, -1");                                     // fseek returns -1 when lseek fails
    ctx.emitter.instruction(&format!("jmp {}", after_dispatch_label));          // skip EOF reset after a failed seek
    ctx.emitter.label(done_label);
    // See the AArch64 counterpart: php's position restarts from the offset lseek landed on.
    ctx.emitter.instruction("mov QWORD PTR [rsp + 24], rax");                   // the absolute offset lseek moved to
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // reload the opaque stream handle
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 24]");                   // the offset the filtered position restarts from
    abi::emit_call_label(ctx.emitter, "__rt_stream_filtered_pos_set");
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // reload the opaque stream handle
    ctx.emitter.instruction("xor esi, esi");                                    // clear the EOF state after repositioning
    abi::emit_call_label(ctx.emitter, "__rt_stream_eof_set");
    ctx.emitter.instruction("xor eax, eax");                                    // fseek returns 0 after a successful seek
    ctx.emitter.instruction(&format!("jmp {}", after_dispatch_label));          // skip wrapper stream_seek after the native path
    ctx.emitter.label(&wrapper_label);
    ctx.emitter.instruction("mov QWORD PTR [rsp + 24], rdi");                   // the synthetic wrapper fd
    abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_fseek");
    // Mirrors the AArch64 reconciliation above, which this half was missing entirely.
    let wrapper_ok_label = ctx.next_label("fseek_wrapper_ok_x86");
    ctx.emitter.instruction("cmp rax, 0");                                      // the wrapper's stream_seek reports 0 on success
    ctx.emitter.instruction(&format!("je {wrapper_ok_label}"));                 // success: reconcile the position
    // See the AArch64 half: a refused direct zip stream joins php's caller-named refusal.
    ctx.emitter.instruction("mov QWORD PTR [rsp + 24], rax");                   // park the wrapper's refusal value across the lookup
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the opaque stream handle
    abi::emit_call_label(ctx.emitter, "__rt_stream_state");                     // resolve its recorded wrapper identity
    ctx.emitter.instruction("test rax, rax");                                   // stale handle?
    ctx.emitter.instruction(&format!("jz {}", after_dispatch_label));           // the refusal value is parked
    ctx.emitter.instruction(&format!(
        "mov r10, QWORD PTR [rax + {}]",
        crate::codegen_support::runtime::resources::layout::STREAM_WRAPPER_ID_OFFSET
    ));                                                                         // which wrapper opened it
    ctx.emitter.instruction(&format!("cmp r10, {}", crate::codegen_support::runtime::io::WRAPPER_ID_ZIP)); // the direct zip wrapper?
    let other_wrapper_label = ctx.next_label("fseek_other_wrapper_refusal_x86");
    ctx.emitter.instruction(&format!("jne {other_wrapper_label}"));             // other wrappers already warned
    // See the AArch64 arm: the caller's refusal is outside this frame, so release it here or a
    // refused `fseek()` loop leaks 32 bytes of stack per iteration.
    ctx.emitter.instruction("add rsp, 32");                                     // release the seek scratch before the refusal
    ctx.emitter.instruction(&format!("jmp {refused_label}"));                   // → php's caller-named refusal line
    ctx.emitter.label(&other_wrapper_label);
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 24]");                   // other wrappers already warned: -1
    ctx.emitter.instruction(&format!("jmp {after_dispatch_label}"));            // keep the failure value
    ctx.emitter.label(&wrapper_ok_label);
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the opaque stream handle
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 24]");                   // the synthetic wrapper fd
    emit_wrapper_seek_head_x86_64(ctx, false);
    abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_seek_reconcile");      // 0, or -1 with php's warning
    // A seek starts the reading again, so php discards the end-of-file answer the read left
    // behind — the native path above has always done this, and the wrapper path never did.
    // The verdict rides in the slot the descriptor used; x19/rbx hold live allocator state.
    ctx.emitter.instruction("mov QWORD PTR [rsp + 24], rax");                   // the reconciliation verdict
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the opaque stream handle
    ctx.emitter.instruction("mov rsi, 0");                                      // move the value
    abi::emit_call_label(ctx.emitter, "__rt_stream_eof_set");
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 24]");                   // move the value
    ctx.emitter.label(&after_dispatch_label);
    ctx.emitter.instruction("add rsp, 32");                                     // release seek scratch storage
}

/// Emits the ARM64 `rewind()` syscall path and boolean result.
pub(super) fn lower_rewind_aarch64(
    ctx: &mut FunctionContext<'_>,
    success_label: &str,
    done_label: &str,
    refused_label: &str,
) {
    let wrapper_label = ctx.next_label("rewind_user_wrapper");
    let after_dispatch_label = ctx.next_label("rewind_after_dispatch");
    ctx.emitter.instruction("sub sp, sp, #16");                                 // preserve the opaque handle across descriptor lookup
    ctx.emitter.instruction("str x0, [sp, #0]");                                // save the opaque stream handle
    abi::emit_call_label(ctx.emitter, "__rt_stream_fd");
    ctx.emitter.instruction("mov w9, #0x4000");                                 // materialize the high half of USER_WRAPPER_FD_BASE
    ctx.emitter.instruction("lsl w9, w9, #16");                                 // form the synthetic wrapper fd base 0x40000000
    ctx.emitter.instruction("cmp x0, x9");                                      // test whether this stream is a userspace-wrapper handle
    ctx.emitter.instruction(&format!("b.lo {}", success_label));                // descriptors below the wrapper range use native lseek
    crate::codegen_support::runtime::io::emit_load_handles_cap(ctx.emitter, "x10");
    ctx.emitter.instruction("add x10, x9, x10");                                // wrapper range end = USER_WRAPPER_FD_BASE + handle capacity
    ctx.emitter.instruction("cmp x0, x10");                                     // is the backend above the wrapper range?
    ctx.emitter.instruction(&format!("b.lo {}", wrapper_label));                // dispatch wrapper backends to stream_seek
    ctx.emitter.label(success_label);
    ctx.emitter.instruction("mov x1, #0");                                      // use offset 0 for rewind
    ctx.emitter.instruction("mov x2, #0");                                      // use SEEK_SET for rewind
    ctx.emitter.syscall(199);
    if ctx.emitter.platform.needs_cmp_before_error_branch() {
        ctx.emitter.instruction("cmp x0, #0");                                  // Linux reports lseek failure as a negative result
    }
    ctx.emitter.instruction(&ctx.emitter.platform.branch_on_syscall_success(done_label)); // continue only when rewind succeeds
    ctx.emitter.instruction("mov x0, #0");                                      // rewind returns false when lseek fails
    ctx.emitter.instruction(&format!("b {}", after_dispatch_label));            // skip EOF reset after a failed rewind
    ctx.emitter.label(done_label);
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // reload the opaque stream handle
    ctx.emitter.instruction("mov x1, #0");                                      // a rewind always lands at offset zero
    abi::emit_call_label(ctx.emitter, "__rt_stream_filtered_pos_set");          // php's position restarts from there too
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // reload the opaque stream handle
    ctx.emitter.instruction("mov x1, #0");                                      // clear the EOF state after rewinding
    abi::emit_call_label(ctx.emitter, "__rt_stream_eof_set");
    ctx.emitter.instruction("mov x0, #1");                                      // rewind returns true after a successful seek
    ctx.emitter.instruction(&format!("b {}", after_dispatch_label));            // skip wrapper stream_seek after the native path
    ctx.emitter.label(&wrapper_label);
    ctx.emitter.instruction("mov x1, #0");                                      // pass offset 0 to wrapper stream_seek
    ctx.emitter.instruction("mov x2, #0");                                      // pass SEEK_SET to wrapper stream_seek
    ctx.emitter.instruction("str x0, [sp, #8]");                                // the synthetic wrapper fd
    abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_fseek");
    // `rewind()` is `fseek($h, 0)` and needs the same reconciliation: php asks `stream_tell` where
    // the wrapper landed, and refuses the rewind when the class defines no such method.
    let wrapper_refused_label = ctx.next_label("rewind_wrapper_refused");
    let wrapper_ok_label = ctx.next_label("rewind_wrapper_ok");
    ctx.emitter.instruction("cmp x0, #0");                                      // wrapper fseek returns zero on success
    ctx.emitter.instruction(&format!("b.eq {wrapper_ok_label}"));               // success: reconcile the position
    // See the fseek half: a refused direct zip stream joins php's caller-named refusal.
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // the opaque stream handle
    abi::emit_call_label(ctx.emitter, "__rt_stream_state");                     // resolve its recorded wrapper identity
    ctx.emitter.instruction(&format!("cbz x0, {wrapper_refused_label}"));       // stale handle: silent false
    ctx.emitter.instruction(&format!(
        "ldr x9, [x0, #{}]",
        crate::codegen_support::runtime::resources::layout::STREAM_WRAPPER_ID_OFFSET
    ));                                                                         // which wrapper opened it
    ctx.emitter.instruction(&format!("cmp x9, {}", crate::codegen_support::runtime::io::WRAPPER_ID_ZIP)); // the direct zip wrapper?
    ctx.emitter.instruction(&format!("b.ne {wrapper_refused_label}"));          // other wrappers already warned
    // See the fseek arm: the caller's refusal sits outside this 16-byte rewind frame.
    ctx.emitter.instruction("add sp, sp, #16");                                 // release the rewind scratch before the refusal
    ctx.emitter.instruction(&format!("b {refused_label}"));                     // → php's caller-named refusal line
    ctx.emitter.label(&wrapper_ok_label);
    ctx.emitter.instruction("ldr x1, [sp, #8]");                                // the synthetic wrapper fd
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // the opaque stream handle
    emit_wrapper_seek_head_aarch64(ctx, true);
    abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_seek_reconcile");      // 0, or -1 with php's warning
    // A seek starts the reading again, so php discards the end-of-file answer the read left
    // behind — the native path above has always done this, and the wrapper path never did.
    // The verdict rides in the slot the descriptor used; x19/rbx hold live allocator state.
    ctx.emitter.instruction("str x0, [sp, #8]");                                // the reconciliation verdict
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // the opaque stream handle
    ctx.emitter.instruction("mov x1, #0");                                      // move the value
    abi::emit_call_label(ctx.emitter, "__rt_stream_eof_set");
    ctx.emitter.instruction("ldr x0, [sp, #8]");                                // load the field
    // Only THIS arm answers 0/-1; the native path above already produced the bool and jumps
    // straight to the label below, so the conversion cannot live there.
    ctx.emitter.instruction("cmp x0, #0");                                      // compare against the expected value
    ctx.emitter.instruction("cset x0, eq");                                     // rewind answers a bool
    ctx.emitter.instruction(&format!("b {}", after_dispatch_label));            // branch to {}
    ctx.emitter.label(&wrapper_refused_label);
    ctx.emitter.instruction("mov x0, #0");                                      // the wrapper refused: rewind is false
    ctx.emitter.label(&after_dispatch_label);
    ctx.emitter.instruction("add sp, sp, #16");                                 // release rewind scratch storage
}

/// Emits the Linux x86_64 `rewind()` libc path and boolean result.
pub(super) fn lower_rewind_x86_64(
    ctx: &mut FunctionContext<'_>,
    success_label: &str,
    done_label: &str,
    refused_label: &str,
) {
    let wrapper_label = ctx.next_label("rewind_user_wrapper");
    let after_dispatch_label = ctx.next_label("rewind_after_dispatch");
    ctx.emitter.instruction("sub rsp, 16");                                     // preserve the opaque handle across descriptor lookup
    ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");                    // save the opaque stream handle
    ctx.emitter.instruction("mov rdi, rax");                                    // pass the opaque handle to descriptor lookup
    abi::emit_call_label(ctx.emitter, "__rt_stream_fd");
    ctx.emitter.instruction("mov rdi, rax");                                    // pass the resolved backend descriptor to lseek
    ctx.emitter.instruction("mov r9d, 0x40000000");                             // materialize USER_WRAPPER_FD_BASE for synthetic handles
    ctx.emitter.instruction("cmp rdi, r9");                                     // test whether this stream is a userspace-wrapper handle
    ctx.emitter.instruction(&format!("jb {}", success_label));                  // descriptors below the wrapper range use native lseek
    crate::codegen_support::runtime::io::emit_load_handles_cap(ctx.emitter, "r10");
    ctx.emitter.instruction("add r10, r9");                                     // wrapper range end = USER_WRAPPER_FD_BASE + handle capacity
    ctx.emitter.instruction("cmp rdi, r10");                                    // is the backend above the wrapper range?
    ctx.emitter.instruction(&format!("jb {}", wrapper_label));                  // dispatch wrapper backends to stream_seek
    ctx.emitter.label(success_label);
    ctx.emitter.instruction("xor esi, esi");                                    // use offset 0 for rewind
    ctx.emitter.instruction("xor edx, edx");                                    // use SEEK_SET for rewind
    ctx.emitter.instruction("call lseek");                                      // rewind the stream through libc lseek()
    ctx.emitter.instruction("cmp rax, 0");                                      // test whether lseek returned a non-negative offset
    ctx.emitter.instruction(&format!("jge {}", done_label));                    // continue only when rewind succeeds
    ctx.emitter.instruction("xor eax, eax");                                    // rewind returns false when lseek fails
    ctx.emitter.instruction(&format!("jmp {}", after_dispatch_label));          // skip EOF reset after a failed rewind
    ctx.emitter.label(done_label);
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // reload the opaque stream handle
    ctx.emitter.instruction("xor esi, esi");                                    // a rewind always lands at offset zero
    abi::emit_call_label(ctx.emitter, "__rt_stream_filtered_pos_set");          // php's position restarts from there too
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // reload the opaque stream handle
    ctx.emitter.instruction("xor esi, esi");                                    // clear the EOF state after rewinding
    abi::emit_call_label(ctx.emitter, "__rt_stream_eof_set");
    ctx.emitter.instruction("mov rax, 1");                                      // rewind returns true after a successful seek
    ctx.emitter.instruction(&format!("jmp {}", after_dispatch_label));          // skip wrapper stream_seek after the native path
    ctx.emitter.label(&wrapper_label);
    ctx.emitter.instruction("xor esi, esi");                                    // pass offset 0 to wrapper stream_seek
    ctx.emitter.instruction("xor edx, edx");                                    // pass SEEK_SET to wrapper stream_seek
    ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdi");                    // the synthetic wrapper fd
    abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_fseek");
    // See the AArch64 counterpart: `rewind()` needs the same position reconciliation `fseek()` does.
    let wrapper_refused_label = ctx.next_label("rewind_wrapper_refused_x86");
    let wrapper_ok_label = ctx.next_label("rewind_wrapper_ok_x86");
    ctx.emitter.instruction("cmp rax, 0");                                      // wrapper fseek returns zero on success
    ctx.emitter.instruction(&format!("je {wrapper_ok_label}"));                 // success: reconcile the position
    // See the fseek half: a refused direct zip stream joins php's caller-named refusal.
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the opaque stream handle
    abi::emit_call_label(ctx.emitter, "__rt_stream_state");                     // resolve its recorded wrapper identity
    ctx.emitter.instruction("test rax, rax");                                   // stale handle?
    ctx.emitter.instruction(&format!("jz {wrapper_refused_label}"));            // silent false
    ctx.emitter.instruction(&format!(
        "mov r10, QWORD PTR [rax + {}]",
        crate::codegen_support::runtime::resources::layout::STREAM_WRAPPER_ID_OFFSET
    ));                                                                         // which wrapper opened it
    ctx.emitter.instruction(&format!("cmp r10, {}", crate::codegen_support::runtime::io::WRAPPER_ID_ZIP)); // the direct zip wrapper?
    ctx.emitter.instruction(&format!("jne {wrapper_refused_label}"));           // other wrappers already warned
    // See the fseek arm: the caller's refusal sits outside this 16-byte rewind frame.
    ctx.emitter.instruction("add rsp, 16");                                     // release the rewind scratch before the refusal
    ctx.emitter.instruction(&format!("jmp {refused_label}"));                   // → php's caller-named refusal line
    ctx.emitter.label(&wrapper_ok_label);
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                    // the synthetic wrapper fd
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the opaque stream handle
    emit_wrapper_seek_head_x86_64(ctx, true);
    abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_seek_reconcile");      // 0, or -1 with php's warning
    // A seek starts the reading again, so php discards the end-of-file answer the read left
    // behind — the native path above has always done this, and the wrapper path never did.
    // The verdict rides in the slot the descriptor used; x19/rbx hold live allocator state.
    ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rax");                    // the reconciliation verdict
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the opaque stream handle
    ctx.emitter.instruction("mov rsi, 0");                                      // move the value
    abi::emit_call_label(ctx.emitter, "__rt_stream_eof_set");
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                    // move the value
    // Only THIS arm answers 0/-1; the native path above already produced the bool and jumps
    // straight to the label below, so the conversion cannot live there.
    ctx.emitter.instruction("cmp rax, 0");                                      // compare against the expected value
    ctx.emitter.instruction("sete al");                                         // rewind answers a bool
    ctx.emitter.instruction("movzx eax, al");                                   // load the field
    ctx.emitter.instruction(&format!("jmp {}", after_dispatch_label));          // branch to {}
    ctx.emitter.label(&wrapper_refused_label);
    ctx.emitter.instruction("xor eax, eax");                                    // the wrapper refused: rewind is false
    ctx.emitter.label(&after_dispatch_label);
    ctx.emitter.instruction("add rsp, 16");                                     // release rewind scratch storage
}

/// Materializes `file_put_contents` arguments for the ARM64 runtime ABI.
pub(super) fn lower_file_put_contents_arm64(
    ctx: &mut FunctionContext<'_>,
    path: ValueId,
    data: ValueId,
    flags: Option<ValueId>,
    helper: &str,
) -> Result<()> {
    // `$flags` is resolved FIRST: an unboxing cast clobbers the argument registers, so it
    // cannot run once the two strings are staged.
    if let Some(flags) = flags {
        resolve_int_operand_to_result(ctx, flags, "file_put_contents flags")?;
        abi::emit_push_reg(ctx.emitter, "x0");
    }
    load_string_to_result(ctx, path, "file_put_contents filename")?;
    abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
    super::phar_write::load_file_put_contents_payload(ctx, data)?;
    ctx.emitter.instruction("mov x3, x1");                                      // pass the data pointer in the runtime helper's second string slot
    ctx.emitter.instruction("mov x4, x2");                                      // pass the data length in the runtime helper's second string slot
    abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
    if flags.is_some() {
        abi::emit_pop_reg(ctx.emitter, "x5");                                   // reload the resolved PHP flags as the helper's fifth argument
    }
    abi::emit_call_label(ctx.emitter, helper);
    Ok(())
}

/// Materializes `file_put_contents` arguments for the Linux x86_64 runtime ABI.
pub(super) fn lower_file_put_contents_x86_64(
    ctx: &mut FunctionContext<'_>,
    path: ValueId,
    data: ValueId,
    flags: Option<ValueId>,
    helper: &str,
) -> Result<()> {
    // `$flags` is resolved FIRST: an unboxing cast clobbers the argument registers, so it
    // cannot run once the two strings are staged.
    if let Some(flags) = flags {
        resolve_int_operand_to_result(ctx, flags, "file_put_contents flags")?;
        abi::emit_push_reg(ctx.emitter, "rax");
    }
    load_string_to_result(ctx, path, "file_put_contents filename")?;
    abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
    super::phar_write::load_file_put_contents_payload(ctx, data)?;
    ctx.emitter.instruction("mov rdi, rax");                                    // pass the data pointer while the filename remains on the temporary stack
    ctx.emitter.instruction("mov rsi, rdx");                                    // pass the data length while the filename remains on the temporary stack
    abi::emit_pop_reg_pair(ctx.emitter, "rax", "rdx");
    if flags.is_some() {
        abi::emit_pop_reg(ctx.emitter, "r8");                                   // reload the resolved PHP flags as the helper's flags argument
    }
    abi::emit_call_label(ctx.emitter, helper);
    Ok(())
}

/// Materializes and hashes `hash_file()` arguments on AArch64.
pub(super) fn lower_hash_file_aarch64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    fail: &str,
    done: &str,
) -> Result<()> {
    super::super::strings::load_string_arg_to_regs(ctx, inst, 0, "hash_file", "x1", "x2")?;
    ctx.emitter.instruction("stp x1, x2, [sp, #-16]!");                         // preserve the algorithm string while materializing the filename
    super::super::strings::load_string_arg_to_regs(ctx, inst, 1, "hash_file", "x1", "x2")?;
    // A DIRECTORY opens successfully but every read fails. `__rt_file_get_contents_maybe_url`
    // answers the empty string php's file_get_contents() shows, so it cannot tell hash_file()
    // this is a failure; php-src's hash extension checks the stream copy result and returns
    // false. Probe the native directory case before reading.
    let dir_fail = ctx.next_label("hash_file_dir_fail");
    ctx.emitter.instruction("stp x1, x2, [sp, #-16]!");                         // preserve the filename across the directory probe
    abi::emit_call_label(ctx.emitter, "__rt_is_dir_core");
    ctx.emitter.instruction(&format!("cbnz x0, {}", dir_fail));                 // a directory is a failed read for hash_file()
    ctx.emitter.instruction("ldp x1, x2, [sp], #16");                           // restore the filename after the probe
    ctx.emitter.instruction("stp x1, x2, [sp, #-16]!");                         // preserve the filename string while materializing the binary flag
    super::super::strings::materialize_truthy_flag(ctx, inst, 2, "hash_file")?;
    ctx.emitter.instruction("str x0, [sp, #-16]!");                             // preserve the raw-output flag after all PHP arguments are materialized
    ctx.emitter.instruction("ldp x1, x2, [sp, #16]");                           // reload the filename string for the file reader helper
    abi::emit_call_label(ctx.emitter, "__rt_file_get_contents_maybe_url");
    ctx.emitter.instruction(&format!("cbz x1, {}", fail));                      // null file bytes mean the file could not be read
    ctx.emitter.instruction("mov x3, x1");                                      // pass file bytes as the hash data pointer
    ctx.emitter.instruction("mov x4, x2");                                      // pass file byte count as the hash data length
    ctx.emitter.instruction("ldr x5, [sp]");                                    // restore the raw-output flag into the hash ABI register
    ctx.emitter.instruction("ldp x1, x2, [sp, #32]");                           // restore the hash algorithm string
    ctx.emitter.instruction("add sp, sp, #48");                                 // discard saved algorithm, filename, and flag slots
    crate::codegen::hash_crypto::publish_elephc_crypto_function_pointers(
        ctx.emitter,
    );
    abi::emit_call_label(ctx.emitter, "__rt_hash");
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    ctx.emitter.instruction(&format!("b {}", done));                            // proceed to box the digest string
    ctx.emitter.label(fail);
    ctx.emitter.instruction("add sp, sp, #48");                                 // discard saved hash_file arguments on the failure path
    ctx.emitter.instruction("mov x1, #0");                                      // null pointer asks the common boxer to return PHP false
    ctx.emitter.instruction("mov x2, #0");                                      // clear the unused string length for the failure sentinel
    ctx.emitter.instruction(&format!("b {}", done));                            // join the shared result label
    ctx.emitter.label(&dir_fail);
    ctx.emitter.instruction("add sp, sp, #16");                                 // drop the saved filename pair
    ctx.emitter.instruction("add sp, sp, #16");                                 // drop the saved algorithm pair
    super::fopen_core::emit_static_diag_warning(
        ctx,
        "Notice: hash_file(): Read of 8192 bytes failed with errno=21 Is a directory\n",
    );
    ctx.emitter.instruction("mov x1, #0");                                      // null pointer asks the common boxer to return PHP false
    ctx.emitter.instruction("mov x2, #0");                                      // clear the unused string length for the failure sentinel
    ctx.emitter.label(done);
    Ok(())
}

/// Materializes and hashes `hash_file()` arguments on Linux x86_64.
pub(super) fn lower_hash_file_x86_64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    fail: &str,
    done: &str,
) -> Result<()> {
    super::super::strings::load_string_arg_to_regs(ctx, inst, 0, "hash_file", "rax", "rdx")?;
    abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
    super::super::strings::load_string_arg_to_regs(ctx, inst, 1, "hash_file", "rax", "rdx")?;
    // See the AArch64 arm: a directory is a failed read for hash_file(), although
    // file_get_contents() renders the same read failure as an empty string.
    let dir_fail = ctx.next_label("hash_file_dir_fail_x");
    abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
    abi::emit_call_label(ctx.emitter, "__rt_is_dir_core");
    ctx.emitter.instruction("test eax, eax");                                   // is the path a native directory?
    ctx.emitter.instruction(&format!("jnz {}", dir_fail));                      // a directory never produces file bytes
    abi::emit_pop_reg_pair(ctx.emitter, "rax", "rdx");                          // restore the filename after the probe
    abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
    super::super::strings::materialize_truthy_flag(ctx, inst, 2, "hash_file")?;
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");                   // reload the filename pointer for the file reader helper
    ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 24]");                   // reload the filename length for the file reader helper
    abi::emit_call_label(ctx.emitter, "__rt_file_get_contents_maybe_url");
    ctx.emitter.instruction("test rax, rax");                                   // null file bytes mean the file could not be read
    ctx.emitter.instruction(&format!("jz {}", fail));                           // return PHP false for unreadable files
    ctx.emitter.instruction("mov rdi, rax");                                    // pass file bytes as the hash data pointer
    ctx.emitter.instruction("mov rsi, rdx");                                    // pass file byte count as the hash data length
    ctx.emitter.instruction("mov r10, QWORD PTR [rsp]");                        // restore the raw-output flag into the hash ABI register
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                   // restore the algorithm string pointer
    ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 40]");                   // restore the algorithm string length
    ctx.emitter.instruction("add rsp, 48");                                     // discard saved algorithm, filename, and flag slots
    crate::codegen::hash_crypto::publish_elephc_crypto_function_pointers(
        ctx.emitter,
    );
    abi::emit_call_label(ctx.emitter, "__rt_hash");
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    ctx.emitter.instruction(&format!("jmp {}", done));                          // proceed to box the digest string
    ctx.emitter.label(fail);
    ctx.emitter.instruction("add rsp, 48");                                     // discard saved hash_file arguments on the failure path
    ctx.emitter.instruction("xor eax, eax");                                    // null pointer asks the common boxer to return PHP false
    ctx.emitter.instruction("xor edx, edx");                                    // clear the unused string length for the failure sentinel
    ctx.emitter.instruction(&format!("jmp {}", done));                          // join the shared result label
    ctx.emitter.label(&dir_fail);
    ctx.emitter.instruction("add rsp, 16");                                     // drop the saved filename pair
    ctx.emitter.instruction("add rsp, 16");                                     // drop the saved algorithm pair
    super::fopen_core::emit_static_diag_warning(
        ctx,
        "Notice: hash_file(): Read of 8192 bytes failed with errno=21 Is a directory\n",
    );
    ctx.emitter.instruction("xor eax, eax");                                    // null pointer asks the common boxer to return PHP false
    ctx.emitter.instruction("xor edx, edx");                                    // clear the unused string length for the failure sentinel
    ctx.emitter.label(done);
    Ok(())
}

