//! Purpose:
//! Emits the `__rt_stream_select` runtime helper, which waits for readability,
//! writability, or exceptional conditions across descriptor sets.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - macOS uses `select` (5 args, `timeval`); Linux uses `pselect6` (6 args,
//!   `timespec` + signal mask). The helper sets up six argument registers so a
//!   single `svc` works after `linux_transform` remaps the syscall number.
//! - Descriptor sets are word-0-only bitmaps: descriptors must be below 64.
//! - A set passed as `null` arrives as a zero array pointer and is skipped on both passes.
//!   The three resource arrays are compacted in place to the ready subset.
//! - When a read stream still holds unread read-ahead bytes, the call follows PHP's
//!   `stream_array_emulate_read_fd_set`: no wait happens, only the buffered read streams are
//!   reported (the count is the number of read array entries kept, as in PHP), and the
//!   write and except arrays come back empty.

use elephc_memoir::{buffers::stream_tables, values::packed_slots};

use crate::codegen_support::{emit::Emitter, platform::{Arch, Platform}};
use crate::codegen_support::fd_tables::{self, FdTable};

/// stream_select: select across three resource arrays, compacting each to the
/// ready subset and returning the number of ready descriptors.
/// Input:  AArch64 x0/x1/x2 = read/write/except arrays, x3 = seconds, x4 = microseconds
///         x86_64  rdi/rsi/rdx = read/write/except arrays, rcx = seconds, r8 = microseconds
/// Output: the count of ready descriptors, or -1 on failure
pub fn emit_stream_select(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stream_select_linux_x86_64(emitter);
        return;
    }

    let linux = emitter.target.platform == Platform::Linux;

    emitter.blank();
    emitter.comment("--- runtime: stream_select ---");
    emitter.label_global("__rt_stream_select");

    // Frame (160 bytes): [0]=read_arr [8]=write_arr [16]=except_arr
    //   [24]=read_fds [32]=write_fds [40]=except_fds (word-0 bitmaps)
    //   [48]=timeout.sec [56]=timeout.frac [64]=ready count [72]=buffered-read bitmap
    //   [80]=x29 [88]=x30
    //   [96..152]=loop-register spill slots saved across __rt_user_wrapper_stream_cast
    emitter.instruction("sub sp, sp, #160");                                    // allocate the select state frame
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the read resource array
    emitter.instruction("str x1, [sp, #8]");                                    // save the write resource array
    emitter.instruction("str x2, [sp, #16]");                                   // save the except resource array
    emitter.instruction("str x3, [sp, #48]");                                   // timeout seconds field

    // -- timeout fractional field: timeval microseconds vs timespec nanoseconds --
    if linux {
        emitter.instruction("mov x9, #1000");                                   // a microsecond holds 1000 nanoseconds
        emitter.instruction("mul x4, x4, x9");                                  // convert microseconds to timespec nanoseconds
    }
    emitter.instruction("str x4, [sp, #56]");                                   // timeout fractional field

    // -- clear the three word-0 descriptor bitmaps --
    emitter.instruction("str xzr, [sp, #24]");                                  // clear the read descriptor bitmap
    emitter.instruction("str xzr, [sp, #32]");                                  // clear the write descriptor bitmap
    emitter.instruction("str xzr, [sp, #40]");                                  // clear the except descriptor bitmap
    emitter.instruction("str xzr, [sp, #72]");                                  // clear the buffered-read bitmap

    for (arr_off, fds_off, suffix) in [(0, 24, "r"), (8, 32, "w"), (16, 40, "e")] {
        emit_build_fdset_aarch64(emitter, arr_off, fds_off, suffix);
    }
    // -- buffered read streams are ready at once and the wait is skipped (PHP's emulation) --
    emitter.instruction("ldr x9, [sp, #72]");                                   // buffered-read bitmap
    emitter.instruction("cbz x9, __rt_stream_select_wait");                     // nothing buffered: wait on the descriptors
    emitter.instruction("str x9, [sp, #24]");                                   // only the buffered read streams are reported
    emitter.instruction("str xzr, [sp, #32]");                                  // the write set comes back empty
    emitter.instruction("str xzr, [sp, #40]");                                  // and so does the except set
    emitter.instruction("mov x0, #0");                                          // the count is taken from the compacted read array
    emitter.instruction("b __rt_stream_select_waited");                         // skip the wait
    emitter.label("__rt_stream_select_wait");

    // -- select(nfds=64, read, write, except, timeout, sigmask) --
    emitter.instruction("mov x0, #64");                                         // nfds: examine descriptors 0..63
    emitter.instruction("add x1, sp, #24");                                     // read descriptor bitmap pointer
    emitter.instruction("add x2, sp, #32");                                     // write descriptor bitmap pointer
    emitter.instruction("add x3, sp, #40");                                     // except descriptor bitmap pointer
    emitter.instruction("add x4, sp, #48");                                     // timeout struct pointer
    emitter.instruction("mov x5, #0");                                          // signal mask pointer (NULL); ignored by macOS select
    emitter.syscall(93);
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative result means failure
    }
    emitter.instruction(&emitter.platform.branch_on_syscall_success("__rt_stream_select_waited")); // keep the ready count
    emitter.instruction("mov x0, #-1");                                         // normalize a failed wait to -1
    emitter.label("__rt_stream_select_waited");
    emitter.instruction("str x0, [sp, #64]");                                   // save the ready descriptor count

    for (arr_off, fds_off, suffix) in [(0, 24, "r"), (8, 32, "w"), (16, 40, "e")] {
        emit_compact_aarch64(emitter, arr_off, fds_off, suffix);
    }
    // -- PHP counts the read array entries kept, so a stream listed twice counts twice --
    emitter.instruction("ldr x9, [sp, #72]");                                   // buffered-read bitmap
    emitter.instruction("cbz x9, __rt_stream_select_return");                   // a real wait reports the descriptor count
    emitter.instruction("ldr x9, [sp, #0]");                                    // compacted read array
    emitter.instruction("ldr x10, [x9]");                                       // entries left in it
    emitter.instruction("str x10, [sp, #64]");                                  // return that count
    emitter.label("__rt_stream_select_return");

    emitter.instruction("ldr x0, [sp, #64]");                                   // return the ready descriptor count
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #160");                                    // release the select state frame
    emitter.instruction("ret");                                                 // return to the caller
}

/// Set one bit per in-range descriptor of `arr` into the word-0 bitmap at `fds_off`.
/// Handles raw-int resource arrays and canonical Mixed-layout arrays whose slots
/// hold Mixed cells with the descriptor in their low payload word.
fn emit_build_fdset_aarch64(emitter: &mut Emitter, arr_off: i64, fds_off: i64, suffix: &str) {
    let loop_l = format!("__rt_stream_select_build_{}_loop", suffix);
    let next_l = format!("__rt_stream_select_build_{}_next", suffix);
    let unbox_l = format!("__rt_stream_select_build_{}_unbox", suffix);
    let after_unbox_l = format!("__rt_stream_select_build_{}_after_unbox", suffix);
    let done_l = format!("__rt_stream_select_build_{}_done", suffix);

    emitter.instruction(&format!("ldr x9, [sp, #{}]", arr_off));                // load the resource array pointer
    emitter.instruction(&format!("cbz x9, {}", done_l));                        // a null set (no array) adds no descriptors
    elephc_memoir::values::packed_slots::emit_load_length(emitter, "x10", "x9"); // load the array length
    elephc_memoir::heap_kind::emit_load_metadata(emitter, "x4", "x9");
    elephc_memoir::values::array_header::emit_extract_value_tag_aarch64(emitter, "x4", "x4");
    emitter.instruction("mov x11, #0");                                         // descriptor index
    emitter.label(&loop_l);
    emitter.instruction("cmp x11, x10");                                        // have all descriptors been scanned?
    emitter.instruction(&format!("b.ge {}", done_l));                           // bitmap is fully built
    packed_slots::emit_load_indexed_word(emitter, "x9", "x11", "x13", "x12");
    elephc_memoir::emit_compare_array_value_type(emitter, "x4", elephc_memoir::ValueTag::MIXED); // is this a Mixed-boxed indexed array?
    emitter.instruction(&format!("b.eq {}", unbox_l));                          // unbox the Mixed cell to get the underlying fd
    emitter.instruction(&format!("b {}", after_unbox_l));                       // raw-int array: x13 already holds the fd
    emitter.label(&unbox_l);
    emitter.instruction(&format!("cbz x13, {}", next_l));                       // null Mixed cell → skip the descriptor
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x13", "x13");
    emitter.label(&after_unbox_l);
    // -- resolve synthetic user-wrapper fds to a real selectable fd via stream_cast --
    let cast_skip_l = format!("__rt_stream_select_build_{}_castskip", suffix);
    stream_tables::emit_branch_if_not_wrapper_fd(emitter, "x13", &cast_skip_l);
    emitter.instruction("str x9, [sp, #96]");                                   // spill the array pointer across the cast call
    emitter.instruction("str x10, [sp, #104]");                                 // spill the array length
    emitter.instruction("str x11, [sp, #112]");                                 // spill the descriptor index
    emitter.instruction("str x4, [sp, #120]");                                  // spill the value_type tag
    emitter.instruction("mov x0, x13");                                         // synthetic fd → stream_cast argument
    emitter.instruction("mov x1, #3");                                          // STREAM_CAST_FOR_SELECT
    emitter.instruction("bl __rt_user_wrapper_stream_cast");                    // resolve to the wrapper's underlying fd (or -1)
    emitter.instruction("mov x13, x0");                                         // adopt the resolved descriptor
    emitter.instruction("ldr x9, [sp, #96]");                                   // reload the array pointer
    emitter.instruction("ldr x10, [sp, #104]");                                 // reload the array length
    emitter.instruction("ldr x11, [sp, #112]");                                 // reload the descriptor index
    emitter.instruction("ldr x4, [sp, #120]");                                  // reload the value_type tag
    emitter.label(&cast_skip_l);
    emitter.instruction("cmp x13, #0");                                         // is the descriptor negative?
    emitter.instruction(&format!("b.lt {}", next_l));                           // skip descriptors that cannot be set
    emitter.instruction("cmp x13, #64");                                        // is the descriptor outside the word-0 range?
    emitter.instruction(&format!("b.ge {}", next_l));                           // skip out-of-range descriptors
    emitter.instruction("mov x14, #1");                                         // bit seed for the descriptor
    emitter.instruction("lsl x14, x14, x13");                                   // shift the bit into the descriptor position
    emitter.instruction(&format!("ldr x15, [sp, #{}]", fds_off));               // load the current bitmap word
    emitter.instruction("orr x15, x15, x14");                                   // set the descriptor bit
    emitter.instruction(&format!("str x15, [sp, #{}]", fds_off));               // store the updated bitmap word
    if suffix == "r" {
        // -- unread filtered read-ahead bytes make the stream readable right away --
        fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x13", "x5", "x6");
        emitter.instruction("ldr x5, [x5]");                                    // read-ahead block of this fd (0 = never buffered)
        emitter.instruction(&format!("cbz x5, {}", next_l));                    // nothing buffered
        emitter.instruction("ldp x6, x7, [x5]");                                // read and end cursors
        emitter.instruction("cmp x6, x7");                                      // unread filtered bytes?
        emitter.instruction(&format!("b.hs {}", next_l));                       // drained: wait on the descriptor
        emitter.instruction("ldr x15, [sp, #72]");                              // buffered-read bitmap
        emitter.instruction("orr x15, x15, x14");                               // mark this stream ready
        emitter.instruction("str x15, [sp, #72]");                              // publish the buffered-read bitmap
    }
    emitter.label(&next_l);
    emitter.instruction("add x11, x11, #1");                                    // advance to the next descriptor
    emitter.instruction(&format!("b {}", loop_l));                              // continue scanning the array
    emitter.label(&done_l);
}

/// Compact `arr` in place to the descriptors whose bit survives in the bitmap.
/// Handles both raw-int arrays and Mixed-boxed arrays: for Mixed slots, the
/// underlying fd is read from `[slot, #8]` for the bitmap check, but the
/// slot itself (the Mixed* cell) is what gets retained in the compacted
/// prefix so the caller's array keeps its boxed contents.
fn emit_compact_aarch64(emitter: &mut Emitter, arr_off: i64, fds_off: i64, suffix: &str) {
    let loop_l = format!("__rt_stream_select_keep_{}_loop", suffix);
    let next_l = format!("__rt_stream_select_keep_{}_next", suffix);
    let unbox_l = format!("__rt_stream_select_keep_{}_unbox", suffix);
    let after_unbox_l = format!("__rt_stream_select_keep_{}_after_unbox", suffix);
    let done_l = format!("__rt_stream_select_keep_{}_done", suffix);
    let absent_l = format!("__rt_stream_select_keep_{}_absent", suffix);
    let discard_l = format!("__rt_stream_select_keep_{}_discard", suffix);
    let kept_l = format!("__rt_stream_select_keep_{}_kept", suffix);

    emitter.instruction(&format!("ldr x9, [sp, #{}]", arr_off));                // load the resource array pointer
    emitter.instruction(&format!("cbz x9, {}", absent_l));                      // a null set has no array to compact
    elephc_memoir::values::packed_slots::emit_load_length(emitter, "x10", "x9"); // load the array length
    emitter.instruction(&format!("ldr x14, [sp, #{}]", fds_off));               // load the post-select bitmap word
    elephc_memoir::heap_kind::emit_load_metadata(emitter, "x4", "x9");
    elephc_memoir::values::array_header::emit_extract_value_tag_aarch64(emitter, "x4", "x4");
    emitter.instruction("mov x11, #0");                                         // source descriptor index
    emitter.instruction("mov x13, #0");                                         // destination (kept) descriptor index
    emitter.label(&loop_l);
    emitter.instruction("cmp x11, x10");                                        // have all descriptors been scanned?
    emitter.instruction(&format!("b.ge {}", done_l));                           // compaction is complete
    packed_slots::emit_load_indexed_word(emitter, "x9", "x11", "x15", "x12");
    emitter.instruction("mov x16, x15");                                        // copy for fd extraction; x15 stays the slot's stored value
    elephc_memoir::emit_compare_array_value_type(emitter, "x4", elephc_memoir::ValueTag::MIXED); // is this a Mixed-boxed indexed array?
    emitter.instruction(&format!("b.eq {}", unbox_l));                          // unbox the Mixed cell to get the underlying fd
    emitter.instruction(&format!("b {}", after_unbox_l));                       // raw-int array: x16 already holds the fd
    emitter.label(&unbox_l);
    emitter.instruction(&format!("cbz x16, {}", next_l));                       // null Mixed cell → drop the slot
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x16", "x16");
    emitter.label(&after_unbox_l);
    // -- resolve synthetic user-wrapper fds to the same real fd used at build --
    let cast_skip_l = format!("__rt_stream_select_keep_{}_castskip", suffix);
    stream_tables::emit_branch_if_not_wrapper_fd(emitter, "x16", &cast_skip_l);
    emit_compact_aarch64_spills(emitter, false);
    emitter.instruction("mov x0, x16");                                         // synthetic fd → stream_cast argument
    emitter.instruction("mov x1, #3");                                          // STREAM_CAST_FOR_SELECT
    emitter.instruction("bl __rt_user_wrapper_stream_cast");                    // resolve to the wrapper's underlying fd (idempotent with build)
    emitter.instruction("mov x16, x0");                                         // adopt the resolved descriptor
    emit_compact_aarch64_spills(emitter, true);
    emitter.label(&cast_skip_l);
    emitter.instruction("cmp x16, #0");                                         // is the descriptor negative?
    emitter.instruction(&format!("b.lt {discard_l}"));                          // drop descriptors that were never set
    emitter.instruction("cmp x16, #64");                                        // is the descriptor outside the word-0 range?
    emitter.instruction(&format!("b.ge {discard_l}"));                          // drop out-of-range descriptors
    emitter.instruction("lsr x6, x14, x16");                                    // shift the descriptor bit to position 0
    emitter.instruction("and x6, x6, #1");                                      // isolate the descriptor's ready bit
    emitter.instruction(&format!("cbz x6, {discard_l}"));                       // drop descriptors that are not ready
    packed_slots::emit_transfer_word_for_compaction(emitter, "x9", "x11", "x13", "x15", "x12", &kept_l);
    emitter.label(&kept_l);
    emitter.instruction("add x13, x13, #1");                                    // advance the kept-descriptor index
    emitter.instruction(&format!("b {next_l}"));                                // advance without retiring the transferred descriptor
    emitter.label(&discard_l);
    elephc_memoir::emit_compare_array_value_type(emitter, "x4", elephc_memoir::ValueTag::MIXED); // only a boxed descriptor slot owns a cell
    emitter.instruction(&format!("b.ne {next_l}"));                             // scalar descriptors carry no cell to release
    emit_compact_aarch64_spills(emitter, false);
    packed_slots::emit_drop_mixed_word_for_compaction(emitter, "x9", "x11", "x15", "x12");
    emit_compact_aarch64_spills(emitter, true);
    emitter.label(&next_l);
    emitter.instruction("add x11, x11, #1");                                    // advance to the next source descriptor
    emitter.instruction(&format!("b {}", loop_l));                              // continue compacting the array
    emitter.label(&done_l);
    elephc_memoir::values::packed_slots::emit_publish_length(emitter, "x9", "x13"); // store the compacted array length
    emitter.label(&absent_l);
}

/// Stores or reloads compaction state across a wrapper callback or descriptor release.
fn emit_compact_aarch64_spills(emitter: &mut Emitter, reload: bool) {
    let operation = if reload { "ldr" } else { "str" };
    for (register, offset) in [
        ("x9", 96), ("x10", 104), ("x11", 112), ("x13", 120),
        ("x15", 128), ("x14", 136), ("x4", 144),
    ] {
        emitter.instruction(&format!("{operation} {register}, [sp, #{offset}]")); // preserve the compaction cursor across the call
    }
}

/// Emits the Linux x86_64 stream runtime helper for stream select.
fn emit_stream_select_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_select ---");
    emitter.label_global("__rt_stream_select");

    // Frame (rbp-relative): [-8]=read_arr [-16]=write_arr [-24]=except_arr
    //   [-32]=read_fds [-40]=write_fds [-48]=except_fds
    //   [-56]=timeout.sec [-64]=timeout.nsec [-72]=ready count [-80]=buffered-read bitmap
    //   [-88..-120]=caller-saved loop registers spilled across
    //   __rt_user_wrapper_stream_cast, [-128..-136]=saved r12/r13.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 160");                                        // allocate the select state frame (incl. cast-call spill slots)
    emitter.instruction("mov QWORD PTR [rbp - 128], r12");                      // preserve the caller's callee-saved r12
    emitter.instruction("mov QWORD PTR [rbp - 136], r13");                      // preserve the caller's callee-saved r13
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the read resource array
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the write resource array
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the except resource array
    emitter.instruction("mov QWORD PTR [rbp - 56], rcx");                       // timeout seconds field
    emitter.instruction("mov rax, r8");                                         // microseconds into a scratch register
    emitter.instruction("imul rax, rax, 1000");                                 // convert microseconds to timespec nanoseconds
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // timeout nanoseconds field

    // -- clear the three word-0 descriptor bitmaps --
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // clear the read descriptor bitmap
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // clear the write descriptor bitmap
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // clear the except descriptor bitmap
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // clear the buffered-read bitmap

    for (arr_off, fds_off, suffix) in [(8, 32, "r"), (16, 40, "w"), (24, 48, "e")] {
        emit_build_fdset_x86(emitter, arr_off, fds_off, suffix);
    }
    // -- buffered read streams are ready at once and the wait is skipped (PHP's emulation) --
    emitter.instruction("mov r9, QWORD PTR [rbp - 80]");                        // buffered-read bitmap
    emitter.instruction("test r9, r9");                                         // any buffered read stream?
    emitter.instruction("jz __rt_stream_select_wait_x86");                      // nothing buffered: wait on the descriptors
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // only the buffered read streams are reported
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // the write set comes back empty
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // and so does the except set
    emitter.instruction("xor eax, eax");                                        // the count is taken from the compacted read array
    emitter.instruction("jmp __rt_stream_select_waited_x86");                   // skip the wait
    emitter.label("__rt_stream_select_wait_x86");

    // -- pselect6(nfds=64, read, write, except, timeout, sigmask) --
    emitter.instruction("mov edi, 64");                                         // nfds: examine descriptors 0..63
    emitter.instruction("lea rsi, [rbp - 32]");                                 // read descriptor bitmap pointer
    emitter.instruction("lea rdx, [rbp - 40]");                                 // write descriptor bitmap pointer
    emitter.instruction("lea r10, [rbp - 48]");                                 // except descriptor bitmap pointer
    emitter.instruction("lea r8, [rbp - 56]");                                  // timeout struct pointer
    emitter.instruction("xor r9d, r9d");                                        // signal mask pointer (NULL)
    emitter.instruction("mov eax, 270");                                        // Linux x86_64 syscall 270 = pselect6
    emitter.instruction("syscall");                                             // wait for descriptor readiness
    emitter.label("__rt_stream_select_waited_x86");
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // save the ready descriptor count

    for (arr_off, fds_off, suffix) in [(8, 32, "r"), (16, 40, "w"), (24, 48, "e")] {
        emit_compact_x86(emitter, arr_off, fds_off, suffix);
    }
    // -- PHP counts the read array entries kept, so a stream listed twice counts twice --
    emitter.instruction("cmp QWORD PTR [rbp - 80], 0");                         // any buffered read stream?
    emitter.instruction("je __rt_stream_select_return_x86");                    // a real wait reports the descriptor count
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // compacted read array
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // entries left in it
    emitter.instruction("mov QWORD PTR [rbp - 72], r10");                       // return that count
    emitter.label("__rt_stream_select_return_x86");

    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // return the ready descriptor count
    emitter.instruction("mov r13, QWORD PTR [rbp - 136]");                      // restore the caller's callee-saved r13
    emitter.instruction("mov r12, QWORD PTR [rbp - 128]");                      // restore the caller's callee-saved r12
    emitter.instruction("add rsp, 160");                                        // release the select state frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the build fdset x86 stream runtime helper.
fn emit_build_fdset_x86(emitter: &mut Emitter, arr_off: i64, fds_off: i64, suffix: &str) {
    let loop_l = format!("__rt_stream_select_build_{}_loop_x86", suffix);
    let next_l = format!("__rt_stream_select_build_{}_next_x86", suffix);
    let unbox_l = format!("__rt_stream_select_build_{}_unbox_x86", suffix);
    let after_unbox_l = format!("__rt_stream_select_build_{}_after_unbox_x86", suffix);
    let done_l = format!("__rt_stream_select_build_{}_done_x86", suffix);

    emitter.instruction(&format!("mov r11, QWORD PTR [rbp - {}]", arr_off));    // load the resource array pointer
    emitter.instruction("test r11, r11");                                       // is this set absent (a null argument)?
    emitter.instruction(&format!("jz {}", done_l));                             // a null set adds no descriptors
    elephc_memoir::values::packed_slots::emit_load_length(emitter, "rdi", "r11"); // load the array length
    elephc_memoir::heap_kind::emit_load_metadata(emitter, "r12", "r11");
    elephc_memoir::values::array_header::emit_extract_value_tag_x86_64(emitter, "r12", "r12");
    emitter.instruction("xor rsi, rsi");                                        // descriptor index
    emitter.label(&loop_l);
    emitter.instruction("cmp rsi, rdi");                                        // have all descriptors been scanned?
    emitter.instruction(&format!("jae {}", done_l));                            // bitmap is fully built
    elephc_memoir::values::packed_slots::emit_load_indexed_word(emitter, "r11", "rsi", "rdx", "r11");
    elephc_memoir::emit_compare_array_value_type(emitter, "r12", elephc_memoir::ValueTag::MIXED); // is this a Mixed-boxed indexed array?
    emitter.instruction(&format!("je {}", unbox_l));                            // unbox the Mixed cell to get the underlying fd
    emitter.instruction(&format!("jmp {}", after_unbox_l));                     // raw-int array: rdx already holds the fd
    emitter.label(&unbox_l);
    emitter.instruction("test rdx, rdx");                                       // null Mixed cell?
    emitter.instruction(&format!("jz {}", next_l));                             // null Mixed cell → skip the descriptor
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rdx", "rdx");
    emitter.label(&after_unbox_l);
    // -- resolve synthetic user-wrapper fds to a real selectable fd via stream_cast --
    let cast_skip_l = format!("__rt_stream_select_build_{}_castskip_x86", suffix);
    stream_tables::emit_branch_if_not_wrapper_fd(emitter, "rdx", &cast_skip_l);
    emitter.instruction("mov QWORD PTR [rbp - 88], r11");                       // spill the array pointer across the cast call
    emitter.instruction("mov QWORD PTR [rbp - 96], rdi");                       // spill the array length
    emitter.instruction("mov QWORD PTR [rbp - 104], rsi");                      // spill the descriptor index
    emitter.instruction("mov rdi, rdx");                                        // synthetic fd → stream_cast argument
    emitter.instruction("mov esi, 3");                                          // STREAM_CAST_FOR_SELECT
    emitter.instruction("call __rt_user_wrapper_stream_cast");                  // resolve to the wrapper's underlying fd (or -1)
    emitter.instruction("mov rdx, rax");                                        // adopt the resolved descriptor
    emitter.instruction("mov r11, QWORD PTR [rbp - 88]");                       // reload the array pointer
    emitter.instruction("mov rdi, QWORD PTR [rbp - 96]");                       // reload the array length
    emitter.instruction("mov rsi, QWORD PTR [rbp - 104]");                      // reload the descriptor index
    emitter.label(&cast_skip_l);
    emitter.instruction("cmp rdx, 0");                                          // is the descriptor negative?
    emitter.instruction(&format!("jl {}", next_l));                             // skip descriptors that cannot be set
    emitter.instruction("cmp rdx, 64");                                         // is the descriptor outside the word-0 range?
    emitter.instruction(&format!("jae {}", next_l));                            // skip out-of-range descriptors
    emitter.instruction("mov rcx, rdx");                                        // descriptor position for the shift count
    emitter.instruction("mov rax, 1");                                          // bit seed for the descriptor
    emitter.instruction("shl rax, cl");                                         // shift the bit into the descriptor position
    emitter.instruction(&format!("or QWORD PTR [rbp - {}], rax", fds_off));     // set the descriptor bit
    if suffix == "r" {
        // -- unread filtered read-ahead bytes make the stream readable right away --
        fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdx", "r8", "r9");
        emitter.instruction("mov r8, QWORD PTR [r8]");                          // read-ahead block of this fd (0 = never buffered)
        emitter.instruction("test r8, r8");                                     // was this fd ever buffered?
        emitter.instruction(&format!("jz {}", next_l));                         // nothing buffered
        emitter.instruction("mov r9, QWORD PTR [r8]");                          // read cursor
        emitter.instruction("cmp r9, QWORD PTR [r8 + 8]");                      // unread filtered bytes?
        emitter.instruction(&format!("jae {}", next_l));                        // drained: wait on the descriptor
        emitter.instruction("or QWORD PTR [rbp - 80], rax");                    // mark this stream ready
    }
    emitter.label(&next_l);
    emitter.instruction("add rsi, 1");                                          // advance to the next descriptor
    emitter.instruction(&format!("jmp {}", loop_l));                            // continue scanning the array
    emitter.label(&done_l);
}

/// Emits the compact x86 stream runtime helper.
fn emit_compact_x86(emitter: &mut Emitter, arr_off: i64, fds_off: i64, suffix: &str) {
    let loop_l = format!("__rt_stream_select_keep_{}_loop_x86", suffix);
    let next_l = format!("__rt_stream_select_keep_{}_next_x86", suffix);
    let unbox_l = format!("__rt_stream_select_keep_{}_unbox_x86", suffix);
    let after_unbox_l = format!("__rt_stream_select_keep_{}_after_unbox_x86", suffix);
    let done_l = format!("__rt_stream_select_keep_{}_done_x86", suffix);
    let absent_l = format!("__rt_stream_select_keep_{}_absent_x86", suffix);
    let discard_l = format!("__rt_stream_select_keep_{}_discard_x86", suffix);
    let kept_l = format!("__rt_stream_select_keep_{}_kept_x86", suffix);

    emitter.instruction(&format!("mov r11, QWORD PTR [rbp - {}]", arr_off));    // load the resource array pointer
    emitter.instruction("test r11, r11");                                       // is this set absent (a null argument)?
    emitter.instruction(&format!("jz {}", absent_l));                           // a null set has no array to compact
    elephc_memoir::values::packed_slots::emit_load_length(emitter, "rdi", "r11"); // load the array length
    emitter.instruction(&format!("mov r8, QWORD PTR [rbp - {}]", fds_off));     // load the post-select bitmap word
    elephc_memoir::heap_kind::emit_load_metadata(emitter, "r12", "r11");
    elephc_memoir::values::array_header::emit_extract_value_tag_x86_64(emitter, "r12", "r12");
    emitter.instruction("xor rsi, rsi");                                        // source descriptor index
    emitter.instruction("xor r9, r9");                                          // destination (kept) descriptor index
    emitter.label(&loop_l);
    emitter.instruction("cmp rsi, rdi");                                        // have all descriptors been scanned?
    emitter.instruction(&format!("jae {}", done_l));                            // compaction is complete
    elephc_memoir::values::packed_slots::emit_load_indexed_word(emitter, "r11", "rsi", "r13", "r11");
    emitter.instruction("mov rdx, r13");                                        // copy for fd extraction; r13 stays the slot's stored value
    elephc_memoir::emit_compare_array_value_type(emitter, "r12", elephc_memoir::ValueTag::MIXED); // is this a Mixed-boxed indexed array?
    emitter.instruction(&format!("je {}", unbox_l));                            // unbox the Mixed cell to get the underlying fd
    emitter.instruction(&format!("jmp {}", after_unbox_l));                     // raw-int array: rdx already holds the fd
    emitter.label(&unbox_l);
    emitter.instruction("test rdx, rdx");                                       // null Mixed cell?
    emitter.instruction(&format!("jz {}", next_l));                             // null Mixed cell → drop the slot
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rdx", "rdx");
    emitter.label(&after_unbox_l);
    // -- resolve synthetic user-wrapper fds to the same real fd used at build --
    let cast_skip_l = format!("__rt_stream_select_keep_{}_castskip_x86", suffix);
    stream_tables::emit_branch_if_not_wrapper_fd(emitter, "rdx", &cast_skip_l);
    emit_compact_x86_spills(emitter, false);
    emitter.instruction("mov rdi, rdx");                                        // synthetic fd → stream_cast argument
    emitter.instruction("mov esi, 3");                                          // STREAM_CAST_FOR_SELECT
    emitter.instruction("call __rt_user_wrapper_stream_cast");                  // resolve to the wrapper's underlying fd (idempotent with build)
    emitter.instruction("mov rdx, rax");                                        // adopt the resolved descriptor
    emit_compact_x86_spills(emitter, true);
    emitter.label(&cast_skip_l);
    emitter.instruction("cmp rdx, 0");                                          // is the descriptor negative?
    emitter.instruction(&format!("jl {discard_l}"));                            // drop descriptors that were never set
    emitter.instruction("cmp rdx, 64");                                         // is the descriptor outside the word-0 range?
    emitter.instruction(&format!("jae {discard_l}"));                           // drop out-of-range descriptors
    emitter.instruction("mov rcx, rdx");                                        // descriptor position for the shift count
    emitter.instruction("mov rax, r8");                                         // copy the bitmap word for testing
    emitter.instruction("shr rax, cl");                                         // shift the descriptor bit to position 0
    emitter.instruction("and rax, 1");                                          // isolate the descriptor's ready bit
    emitter.instruction(&format!("jz {discard_l}"));                            // drop descriptors that are not ready
    packed_slots::emit_transfer_word_for_compaction(emitter, "r11", "rsi", "r9", "r13", "r10", &kept_l);
    emitter.label(&kept_l);
    emitter.instruction("add r9, 1");                                           // advance the kept-descriptor index
    emitter.instruction(&format!("jmp {next_l}"));                              // advance without retiring the transferred descriptor
    emitter.label(&discard_l);
    elephc_memoir::emit_compare_array_value_type(emitter, "r12", elephc_memoir::ValueTag::MIXED); // only a boxed descriptor slot owns a cell
    emitter.instruction(&format!("jne {next_l}"));                              // scalar descriptors carry no cell to release
    emit_compact_x86_spills(emitter, false);
    packed_slots::emit_drop_mixed_word_for_compaction(emitter, "r11", "rsi", "r13", "r10");
    emit_compact_x86_spills(emitter, true);
    emitter.label(&next_l);
    emitter.instruction("add rsi, 1");                                          // advance to the next source descriptor
    emitter.instruction(&format!("jmp {}", loop_l));                            // continue compacting the array
    emitter.label(&done_l);
    elephc_memoir::values::packed_slots::emit_publish_length(emitter, "r11", "r9"); // store the compacted array length
    emitter.label(&absent_l);
}

/// Stores or reloads compaction state across a wrapper callback or descriptor release.
fn emit_compact_x86_spills(emitter: &mut Emitter, reload: bool) {
    for (register, offset) in [("r11", 88), ("rdi", 96), ("rsi", 104), ("r8", 112), ("r9", 120)] {
        if reload {
            emitter.instruction(&format!("mov {register}, QWORD PTR [rbp - {offset}]")); // reload the compaction cursor after the call
        } else {
            emitter.instruction(&format!("mov QWORD PTR [rbp - {offset}], {register}")); // preserve the compaction cursor across the call
        }
    }
}
