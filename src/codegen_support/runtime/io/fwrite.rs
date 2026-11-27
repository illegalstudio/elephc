//! Purpose:
//! Emits the `__rt_fwrite` runtime helper, which writes a buffer to a
//! descriptor after applying any attached write-direction stream filter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - The `fwrite` builtin emitter.
//!
//! Key details:
//! - When a write filter is attached the payload is copied into the dedicated
//!   `_stream_filter_buf` scratch, transformed in place, and written from there
//!   so the caller's string is never mutated. User-filter output owns a separate
//!   buffer that is retired after the write while preserving its result.
//! - A payload larger than the 64 KiB scratch is written unfiltered; v1 stream
//!   filters target the common small-write case.
//! - The raw `write` result is normalized to `-errno` on failure (macOS reports
//!   errno through the carry flag). Like php's `php_stdiop_write`, `EAGAIN`
//!   returns 0 and `EINTR` fails silently; any other errno is recorded with the
//!   attempted length and descriptor for PHP's write-failure notice. Only the raw
//!   syscall path records: user-wrapper, phar, TLS, and the zlib/bzip2/iconv
//!   filter helpers return their own results, and the wrapper call clears any
//!   errno a nested `fwrite()` recorded.
//! - A seekable descriptor holding unread read-ahead bytes is first moved back to the
//!   logical position and its buffer dropped (`__rt_ra_before_write`), like PHP.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::fd_tables::{self, FdTable};

use elephc_memoir::buffers::stream_scratch::CAPACITY as FILTER_BUF_SIZE;
use elephc_memoir::buffers::stream_tables;

/// Runtime word holding the errno of the last failed raw descriptor write (0 = none).
pub(crate) const WRITE_ERRNO_SYMBOL: &str = "_rt_stream_write_errno";

/// Runtime word holding the byte count the last failed raw descriptor write attempted.
pub(crate) const WRITE_LEN_SYMBOL: &str = "_rt_stream_write_len";

/// Runtime word holding the descriptor of the last failed raw descriptor write, so the
/// notice can say "Send of" for sockets like PHP's socket transport.
pub(crate) const WRITE_FD_SYMBOL: &str = "_rt_stream_write_fd";

/// `EINTR` on every supported target.
pub(crate) const EINTR: u32 = 4;

/// fwrite: write a payload to a descriptor, applying a write filter if present.
/// Input:  AArch64 x0 = fd, x1 = pointer, x2 = length
///         x86_64  rdi = fd, rsi = pointer, rdx = length
/// Output: the number of bytes written, or a negative value on failure. A failed raw
///         `write` returns `-errno` on every target (`EAGAIN` returns 0) and records
///         errno/length/fd in `_rt_stream_write_errno` / `_rt_stream_write_len` /
///         `_rt_stream_write_fd` for `__rt_stream_write_notice`.
pub fn emit_fwrite(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_fwrite_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: fwrite ---");
    emitter.label_global("__rt_fwrite");

    // -- forget any earlier failure: only this call's raw write may publish an errno --
    abi::emit_store_zero_to_symbol(emitter, WRITE_ERRNO_SYMBOL, 0);

    // -- phar:// write stream synthetic fd range (0x50000000..0x50000020) --
    emitter.instruction("mov w10, #0x5000");                                    // low half of the phar-write descriptor base
    emitter.instruction("lsl w10, w10, #16");                                   // form the full 0x50000000 phar-write descriptor base
    emitter.instruction("cmp x0, x10");                                         // is the descriptor below the phar-write range?
    emitter.instruction("b.lt __rt_fwrite_not_phar");                           // below the range: use normal stream dispatch
    emitter.instruction("add x11, x10, #32");                                   // upper bound for the 32 buffered PHAR write descriptors
    emitter.instruction("cmp x0, x11");                                         // is this inside the phar-write descriptor range?
    emitter.instruction("b.ge __rt_fwrite_not_phar");                           // above the phar-write range: use normal stream dispatch
    emitter.instruction("b __rt_phar_write_append");                            // in range: append to the phar buffer (uncond → cross-atom safe)
    emitter.label("__rt_fwrite_not_phar");

    // -- user-wrapper synthetic fd path (Phase 10 step 4) --
    emitter.instruction("mov w9, #0x4000");                                     // load the high half of USER_WRAPPER_FD_BASE = 0x40000000
    emitter.instruction("lsl w9, w9, #16");                                     // shift into bits 30..16 to form 0x40000000
    emitter.instruction("cmp x0, x9");                                          // is this a synthetic user-wrapper fd?
    emitter.instruction("b.lt __rt_fwrite_real_fd");                            // not a wrapper fd → issue the real write syscall path
    // -- wrapper fd: call stream_write, then drop any errno a nested fwrite() recorded,
    //    so the outer call never reports the inner descriptor's failure as its own --
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save frame pointer and return address around the wrapper call
    emitter.instruction("mov x29, sp");                                         // establish a frame pointer for the call
    emitter.instruction("bl __rt_user_wrapper_fwrite");                         // run the wrapper's stream_write; x0 = its result
    abi::emit_store_zero_to_symbol(emitter, WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // return the wrapper's write result
    emitter.label("__rt_fwrite_real_fd");

    // Frame (48 bytes): [0]=fd [8]=pointer [16]=length/result [24]=output owner [32..48]=FP/LR.
    emitter.instruction("sub sp, sp, #48");                                     // frame for the saved write state
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the file descriptor
    emitter.instruction("str x1, [sp, #8]");                                    // save the payload pointer
    emitter.instruction("str x2, [sp, #16]");                                   // save the payload length
    emitter.instruction("str xzr, [sp, #24]");                                  // no independent filtered output is owned yet
    emitter.instruction("bl __rt_ra_before_write");                             // rewind past unread filtered read-ahead bytes, as PHP does
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the file descriptor
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload the payload pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the payload length

    // -- look up the write filter for this descriptor --
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilters, "x0", "x9", "x10");
    emitter.instruction("ldrb w3, [x9]");                                       // write filter id for this descriptor (0 past the table)
    emitter.instruction("cbz w3, __rt_fwrite_direct");                          // no filter: write the payload directly
    emitter.instruction("cmp w3, #128");                                        // user-filter id range (>= USER_FILTER_ID_BASE)?
    emitter.instruction("b.ge __rt_fwrite_user_filter");                        // dispatch through the user filter method, then write the result
    emitter.instruction("cmp w3, #4");                                          // is the zlib.deflate write filter attached?
    emitter.instruction("b.eq __rt_fwrite_zlib");                               // hand the payload to the zlib deflate helper
    emitter.instruction("cmp w3, #10");                                         // is the bzip2.compress write filter attached?
    emitter.instruction("b.eq __rt_fwrite_bz2");                                // hand the payload to the bzip2 compress helper
    emitter.instruction("cmp w3, #12");                                         // is the convert.iconv write filter attached?
    emitter.instruction("b.eq __rt_fwrite_iconv");                              // hand the payload to the iconv write helper
    emitter.instruction(&format!("mov x9, #{}", FILTER_BUF_SIZE));              // filter scratch capacity
    emitter.instruction("cmp x2, x9");                                          // is the payload larger than the scratch?
    emitter.instruction("b.gt __rt_fwrite_direct");                             // oversized payloads are written unfiltered

    // -- copy the payload into the filter scratch --
    elephc_memoir::buffers::stream_scratch::emit_input_address(emitter, "x4");
    emitter.instruction("mov x5, #0");                                          // copy index
    emitter.label("__rt_fwrite_copy");
    emitter.instruction("cmp x5, x2");                                          // copied every byte?
    emitter.instruction("b.ge __rt_fwrite_copy_done");                          // the payload is fully copied
    emitter.instruction("ldrb w6, [x1, x5]");                                   // load a payload byte
    emitter.instruction("strb w6, [x4, x5]");                                   // store it into the filter scratch
    emitter.instruction("add x5, x5, #1");                                      // advance the copy index
    emitter.instruction("b __rt_fwrite_copy");                                  // continue copying
    emitter.label("__rt_fwrite_copy_done");

    // -- transform the scratch copy and write from it --
    emitter.instruction("mov x1, x4");                                          // filter target = the scratch buffer
    emitter.instruction("str x1, [sp, #8]");                                    // the write reads the filtered scratch
    emitter.instruction("bl __rt_apply_stream_filter");                         // transform the scratch copy in place; x2 = (possibly compacted) length
    emitter.instruction("str x2, [sp, #16]");                                   // commit the post-filter length so strip_tags / similar shrinking filters write the compacted bytes only
    emitter.instruction("b __rt_fwrite_direct");                                // continue with the standard direct write

    // -- zlib.deflate filter: deflate-compress the payload into the stream --
    emitter.label("__rt_fwrite_zlib");
    emitter.instruction("ldr x0, [sp, #0]");                                    // fd argument for the zlib deflate helper
    emitter.instruction("ldr x1, [sp, #8]");                                    // payload pointer argument
    emitter.instruction("ldr x2, [sp, #16]");                                   // payload length argument
    abi::emit_symbol_address(emitter, "x9", "_zlib_fwrite_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the deflate fwrite helper pointer
    emitter.instruction("blr x9");                                              // deflate-compress the payload, x0 = bytes consumed
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return the helper's bytes-consumed count

    // -- bzip2.compress filter: bzip2-compress the payload into the stream --
    emitter.label("__rt_fwrite_bz2");
    emitter.instruction("ldr x0, [sp, #0]");                                    // fd argument for the bzip2 compress helper
    emitter.instruction("ldr x1, [sp, #8]");                                    // payload pointer argument
    emitter.instruction("ldr x2, [sp, #16]");                                   // payload length argument
    abi::emit_symbol_address(emitter, "x9", "_bz2_fwrite_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the bzip2 compress fwrite helper pointer
    emitter.instruction("blr x9");                                              // bzip2-compress the payload, x0 = bytes consumed
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return the helper's bytes-consumed count

    // -- convert.iconv write filter: transcode the payload into the stream --
    emitter.label("__rt_fwrite_iconv");
    emitter.instruction("ldr x0, [sp, #0]");                                    // fd argument for the iconv write helper
    emitter.instruction("ldr x1, [sp, #8]");                                    // payload pointer argument
    emitter.instruction("ldr x2, [sp, #16]");                                   // payload length argument
    abi::emit_symbol_address(emitter, "x9", "_iconv_fwrite_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the iconv write helper pointer
    emitter.instruction("blr x9");                                              // transcode the payload, x0 = bytes consumed
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return the helper's bytes-consumed count

    // -- user filter: dispatch through filter(string), then write the result --
    emitter.label("__rt_fwrite_user_filter");
    emitter.instruction("ldr x0, [sp, #0]");                                    // fd into the user-filter dispatcher's first arg
    emitter.instruction("ldr x1, [sp, #8]");                                    // payload ptr → second arg
    emitter.instruction("ldr x2, [sp, #16]");                                   // payload len → third arg
    emitter.instruction("mov x3, #1");                                          // direction = 1 (write)
    emitter.instruction("bl __rt_apply_user_stream_filter");                    // x1/x2 ← user filter's transformed payload
    emitter.instruction("ldr x9, [sp, #8]");                                    // compare the filtered result with the borrowed input
    emitter.instruction("cmp x1, x9");                                          // an unchanged pointer still belongs to the caller
    emitter.instruction("b.eq __rt_fwrite_filter_borrowed");                    // leave the borrowed input outside filtered-output cleanup
    emitter.instruction("str x1, [sp, #24]");                                   // retain the independent filtered output until the write completes
    emitter.label("__rt_fwrite_filter_borrowed");
    emitter.instruction("str x1, [sp, #8]");                                    // overwrite the payload-ptr slot with the filter result
    emitter.instruction("str x2, [sp, #16]");                                   // overwrite the payload-len slot with the filter result
    emitter.instruction("b __rt_fwrite_direct");                                // fall through to the standard direct-write path

    emitter.label("__rt_fwrite_direct");
    emitter.instruction("ldr x0, [sp, #0]");                                    // file descriptor
    emitter.instruction("ldr x1, [sp, #8]");                                    // payload pointer (original or filtered)
    emitter.instruction("ldr x2, [sp, #16]");                                   // payload length
    // -- TLS dispatch: route through elephc_tls_write when fd has an
    //    attached session (Phase 11 B3). --
    fd_tables::emit_fd_slot_address(emitter, FdTable::TlsSessions, "x0", "x13", "x14");
    emitter.instruction("ldr x14, [x13]");                                      // _tls_sessions[fd] handle (0 = plain TCP or past the table)
    emitter.instruction("cbz x14, __rt_fwrite_syscall");                        // no TLS attached → write syscall
    emitter.instruction("mov x0, x14");                                         // handle as first arg
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_write_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load runtime value
    emitter.instruction("blr x9");                                              // x0 = bytes written or -1
    emitter.instruction("b __rt_fwrite_return");                                // continue at target label
    emitter.label("__rt_fwrite_syscall");
    emitter.syscall(4);
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative result is -errno
        emitter.instruction("b.ge __rt_fwrite_return");                         // success: x0 is the byte count
        emitter.instruction("neg x0, x0");                                      // turn -errno into errno for the failure record
    } else {
        emitter.instruction("b.cc __rt_fwrite_return");                         // macOS: carry clear means x0 is the byte count
    }
    // -- failed raw write: x0 = errno --
    let (eintr, eagain) = (EINTR, emitter.platform.would_block_errno());
    emitter.instruction(&format!("cmp x0, #{}", eagain));                       // would the write block (non-blocking descriptor is full)?
    emitter.instruction("b.ne __rt_fwrite_not_again");                          // no: a real failure
    emitter.instruction("mov x0, #0");                                          // PHP reports a transient EAGAIN as zero bytes written, silently
    emitter.instruction("b __rt_fwrite_return");                                // return the zero byte count
    emitter.label("__rt_fwrite_not_again");
    emitter.instruction(&format!("cmp x0, #{}", eintr));                        // interrupted before writing anything?
    emitter.instruction("b.eq __rt_fwrite_silent_failure");                     // PHP fails an EINTR write without a notice
    // -- record errno, attempted length, and descriptor for the PHP notice --
    abi::emit_store_reg_to_symbol(emitter, "x0", WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("ldr x10, [sp, #16]");                                  // byte count the failed write tried to deliver
    abi::emit_store_reg_to_symbol(emitter, "x10", WRITE_LEN_SYMBOL, 0);
    emitter.instruction("ldr x10, [sp, #0]");                                   // descriptor the failed write targeted
    abi::emit_store_reg_to_symbol(emitter, "x10", WRITE_FD_SYMBOL, 0);
    emitter.label("__rt_fwrite_silent_failure");
    emitter.instruction("neg x0, x0");                                          // report the failure as a negative result on every target
    emitter.label("__rt_fwrite_return");
    emitter.instruction("str x0, [sp, #16]");                                   // preserve the byte count or failure across output retirement
    emitter.instruction("ldr x0, [sp, #24]");                                   // load the independent user-filter output owner
    emitter.instruction("cbz x0, __rt_fwrite_output_retired");                  // direct writes and borrowed filter results need no retirement
    emitter.instruction("bl __rt_heap_free_safe");                              // release owned output while ignoring static filter scratch
    emitter.label("__rt_fwrite_output_retired");
    emitter.instruction("ldr x0, [sp, #16]");                                   // restore the original write result
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return the byte count from write
}

/// Emits the Linux x86_64 stream runtime helper for fwrite.
fn emit_fwrite_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fwrite ---");
    emitter.label_global("__rt_fwrite");

    // -- forget any earlier failure: only this call's raw write may publish an errno --
    abi::emit_store_zero_to_symbol(emitter, WRITE_ERRNO_SYMBOL, 0);

    // -- phar:// write stream synthetic fd range (0x50000000..0x50000020) --
    emitter.instruction("mov r10d, 0x50000000");                                // the phar-write synthetic descriptor base
    emitter.instruction("cmp rdi, r10");                                        // is the descriptor below the phar-write range?
    emitter.instruction("jl __rt_fwrite_not_phar_x86");                         // below the range: use normal stream dispatch
    emitter.instruction("lea r11, [r10 + 32]");                                 // upper bound for the 32 buffered PHAR write descriptors
    emitter.instruction("cmp rdi, r11");                                        // is this inside the phar-write descriptor range?
    emitter.instruction("jl __rt_phar_write_append");                           // append the payload to the selected phar buffer
    emitter.label("__rt_fwrite_not_phar_x86");

    // -- user-wrapper synthetic fd path (Phase 10 step 4) --
    emitter.instruction("mov r9d, 0x40000000");                                 // USER_WRAPPER_FD_BASE
    emitter.instruction("cmp rdi, r9");                                         // is this a synthetic user-wrapper fd?
    emitter.instruction("jge __rt_fwrite_wrapper_x86");                         // dispatch into the wrapper's stream_write instead of issuing a write syscall

    // Frame (rbp-relative): [-8]=fd [-16]=pointer [-24]=length/result [-32]=output owner.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // frame for the saved write state
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the file descriptor
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the payload pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the payload length
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // no independent filtered output is owned yet
    emitter.instruction("call __rt_ra_before_write");                           // rewind past unread filtered read-ahead bytes, as PHP does
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the file descriptor
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the payload pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the payload length

    // -- look up the write filter for this descriptor --
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilters, "rdi", "r9", "rcx");
    emitter.instruction("movzx ecx, BYTE PTR [r9]");                            // write filter id for this descriptor (0 past the table)
    emitter.instruction("test rcx, rcx");                                       // is a write filter attached?
    emitter.instruction("jz __rt_fwrite_direct_x86");                           // no filter: write the payload directly
    emitter.instruction("cmp rcx, 128");                                        // user-filter id range (>= USER_FILTER_ID_BASE)?
    emitter.instruction("jge __rt_fwrite_user_filter_x86");                     // dispatch through the user filter method, then write the result
    emitter.instruction("cmp rcx, 4");                                          // is the zlib.deflate write filter attached?
    emitter.instruction("je __rt_fwrite_zlib_x86");                             // hand the payload to the zlib deflate helper
    emitter.instruction("cmp rcx, 10");                                         // is the bzip2.compress write filter attached?
    emitter.instruction("je __rt_fwrite_bz2_x86");                              // hand the payload to the bzip2 compress helper
    emitter.instruction("cmp rcx, 12");                                         // is the convert.iconv write filter attached?
    emitter.instruction("je __rt_fwrite_iconv_x86");                            // hand the payload to the iconv write helper
    emitter.instruction(&format!("cmp rdx, {}", FILTER_BUF_SIZE));              // is the payload larger than the scratch?
    emitter.instruction("jg __rt_fwrite_direct_x86");                           // oversized payloads are written unfiltered

    // -- copy the payload into the filter scratch --
    elephc_memoir::buffers::stream_scratch::emit_input_address(emitter, "r8");              // filter scratch base
    emitter.instruction("xor r9, r9");                                          // copy index
    emitter.label("__rt_fwrite_copy_x86");
    emitter.instruction("cmp r9, rdx");                                         // copied every byte?
    emitter.instruction("jge __rt_fwrite_copy_done_x86");                       // the payload is fully copied
    emitter.instruction("movzx r10d, BYTE PTR [rsi + r9]");                     // load a payload byte
    emitter.instruction("mov BYTE PTR [r8 + r9], r10b");                        // store it into the filter scratch
    emitter.instruction("inc r9");                                              // advance the copy index
    emitter.instruction("jmp __rt_fwrite_copy_x86");                            // continue copying
    emitter.label("__rt_fwrite_copy_done_x86");

    // -- transform the scratch copy and write from it --
    emitter.instruction("mov QWORD PTR [rbp - 16], r8");                        // the write reads the filtered scratch
    emitter.instruction("mov rax, r8");                                         // filter target = the scratch buffer
    emitter.instruction("call __rt_apply_stream_filter");                       // transform the scratch copy in place; rdx = (possibly compacted) length
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // commit the post-filter length so strip_tags / similar shrinking filters write only the compacted bytes
    emitter.instruction("jmp __rt_fwrite_direct_x86");                          // continue with the standard direct write

    // -- zlib.deflate filter: deflate-compress the payload into the stream --
    emitter.label("__rt_fwrite_zlib_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd argument for the zlib deflate helper
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // payload pointer argument
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // payload length argument
    abi::emit_load_symbol_to_reg(emitter, "r9", "_zlib_fwrite_fn", 0);          // load the deflate fwrite helper pointer
    emitter.instruction("call r9");                                             // deflate-compress the payload, rax = bytes consumed
    emitter.instruction("add rsp, 32");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the helper's bytes-consumed count

    // -- bzip2.compress filter: bzip2-compress the payload into the stream --
    emitter.label("__rt_fwrite_bz2_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd argument for the bzip2 compress helper
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // payload pointer argument
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // payload length argument
    abi::emit_load_symbol_to_reg(emitter, "r9", "_bz2_fwrite_fn", 0);           // load the bzip2 compress fwrite helper pointer
    emitter.instruction("call r9");                                             // bzip2-compress the payload, rax = bytes consumed
    emitter.instruction("add rsp, 32");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the helper's bytes-consumed count

    // -- convert.iconv write filter: transcode the payload into the stream --
    emitter.label("__rt_fwrite_iconv_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd argument for the iconv write helper
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // payload pointer argument
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // payload length argument
    abi::emit_load_symbol_to_reg(emitter, "r9", "_iconv_fwrite_fn", 0);         // load the iconv write helper pointer
    emitter.instruction("call r9");                                             // transcode the payload, rax = bytes consumed
    emitter.instruction("add rsp, 32");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the helper's bytes-consumed count

    // -- user filter: dispatch through filter(string), then write the result --
    emitter.label("__rt_fwrite_user_filter_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd into the user-filter dispatcher's first arg
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // payload ptr → second arg
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // payload len → third arg
    emitter.instruction("mov ecx, 1");                                          // direction = 1 (write)
    emitter.instruction("call __rt_apply_user_stream_filter");                  // rax/rdx ← user filter's transformed payload
    emitter.instruction("cmp rax, QWORD PTR [rbp - 16]");                       // an unchanged filtered pointer still belongs to the caller
    emitter.instruction("je __rt_fwrite_filter_borrowed_x86");                  // leave the borrowed input outside filtered-output cleanup
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // retain the independent filtered output until the write completes
    emitter.label("__rt_fwrite_filter_borrowed_x86");
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // overwrite the payload-ptr slot with the filter result
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // overwrite the payload-len slot with the filter result
    emitter.instruction("jmp __rt_fwrite_direct_x86");                          // fall through to the standard direct-write path

    emitter.label("__rt_fwrite_direct_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // file descriptor
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // payload pointer (original or filtered)
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // payload length
    // -- TLS dispatch (Phase 11 B3) --
    fd_tables::emit_fd_slot_address(emitter, FdTable::TlsSessions, "rdi", "r10", "r11");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // _tls_sessions[fd] handle (0 = plain TCP or past the table)
    emitter.instruction("test r11, r11");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_fwrite_syscall_x86");                          // plain TCP → libc write
    emitter.instruction("mov rdi, r11");                                        // handle as first arg
    abi::emit_load_symbol_to_reg(emitter, "r9", "_elephc_tls_write_fn", 0);     // prepare SysV call argument
    emitter.instruction("call r9");                                             // rax = bytes written or -1
    emitter.instruction("jmp __rt_fwrite_return_x86");                          // continue at target label
    emitter.label("__rt_fwrite_syscall_x86");
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write (returns -errno, unlike libc write)
    emitter.instruction("syscall");                                             // write the payload to the descriptor
    emitter.instruction("test rax, rax");                                       // negative = -errno
    emitter.instruction("jns __rt_fwrite_return_x86");                          // success: rax is the byte count
    // -- failed raw write: rax = -errno --
    emitter.instruction(&format!("cmp rax, -{}", emitter.platform.would_block_errno())); // would the write block (non-blocking descriptor is full)?
    emitter.instruction("jne __rt_fwrite_not_again_x86");                       // no: a real failure
    emitter.instruction("xor eax, eax");                                        // PHP reports a transient EAGAIN as zero bytes written, silently
    emitter.instruction("jmp __rt_fwrite_return_x86");                          // return the zero byte count
    emitter.label("__rt_fwrite_not_again_x86");
    emitter.instruction(&format!("cmp rax, -{}", EINTR));                       // interrupted before writing anything?
    emitter.instruction("je __rt_fwrite_return_x86");                           // PHP fails an EINTR write without a notice
    // -- record errno, attempted length, and descriptor for the PHP notice --
    emitter.instruction("mov r10, rax");                                        // copy the negative result before forming errno
    emitter.instruction("neg r10");                                             // r10 = errno
    abi::emit_store_reg_to_symbol(emitter, "r10", WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // byte count the failed write tried to deliver
    abi::emit_store_reg_to_symbol(emitter, "r10", WRITE_LEN_SYMBOL, 0);
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // descriptor the failed write targeted
    abi::emit_store_reg_to_symbol(emitter, "r10", WRITE_FD_SYMBOL, 0);
    emitter.label("__rt_fwrite_return_x86");
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the byte count or failure across output retirement
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // load the independent user-filter output owner
    emitter.instruction("test rax, rax");                                       // direct writes and borrowed filter results have no output owner
    emitter.instruction("jz __rt_fwrite_output_retired_x86");                   // skip retirement when no independent output was produced
    emitter.instruction("call __rt_heap_free_safe");                            // release owned output while ignoring static filter scratch
    emitter.label("__rt_fwrite_output_retired_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // restore the original write result
    emitter.instruction("add rsp, 32");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the byte count from write

    // -- wrapper fd: call stream_write, then drop any errno a nested fwrite() recorded,
    //    so the outer call never reports the inner descriptor's failure as its own --
    emitter.label("__rt_fwrite_wrapper_x86");
    emitter.instruction("push rbp");                                            // keep rsp 16-byte aligned for the wrapper call
    emitter.instruction("mov rbp, rsp");                                        // establish a frame pointer for the call
    emitter.instruction("call __rt_user_wrapper_fwrite");                       // run the wrapper's stream_write; rax = its result
    abi::emit_store_zero_to_symbol(emitter, WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the wrapper's write result
}
