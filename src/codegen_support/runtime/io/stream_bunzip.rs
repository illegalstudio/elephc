//! Purpose:
//! Emits `__rt_stream_bunzip`, the run-time bzip2 decoder behind `compress.bzip2://` reads
//! and the `bzip2.decompress` filter of a run-time `php://filter` URL.
//!
//! Called from:
//! - `__rt_stream_url_contents` (`compress.bzip2://`) and `__rt_php_filter_contents`
//!   (`bzip2.decompress`), through `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - libbz2 is reached only through the `_bz2_decompress_*_fn` slots that user code publishes
//!   when a program can open these URLs, so the shared runtime never names a libbz2 symbol.
//!   An unpublished slot decodes nothing.
//! - Both modes decode the first bzip2 stream only and ignore what follows it.
//! - Mode 0 follows php's bzip2 wrapper, which reads through `BZ2_bzread()` in 8 KiB calls:
//!   a truncated or corrupt stream keeps only the whole 8 KiB blocks returned before the
//!   failing call, so plain or gzip input reads as an empty string.
//! - Mode 1 follows php's `bzip2.decompress` filter: a truncated stream keeps everything
//!   decoded, and a data error keeps only the output of the 8 KiB input chunks before the
//!   failing one and reports status 1 for the filter notice.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Size of libbz2's `bz_stream` on every LP64 target elephc supports.
const BZSTREAM_SIZE: usize = 80;
/// `bz_stream.next_in`.
const BZ_NEXT_IN: usize = 0;
/// `bz_stream.avail_in` (32-bit).
const BZ_AVAIL_IN: usize = 8;
/// `bz_stream.next_out`.
const BZ_NEXT_OUT: usize = 24;
/// `bz_stream.avail_out` (32-bit).
const BZ_AVAIL_OUT: usize = 32;
/// Frame slot: input pointer.
const IN_PTR: usize = 80;
/// Frame slot: input length.
const IN_LEN: usize = 88;
/// Frame slot: decoding mode (0 = compress.bzip2://, 1 = bzip2.decompress filter).
const MODE: usize = 96;
/// Frame slot: input bytes consumed so far.
const IN_POS: usize = 104;
/// Frame slot: output block.
const OUT: usize = 112;
/// Frame slot: output capacity.
const CAP: usize = 120;
/// Frame slot: output bytes produced.
const OUT_LEN: usize = 128;
/// Frame slot: output length when the current input chunk started (filter mode).
const COMMIT: usize = 136;
/// Frame slot: returned status (0, or 1 after a filter decoding error).
const STATUS: usize = 144;
/// Frame slot: input offset where the current chunk ends.
const CHUNK_END: usize = 152;
/// Frame slot: output room offered to the current `BZ2_bzDecompress()` call.
const ROOM: usize = 160;
/// AArch64 frame size; the frame record sits at `FRAME - 16`.
const FRAME: usize = 192;
/// Input chunk size, php's stream read chunk.
const CHUNK: usize = 8192;
/// Output room kept free before every decompression step.
const MIN_ROOM: usize = 1024;
/// Largest output room offered at once (`avail_out` is a 32-bit field).
const MAX_ROOM: usize = 0x4000_0000;

/// Emits `__rt_stream_bunzip`.
///
/// Input: AArch64 `x1` = bytes, `x2` = length, `x3` = mode; x86_64 `rax`, `rdx`, `rcx`.
/// Output: AArch64 `x1`/`x2` = owned decoded string (never null), `x0` = status;
/// x86_64 `rax`/`rdx` = string, `rcx` = status. The input is never freed.
pub fn emit_stream_bunzip(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stream_bunzip_linux_x86_64(emitter);
        return;
    }

    let record = FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_bunzip ---");
    emitter.label_global("__rt_stream_bunzip");
    emitter.instruction(&format!("sub sp, sp, #{FRAME}"));                      // reserve the bz_stream and decoder state
    emitter.instruction(&format!("stp x29, x30, [sp, #{record}]"));             // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{record}"));                    // establish the decoder frame pointer
    emitter.instruction(&format!("stp x1, x2, [sp, #{IN_PTR}]"));               // save the compressed input
    emitter.instruction(&format!("str x3, [sp, #{MODE}]"));                     // save the decoding mode
    for slot in [IN_POS, OUT_LEN, COMMIT, STATUS] {
        emitter.instruction(&format!("str xzr, [sp, #{slot}]"));                // start the decoder counters at zero
    }

    // -- the output starts at four times the input, never below 256 bytes --
    emitter.instruction("lsl x0, x2, #2");                                      // guess the decoded size from the input size
    emitter.instruction("mov x9, #256");                                        // smallest output block
    emitter.instruction("cmp x0, x9");                                          // is the guess below the minimum?
    emitter.instruction("csel x0, x0, x9, hi");                                 // keep the larger capacity
    emitter.instruction(&format!("str x0, [sp, #{CAP}]"));                      // save the output capacity
    emitter.instruction("bl __rt_stream_out_alloc");                            // allocate the owned output block
    emitter.instruction(&format!("str x0, [sp, #{OUT}]"));                      // save the output block

    abi::emit_symbol_address(emitter, "x9", "_bz2_decompress_init_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the published BZ2_bzDecompressInit entry
    emitter.instruction("cbz x9, __rt_sbz_return");                             // no libbz2 in this program: nothing can be decoded
    for offset in (0..BZSTREAM_SIZE).step_by(16) {
        emitter.instruction(&format!("stp xzr, xzr, [sp, #{offset}]"));         // clear the bz_stream (default allocators, no input yet)
    }
    emitter.instruction("mov x0, sp");                                          // arg 0 = bz_stream
    emitter.instruction("mov x1, #0");                                          // arg 1 = verbosity 0
    emitter.instruction("mov x2, #0");                                          // arg 2 = small 0 (fast decoder)
    emitter.instruction("blr x9");                                              // BZ2_bzDecompressInit(strm, 0, 0)
    emitter.instruction("cbnz w0, __rt_sbz_init_failed");                       // BZ_OK is the only success code

    // -- feed the next input chunk --
    emitter.label("__rt_sbz_chunk");
    emitter.instruction(&format!("ldr x9, [sp, #{OUT_LEN}]"));                  // output produced before this chunk
    emitter.instruction(&format!("str x9, [sp, #{COMMIT}]"));                   // a filter error keeps only this much
    emitter.instruction(&format!("ldr x9, [sp, #{IN_POS}]"));                   // input consumed so far
    emitter.instruction(&format!("ldr x10, [sp, #{IN_LEN}]"));                  // total input length
    emitter.instruction("subs x11, x10, x9");                                   // remaining input
    emitter.instruction("b.eq __rt_sbz_truncated");                             // input ended before the stream did
    emitter.instruction(&format!("mov x12, #{CHUNK}"));                         // chunk limit
    emitter.instruction("cmp x11, x12");                                        // more than one chunk left?
    emitter.instruction("csel x11, x11, x12, lo");                              // feed at most one chunk
    emitter.instruction("add x12, x9, x11");                                    // input offset where this chunk ends
    emitter.instruction(&format!("str x12, [sp, #{CHUNK_END}]"));               // save the chunk end
    emitter.instruction(&format!("ldr x13, [sp, #{IN_PTR}]"));                  // reload the input pointer
    emitter.instruction("add x13, x13, x9");                                    // chunk start
    emitter.instruction(&format!("str x13, [sp, #{BZ_NEXT_IN}]"));              // bz_stream.next_in
    emitter.instruction(&format!("str w11, [sp, #{BZ_AVAIL_IN}]"));             // bz_stream.avail_in

    // -- one decompression step with at least MIN_ROOM bytes of output room --
    emitter.label("__rt_sbz_step");
    emitter.instruction(&format!("ldr x9, [sp, #{CAP}]"));                      // output capacity
    emitter.instruction(&format!("ldr x10, [sp, #{OUT_LEN}]"));                 // output produced
    emitter.instruction("sub x11, x9, x10");                                    // free output room
    emitter.instruction(&format!("cmp x11, #{MIN_ROOM}"));                      // enough room for another step?
    emitter.instruction("b.hs __rt_sbz_room");                                  // yes: keep the current block
    emitter.instruction(&format!("ldr x0, [sp, #{OUT}]"));                      // block to grow
    emitter.instruction("mov x1, x10");                                         // keep every decoded byte
    emitter.instruction("lsl x2, x9, #1");                                      // double the capacity
    emitter.instruction(&format!("str x2, [sp, #{CAP}]"));                      // save the grown capacity
    emitter.instruction("bl __rt_stream_out_grow");                             // move the output into the larger block
    emitter.instruction(&format!("str x0, [sp, #{OUT}]"));                      // save the grown block
    emitter.instruction(&format!("ldr x9, [sp, #{CAP}]"));                      // reload the capacity
    emitter.instruction(&format!("ldr x10, [sp, #{OUT_LEN}]"));                 // reload the produced length
    emitter.instruction("sub x11, x9, x10");                                    // free output room after growing
    emitter.label("__rt_sbz_room");
    emitter.instruction(&format!("mov x12, #{MAX_ROOM}"));                      // avail_out is a 32-bit count
    emitter.instruction("cmp x11, x12");                                        // more room than one call can take?
    emitter.instruction("csel x11, x11, x12, lo");                              // offer at most MAX_ROOM bytes
    emitter.instruction(&format!("str x11, [sp, #{ROOM}]"));                    // remember the room offered
    emitter.instruction(&format!("ldr x13, [sp, #{OUT}]"));                     // output block
    emitter.instruction("add x13, x13, x10");                                   // first free output byte
    emitter.instruction(&format!("str x13, [sp, #{BZ_NEXT_OUT}]"));             // bz_stream.next_out
    emitter.instruction(&format!("str w11, [sp, #{BZ_AVAIL_OUT}]"));            // bz_stream.avail_out
    abi::emit_symbol_address(emitter, "x9", "_bz2_decompress_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the published BZ2_bzDecompress entry
    emitter.instruction("mov x0, sp");                                          // arg 0 = bz_stream
    emitter.instruction("blr x9");                                              // BZ2_bzDecompress(strm)
    emitter.instruction("sxtw x0, w0");                                         // widen the C int result
    emitter.instruction(&format!("ldr x9, [sp, #{ROOM}]"));                     // room offered
    emitter.instruction(&format!("ldr w10, [sp, #{BZ_AVAIL_OUT}]"));            // room left unused
    emitter.instruction("sub x9, x9, x10");                                     // bytes produced by this step
    emitter.instruction(&format!("ldr x11, [sp, #{OUT_LEN}]"));                 // output produced before this step
    emitter.instruction("add x11, x11, x9");                                    // include this step's output
    emitter.instruction(&format!("str x11, [sp, #{OUT_LEN}]"));                 // save the produced length
    emitter.instruction(&format!("ldr x9, [sp, #{CHUNK_END}]"));                // end of the current chunk
    emitter.instruction(&format!("ldr w10, [sp, #{BZ_AVAIL_IN}]"));             // chunk bytes not consumed yet
    emitter.instruction("sub x9, x9, x10");                                     // input consumed so far
    emitter.instruction(&format!("str x9, [sp, #{IN_POS}]"));                   // save the input position
    emitter.instruction("cmp x0, #4");                                          // BZ_STREAM_END?
    emitter.instruction("b.eq __rt_sbz_finish");                                // the first stream is complete
    emitter.instruction("cbnz x0, __rt_sbz_error");                             // any code other than BZ_OK is a decoding error
    emitter.instruction(&format!("ldr w10, [sp, #{BZ_AVAIL_IN}]"));             // chunk bytes still pending
    emitter.instruction("cbnz w10, __rt_sbz_step");                             // the output filled up first: step again
    emitter.instruction("b __rt_sbz_chunk");                                    // the chunk is consumed: feed the next one

    // -- the input ended inside the stream: the filter keeps it all, BZ2_bzread fails --
    emitter.label("__rt_sbz_truncated");
    emitter.instruction(&format!("ldr x9, [sp, #{MODE}]"));                     // reload the decoding mode
    emitter.instruction("cbnz x9, __rt_sbz_finish");                            // the filter keeps the decoded prefix
    emitter.label("__rt_sbz_wrapper_error");
    emitter.instruction(&format!("ldr x10, [sp, #{OUT_LEN}]"));                 // output produced so far
    emitter.instruction("and x10, x10, #0xffffffffffffe000");                   // BZ2_bzread loses the failing 8 KiB call
    emitter.instruction(&format!("str x10, [sp, #{OUT_LEN}]"));                 // save the surviving output length
    emitter.instruction("b __rt_sbz_finish");                                   // end the stream and return

    // -- decoding error --
    emitter.label("__rt_sbz_error");
    emitter.instruction(&format!("ldr x9, [sp, #{MODE}]"));                     // reload the decoding mode
    emitter.instruction("cbz x9, __rt_sbz_wrapper_error");                      // the wrapper keeps whole 8 KiB reads only
    emitter.instruction(&format!("ldr x9, [sp, #{COMMIT}]"));                   // output before the failing chunk
    emitter.instruction(&format!("str x9, [sp, #{OUT_LEN}]"));                  // drop the failing chunk's output
    emitter.instruction("mov x9, #1");                                          // status 1 = decompression failed
    emitter.instruction(&format!("str x9, [sp, #{STATUS}]"));                   // report it for the filter notice

    emitter.label("__rt_sbz_finish");
    abi::emit_symbol_address(emitter, "x9", "_bz2_decompress_end_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the published BZ2_bzDecompressEnd entry
    emitter.instruction("mov x0, sp");                                          // arg 0 = bz_stream
    emitter.instruction("blr x9");                                              // release the bzip2 stream state
    emitter.label("__rt_sbz_return");
    emitter.instruction(&format!("ldr x0, [sp, #{STATUS}]"));                   // return the status
    emitter.instruction(&format!("ldr x1, [sp, #{OUT}]"));                      // return the output block
    emitter.instruction(&format!("ldr x2, [sp, #{OUT_LEN}]"));                  // return the decoded length
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{FRAME}"));                      // release the decoder frame
    emitter.instruction("ret");                                                 // return the decoded string

    // -- BZ2_bzDecompressInit failed: nothing decoded, the filter reports it --
    emitter.label("__rt_sbz_init_failed");
    emitter.instruction(&format!("ldr x9, [sp, #{MODE}]"));                     // reload the decoding mode
    emitter.instruction(&format!("str x9, [sp, #{STATUS}]"));                   // status 1 for the filter, 0 for the wrapper
    emitter.instruction("b __rt_sbz_return");                                   // nothing to end: the init failed
}

/// Emits the Linux x86_64 `__rt_stream_bunzip`, with the AArch64 frame layout at `rsp`.
fn emit_stream_bunzip_linux_x86_64(emitter: &mut Emitter) {
    let locals = FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_bunzip ---");
    emitter.label_global("__rt_stream_bunzip");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the decoder frame pointer
    emitter.instruction(&format!("sub rsp, {locals}"));                         // reserve the bz_stream and decoder state, 16-byte aligned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {IN_PTR}], rax"));       // save the compressed input pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {IN_LEN}], rdx"));       // save the compressed input length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {MODE}], rcx"));         // save the decoding mode
    for slot in [IN_POS, OUT_LEN, COMMIT, STATUS] {
        emitter.instruction(&format!("mov QWORD PTR [rsp + {slot}], 0"));       // start the decoder counters at zero
    }

    // -- the output starts at four times the input, never below 256 bytes --
    emitter.instruction("mov rax, rdx");                                        // start from the input size
    emitter.instruction("shl rax, 2");                                          // guess the decoded size as four times the input
    emitter.instruction("mov r10, 256");                                        // smallest output block
    emitter.instruction("cmp rax, r10");                                        // is the guess below the minimum?
    emitter.instruction("cmovb rax, r10");                                      // keep the larger capacity
    emitter.instruction(&format!("mov QWORD PTR [rsp + {CAP}], rax"));          // save the output capacity
    emitter.instruction("call __rt_stream_out_alloc");                          // allocate the owned output block
    emitter.instruction(&format!("mov QWORD PTR [rsp + {OUT}], rax"));          // save the output block

    abi::emit_load_symbol_to_reg(emitter, "r11", "_bz2_decompress_init_fn", 0);
    emitter.instruction("test r11, r11");                                       // was BZ2_bzDecompressInit published?
    emitter.instruction("jz __rt_sbz_return_x86");                              // no libbz2 in this program: nothing can be decoded
    emitter.instruction("pxor xmm0, xmm0");                                     // zero vector for clearing the bz_stream
    for offset in (0..BZSTREAM_SIZE).step_by(16) {
        emitter.instruction(&format!("movdqu XMMWORD PTR [rsp + {offset}], xmm0")); // clear the bz_stream (default allocators, no input yet)
    }
    emitter.instruction("mov rdi, rsp");                                        // arg 0 = bz_stream
    emitter.instruction("xor esi, esi");                                        // arg 1 = verbosity 0
    emitter.instruction("xor edx, edx");                                        // arg 2 = small 0 (fast decoder)
    emitter.instruction("call r11");                                            // BZ2_bzDecompressInit(strm, 0, 0)
    emitter.instruction("test eax, eax");                                       // BZ_OK is the only success code
    emitter.instruction("jnz __rt_sbz_init_failed_x86");                        // report a failed initialization

    // -- feed the next input chunk --
    emitter.label("__rt_sbz_chunk_x86");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {OUT_LEN}]"));      // output produced before this chunk
    emitter.instruction(&format!("mov QWORD PTR [rsp + {COMMIT}], r10"));       // a filter error keeps only this much
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {IN_POS}]"));        // input consumed so far
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {IN_LEN}]"));       // total input length
    emitter.instruction("sub r11, r9");                                         // remaining input
    emitter.instruction("jz __rt_sbz_truncated_x86");                           // input ended before the stream did
    emitter.instruction(&format!("mov r10, {CHUNK}"));                          // chunk limit
    emitter.instruction("cmp r11, r10");                                        // more than one chunk left?
    emitter.instruction("cmova r11, r10");                                      // feed at most one chunk
    emitter.instruction("lea r10, [r9 + r11]");                                 // input offset where this chunk ends
    emitter.instruction(&format!("mov QWORD PTR [rsp + {CHUNK_END}], r10"));    // save the chunk end
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {IN_PTR}]"));       // reload the input pointer
    emitter.instruction("add r10, r9");                                         // chunk start
    emitter.instruction(&format!("mov QWORD PTR [rsp + {BZ_NEXT_IN}], r10"));   // bz_stream.next_in
    emitter.instruction(&format!("mov DWORD PTR [rsp + {BZ_AVAIL_IN}], r11d")); // bz_stream.avail_in

    // -- one decompression step with at least MIN_ROOM bytes of output room --
    emitter.label("__rt_sbz_step_x86");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {CAP}]"));           // output capacity
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {OUT_LEN}]"));      // output produced
    emitter.instruction("mov r11, r9");                                         // capacity
    emitter.instruction("sub r11, r10");                                        // free output room
    emitter.instruction(&format!("cmp r11, {MIN_ROOM}"));                       // enough room for another step?
    emitter.instruction("jae __rt_sbz_room_x86");                               // yes: keep the current block
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {OUT}]"));          // block to grow
    emitter.instruction("mov rsi, r10");                                        // keep every decoded byte
    emitter.instruction("lea rdx, [r9 + r9]");                                  // double the capacity
    emitter.instruction(&format!("mov QWORD PTR [rsp + {CAP}], rdx"));          // save the grown capacity
    emitter.instruction("call __rt_stream_out_grow");                           // move the output into the larger block
    emitter.instruction(&format!("mov QWORD PTR [rsp + {OUT}], rax"));          // save the grown block
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {CAP}]"));          // reload the capacity
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {OUT_LEN}]"));      // reload the produced length
    emitter.instruction("sub r11, r10");                                        // free output room after growing
    emitter.label("__rt_sbz_room_x86");
    emitter.instruction(&format!("mov r9, {MAX_ROOM}"));                        // avail_out is a 32-bit count
    emitter.instruction("cmp r11, r9");                                         // more room than one call can take?
    emitter.instruction("cmova r11, r9");                                       // offer at most MAX_ROOM bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {ROOM}], r11"));         // remember the room offered
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {OUT}]"));           // output block
    emitter.instruction("add r9, r10");                                         // first free output byte
    emitter.instruction(&format!("mov QWORD PTR [rsp + {BZ_NEXT_OUT}], r9"));   // bz_stream.next_out
    emitter.instruction(&format!("mov DWORD PTR [rsp + {BZ_AVAIL_OUT}], r11d")); // bz_stream.avail_out
    abi::emit_load_symbol_to_reg(emitter, "r11", "_bz2_decompress_fn", 0);
    emitter.instruction("mov rdi, rsp");                                        // arg 0 = bz_stream
    emitter.instruction("call r11");                                            // BZ2_bzDecompress(strm)
    emitter.instruction("movsxd rax, eax");                                     // widen the C int result
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {ROOM}]"));          // room offered
    emitter.instruction(&format!("mov r10d, DWORD PTR [rsp + {BZ_AVAIL_OUT}]")); // room left unused
    emitter.instruction("sub r9, r10");                                         // bytes produced by this step
    emitter.instruction(&format!("add QWORD PTR [rsp + {OUT_LEN}], r9"));       // include this step's output
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {CHUNK_END}]"));     // end of the current chunk
    emitter.instruction(&format!("mov r10d, DWORD PTR [rsp + {BZ_AVAIL_IN}]")); // chunk bytes not consumed yet
    emitter.instruction("sub r9, r10");                                         // input consumed so far
    emitter.instruction(&format!("mov QWORD PTR [rsp + {IN_POS}], r9"));        // save the input position
    emitter.instruction("cmp rax, 4");                                          // BZ_STREAM_END?
    emitter.instruction("je __rt_sbz_finish_x86");                              // the first stream is complete
    emitter.instruction("test rax, rax");                                       // BZ_OK?
    emitter.instruction("jne __rt_sbz_error_x86");                              // any other code is a decoding error
    emitter.instruction(&format!("cmp DWORD PTR [rsp + {BZ_AVAIL_IN}], 0"));    // chunk bytes still pending?
    emitter.instruction("jne __rt_sbz_step_x86");                               // the output filled up first: step again
    emitter.instruction("jmp __rt_sbz_chunk_x86");                              // the chunk is consumed: feed the next one

    // -- the input ended inside the stream: the filter keeps it all, BZ2_bzread fails --
    emitter.label("__rt_sbz_truncated_x86");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {MODE}], 0"));           // wrapper mode?
    emitter.instruction("jne __rt_sbz_finish_x86");                             // the filter keeps the decoded prefix
    emitter.label("__rt_sbz_wrapper_error_x86");
    emitter.instruction(&format!("and QWORD PTR [rsp + {OUT_LEN}], -8192"));    // BZ2_bzread loses the failing 8 KiB call
    emitter.instruction("jmp __rt_sbz_finish_x86");                             // end the stream and return

    // -- decoding error --
    emitter.label("__rt_sbz_error_x86");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {MODE}], 0"));           // wrapper mode?
    emitter.instruction("je __rt_sbz_wrapper_error_x86");                       // the wrapper keeps whole 8 KiB reads only
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {COMMIT}]"));        // output before the failing chunk
    emitter.instruction(&format!("mov QWORD PTR [rsp + {OUT_LEN}], r9"));       // drop the failing chunk's output
    emitter.instruction(&format!("mov QWORD PTR [rsp + {STATUS}], 1"));         // status 1 = decompression failed

    emitter.label("__rt_sbz_finish_x86");
    abi::emit_load_symbol_to_reg(emitter, "r11", "_bz2_decompress_end_fn", 0);
    emitter.instruction("mov rdi, rsp");                                        // arg 0 = bz_stream
    emitter.instruction("call r11");                                            // release the bzip2 stream state
    emitter.label("__rt_sbz_return_x86");
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {STATUS}]"));       // return the status
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {OUT}]"));          // return the output block
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {OUT_LEN}]"));      // return the decoded length
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the decoder frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the decoded string

    // -- BZ2_bzDecompressInit failed: nothing decoded, the filter reports it --
    emitter.label("__rt_sbz_init_failed_x86");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {MODE}]"));          // reload the decoding mode
    emitter.instruction(&format!("mov QWORD PTR [rsp + {STATUS}], r9"));        // status 1 for the filter, 0 for the wrapper
    emitter.instruction("jmp __rt_sbz_return_x86");                             // nothing to end: the init failed
}
