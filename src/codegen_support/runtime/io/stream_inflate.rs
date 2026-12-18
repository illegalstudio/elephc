//! Purpose:
//! Emits `__rt_stream_inflate`, the run-time zlib decoder behind `compress.zlib://` reads and
//! the `zlib.inflate` filter of a run-time `php://filter` URL.
//!
//! Called from:
//! - `__rt_stream_url_contents` (`compress.zlib://`) and `__rt_php_filter_contents`
//!   (`zlib.inflate`), through `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - libz is reached only through the `_zlib_inflate_*_fn` slots that user code publishes when
//!   a program can open these URLs, so the shared runtime never names a libz symbol. An
//!   unpublished slot decodes nothing.
//! - Mode 0 follows `gzread()` as zlib 1.3.2 implements it (the zlib elephc pins, and the one
//!   php links in the reference build), read by php in 8 KiB calls: input whose first four
//!   bytes are not a gzip header (`1f 8b 08`, then flags below 32) passes through raw, gzip
//!   members decode one after another, a following member that fails before producing output
//!   is trailing garbage (ignored), and a truncated member keeps everything decoded. gzread()
//!   decodes into a 16 KiB buffer that restarts at each member; on a data error it still
//!   returns the bytes of that 8 KiB read, and the read after it fails, so the output keeps
//!   everything up to the end of the 8 KiB read during which the failing fetch began.
//!   zlib 1.3.1 dropped the failing fetch and its read instead.
//! - Mode 1 follows php's `zlib.inflate` filter: raw deflate (window bits -15), the first
//!   stream only, a truncated stream keeps everything decoded, and a data error keeps only
//!   the output of the 8 KiB input chunks before the failing one and reports the zlib code.
//! - Input is fed in 8 KiB chunks aligned to the start of the input in both modes, as gzread()
//!   and php's stream reads load it, so an error lands in the same output fetch as in php.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Size of zlib's `z_stream` on every LP64 target elephc supports.
const ZSTREAM_SIZE: usize = 112;
/// `z_stream.next_in`.
const ZS_NEXT_IN: usize = 0;
/// `z_stream.avail_in` (32-bit).
const ZS_AVAIL_IN: usize = 8;
/// `z_stream.next_out`.
const ZS_NEXT_OUT: usize = 24;
/// `z_stream.avail_out` (32-bit).
const ZS_AVAIL_OUT: usize = 32;
/// Frame slot: input pointer.
const IN_PTR: usize = 112;
/// Frame slot: input length.
const IN_LEN: usize = 120;
/// Frame slot: decoding mode (0 = gzread, 1 = zlib.inflate filter).
const MODE: usize = 128;
/// Frame slot: input bytes consumed so far.
const IN_POS: usize = 136;
/// Frame slot: output block.
const OUT: usize = 144;
/// Frame slot: output capacity.
const CAP: usize = 152;
/// Frame slot: output bytes produced.
const OUT_LEN: usize = 160;
/// Frame slot: output length when the current input chunk started (filter mode).
const COMMIT: usize = 168;
/// Frame slot: output length when the current gzread output fetch started (gzread mode).
const FETCH: usize = 176;
/// Frame slot: returned status (0, or the zlib error code in filter mode).
const STATUS: usize = 184;
/// Frame slot: input offset where the current chunk ends.
const CHUNK_END: usize = 192;
/// Frame slot: output room offered to the current `inflate()` call.
const ROOM: usize = 200;
/// Frame slot: last `inflate()` return code.
const RC: usize = 208;
/// AArch64 frame size; the frame record sits at `FRAME - 16`.
const FRAME: usize = 240;
/// Input chunk size: gzread()'s input buffer and php's stream read chunk.
const CHUNK: usize = 8192;
/// Output fetch size of gzread(): twice its input buffer.
const GZ_FETCH: usize = 16384;
/// Bytes php asks gzread() for per stream read.
const PHP_READ: usize = 8192;
/// Output room kept free before every `inflate()` call.
const MIN_ROOM: usize = 1024;
/// Largest output room offered at once (`avail_out` is a 32-bit field).
const MAX_ROOM: usize = 0x4000_0000;

/// Emits `__rt_stream_inflate`.
///
/// Input: AArch64 `x1` = bytes, `x2` = length, `x3` = mode; x86_64 `rax`, `rdx`, `rcx`.
/// Output: AArch64 `x1`/`x2` = owned decoded string (never null), `x0` = status;
/// x86_64 `rax`/`rdx` = string, `rcx` = status. The input is never freed.
pub fn emit_stream_inflate(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stream_inflate_linux_x86_64(emitter);
        return;
    }

    let record = FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_inflate ---");
    emitter.label_global("__rt_stream_inflate");
    emitter.instruction(&format!("sub sp, sp, #{FRAME}"));                      // reserve the z_stream and decoder state
    emitter.instruction(&format!("stp x29, x30, [sp, #{record}]"));             // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{record}"));                    // establish the decoder frame pointer
    emitter.instruction(&format!("stp x1, x2, [sp, #{IN_PTR}]"));               // save the compressed input
    emitter.instruction(&format!("str x3, [sp, #{MODE}]"));                     // save the decoding mode
    for slot in [IN_POS, OUT_LEN, COMMIT, FETCH, STATUS] {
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

    // -- gzread transparency: mode 0 decodes only input that starts with a gzip header --
    emitter.instruction(&format!("ldr x9, [sp, #{MODE}]"));                     // reload the decoding mode
    emitter.instruction("cbnz x9, __rt_sinf_init");                             // the zlib.inflate filter always decodes
    emitter.instruction(&format!("ldr x10, [sp, #{IN_LEN}]"));                  // reload the input length
    emitter.instruction("cmp x10, #4");                                         // are the four header bytes there?
    emitter.instruction("b.lo __rt_sinf_passthrough");                          // shorter input is read raw
    emitter.instruction(&format!("ldr x11, [sp, #{IN_PTR}]"));                  // reload the input pointer
    emitter.instruction("ldrb w12, [x11]");                                     // first input byte
    emitter.instruction("cmp w12, #0x1f");                                      // gzip magic byte 1?
    emitter.instruction("b.ne __rt_sinf_passthrough");                          // not gzip: gzread copies the bytes as they are
    emitter.instruction("ldrb w12, [x11, #1]");                                 // second input byte
    emitter.instruction("cmp w12, #0x8b");                                      // gzip magic byte 2?
    emitter.instruction("b.ne __rt_sinf_passthrough");                          // not gzip: gzread copies the bytes as they are
    emitter.instruction("ldrb w12, [x11, #2]");                                 // compression method byte
    emitter.instruction("cmp w12, #8");                                         // deflate?
    emitter.instruction("b.ne __rt_sinf_passthrough");                          // another method is read raw
    emitter.instruction("ldrb w12, [x11, #3]");                                 // header flags byte
    emitter.instruction("cmp w12, #32");                                        // are the reserved flag bits clear?
    emitter.instruction("b.hs __rt_sinf_passthrough");                          // no: zlib 1.3.2 reads the input raw

    // -- (re)start a zlib stream at IN_POS --
    emitter.label("__rt_sinf_init");
    abi::emit_symbol_address(emitter, "x9", "_zlib_inflate_init2_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the published inflateInit2_ entry
    emitter.instruction("cbz x9, __rt_sinf_return");                            // no libz in this program: nothing can be decoded
    for offset in (0..ZSTREAM_SIZE).step_by(16) {
        emitter.instruction(&format!("stp xzr, xzr, [sp, #{offset}]"));         // clear the z_stream (default allocators, no input yet)
    }
    emitter.instruction("mov x0, sp");                                          // arg 0 = z_stream
    emitter.instruction(&format!("ldr x10, [sp, #{MODE}]"));                    // reload the decoding mode
    emitter.instruction("cmp x10, #0");                                         // gzread mode?
    emitter.instruction("mov x1, #31");                                         // window bits 15 + 16: gzip members only
    emitter.instruction("mov x11, #-15");                                       // window bits -15: raw deflate
    emitter.instruction("csel x1, x1, x11, eq");                                // pick the window bits for the mode
    abi::emit_symbol_address(emitter, "x2", "_zlib_version");
    emitter.instruction(&format!("mov x3, #{ZSTREAM_SIZE}"));                   // arg 3 = sizeof(z_stream)
    emitter.instruction("blr x9");                                              // inflateInit2_(strm, bits, version, size)
    emitter.instruction("sxtw x0, w0");                                         // widen the C int result
    emitter.instruction("cbz x0, __rt_sinf_chunk");                             // Z_OK: start feeding input
    emitter.instruction(&format!("str x0, [sp, #{STATUS}]"));                   // report the initialization failure
    emitter.instruction("b __rt_sinf_return");                                  // nothing to end: inflateInit2_ failed

    // -- feed the next input chunk --
    emitter.label("__rt_sinf_chunk");
    emitter.instruction(&format!("ldr x9, [sp, #{OUT_LEN}]"));                  // output produced before this chunk
    emitter.instruction(&format!("str x9, [sp, #{COMMIT}]"));                   // a filter error keeps only this much
    emitter.instruction(&format!("ldr x9, [sp, #{IN_POS}]"));                   // input consumed so far
    emitter.instruction(&format!("ldr x10, [sp, #{IN_LEN}]"));                  // total input length
    emitter.instruction("cmp x10, x9");                                         // any input left?
    emitter.instruction("b.eq __rt_sinf_finish");                               // input ended before the stream did: keep the decoded prefix
    emitter.instruction(&format!("add x12, x9, #{CHUNK}"));                     // one chunk further
    emitter.instruction(&format!("and x12, x12, #{:#x}", !(CHUNK as u64 - 1))); // chunks are aligned to the input start
    emitter.instruction("cmp x12, x10");                                        // past the end of the input?
    emitter.instruction("csel x12, x12, x10, lo");                              // the last chunk ends with the input
    emitter.instruction("sub x11, x12, x9");                                    // bytes in this chunk
    emitter.instruction(&format!("str x12, [sp, #{CHUNK_END}]"));               // save the chunk end
    emitter.instruction(&format!("ldr x13, [sp, #{IN_PTR}]"));                  // reload the input pointer
    emitter.instruction("add x13, x13, x9");                                    // chunk start
    emitter.instruction(&format!("str x13, [sp, #{ZS_NEXT_IN}]"));              // z_stream.next_in
    emitter.instruction(&format!("str w11, [sp, #{ZS_AVAIL_IN}]"));             // z_stream.avail_in

    // -- one inflate() step with at least MIN_ROOM bytes of output room --
    emitter.label("__rt_sinf_step");
    emitter.instruction(&format!("ldr x9, [sp, #{CAP}]"));                      // output capacity
    emitter.instruction(&format!("ldr x10, [sp, #{OUT_LEN}]"));                 // output produced
    emitter.instruction("sub x11, x9, x10");                                    // free output room
    emitter.instruction(&format!("cmp x11, #{MIN_ROOM}"));                      // enough room for another step?
    emitter.instruction("b.hs __rt_sinf_room");                                 // yes: keep the current block
    emitter.instruction(&format!("ldr x0, [sp, #{OUT}]"));                      // block to grow
    emitter.instruction("mov x1, x10");                                         // keep every decoded byte
    emitter.instruction("lsl x2, x9, #1");                                      // double the capacity
    emitter.instruction(&format!("str x2, [sp, #{CAP}]"));                      // save the grown capacity
    emitter.instruction("bl __rt_stream_out_grow");                             // move the output into the larger block
    emitter.instruction(&format!("str x0, [sp, #{OUT}]"));                      // save the grown block
    emitter.instruction(&format!("ldr x9, [sp, #{CAP}]"));                      // reload the capacity
    emitter.instruction(&format!("ldr x10, [sp, #{OUT_LEN}]"));                 // reload the produced length
    emitter.instruction("sub x11, x9, x10");                                    // free output room after growing
    emitter.label("__rt_sinf_room");
    emitter.instruction(&format!("mov x12, #{MAX_ROOM}"));                      // avail_out is a 32-bit count
    emitter.instruction("cmp x11, x12");                                        // more room than one call can take?
    emitter.instruction("csel x11, x11, x12, lo");                              // offer at most MAX_ROOM bytes
    emitter.instruction(&format!("ldr x12, [sp, #{MODE}]"));                    // reload the decoding mode
    emitter.instruction("cbnz x12, __rt_sinf_offer");                           // the filter's output is not fetched in blocks
    emitter.instruction(&format!("ldr x12, [sp, #{FETCH}]"));                   // output when the current fetch started
    emitter.instruction("sub x13, x10, x12");                                   // output of the current fetch
    emitter.instruction(&format!("mov x14, #{GZ_FETCH}"));                      // gzread's output buffer size
    emitter.instruction("cmp x13, x14");                                        // is the fetch buffer full?
    emitter.instruction("b.lo __rt_sinf_fetch_room");                           // no: keep filling it
    emitter.instruction(&format!("str x10, [sp, #{FETCH}]"));                   // gzread starts its next fetch here
    emitter.instruction("mov x13, #0");                                         // the new fetch is empty
    emitter.label("__rt_sinf_fetch_room");
    emitter.instruction("sub x13, x14, x13");                                   // room left in the fetch buffer
    emitter.instruction("cmp x11, x13");                                        // more room than the fetch has left?
    emitter.instruction("csel x11, x11, x13, lo");                              // inflate stops where gzread's buffer ends
    emitter.label("__rt_sinf_offer");
    emitter.instruction(&format!("str x11, [sp, #{ROOM}]"));                    // remember the room offered
    emitter.instruction(&format!("ldr x13, [sp, #{OUT}]"));                     // output block
    emitter.instruction("add x13, x13, x10");                                   // first free output byte
    emitter.instruction(&format!("str x13, [sp, #{ZS_NEXT_OUT}]"));             // z_stream.next_out
    emitter.instruction(&format!("str w11, [sp, #{ZS_AVAIL_OUT}]"));            // z_stream.avail_out
    abi::emit_symbol_address(emitter, "x9", "_zlib_inflate_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the published inflate entry
    emitter.instruction("mov x0, sp");                                          // arg 0 = z_stream
    emitter.instruction("mov x1, #0");                                          // arg 1 = Z_NO_FLUSH
    emitter.instruction("blr x9");                                              // inflate(strm, Z_NO_FLUSH)
    emitter.instruction("sxtw x0, w0");                                         // widen the C int result
    emitter.instruction(&format!("str x0, [sp, #{RC}]"));                       // save the zlib return code
    emitter.instruction(&format!("ldr x9, [sp, #{ROOM}]"));                     // room offered
    emitter.instruction(&format!("ldr w10, [sp, #{ZS_AVAIL_OUT}]"));            // room left unused
    emitter.instruction("sub x9, x9, x10");                                     // bytes produced by this step
    emitter.instruction(&format!("ldr x11, [sp, #{OUT_LEN}]"));                 // output produced before this step
    emitter.instruction("add x11, x11, x9");                                    // include this step's output
    emitter.instruction(&format!("str x11, [sp, #{OUT_LEN}]"));                 // save the produced length
    emitter.instruction(&format!("ldr x9, [sp, #{CHUNK_END}]"));                // end of the current chunk
    emitter.instruction(&format!("ldr w10, [sp, #{ZS_AVAIL_IN}]"));             // chunk bytes not consumed yet
    emitter.instruction("sub x9, x9, x10");                                     // input consumed so far
    emitter.instruction(&format!("str x9, [sp, #{IN_POS}]"));                   // save the input position
    emitter.instruction("cmp x0, #1");                                          // Z_STREAM_END?
    emitter.instruction("b.eq __rt_sinf_stream_end");                           // the stream (or gzip member) is complete
    emitter.instruction("cmp x0, #0");                                          // Z_OK?
    emitter.instruction("b.eq __rt_sinf_progress");                             // keep decoding
    emitter.instruction("cmn x0, #5");                                          // Z_BUF_ERROR (no progress this step)?
    emitter.instruction("b.ne __rt_sinf_error");                                // any other code is a decoding error
    emitter.label("__rt_sinf_progress");
    emitter.instruction(&format!("ldr w10, [sp, #{ZS_AVAIL_IN}]"));             // chunk bytes still pending
    emitter.instruction("cbnz w10, __rt_sinf_step");                            // the output filled up first: step again
    emitter.instruction("b __rt_sinf_chunk");                                   // the chunk is consumed: feed the next one

    // -- end of a stream: the filter stops, gzread looks for another gzip member --
    emitter.label("__rt_sinf_stream_end");
    emitter.instruction(&format!("ldr x9, [sp, #{MODE}]"));                     // reload the decoding mode
    emitter.instruction("cbnz x9, __rt_sinf_finish");                           // zlib.inflate decodes the first stream only
    emitter.instruction(&format!("ldr x9, [sp, #{OUT_LEN}]"));                  // output produced so far
    emitter.instruction(&format!("str x9, [sp, #{FETCH}]"));                    // the next member starts a fresh fetch
    emitter.instruction(&format!("ldr x9, [sp, #{IN_POS}]"));                   // input consumed so far
    emitter.instruction(&format!("ldr x10, [sp, #{IN_LEN}]"));                  // total input length
    emitter.instruction("cmp x10, x9");                                         // any input left?
    emitter.instruction("b.eq __rt_sinf_finish");                               // no: the file ends here
    emit_inflate_end_aarch64(emitter);
    emitter.instruction("b __rt_sinf_init");                                    // decode what follows as a gzip member; garbage ends the read quietly

    // -- decoding error --
    emitter.label("__rt_sinf_error");
    emitter.instruction(&format!("ldr x9, [sp, #{MODE}]"));                     // reload the decoding mode
    emitter.instruction("cbnz x9, __rt_sinf_filter_error");                     // the filter drops the failing chunk instead
    emitter.instruction(&format!("ldr x9, [sp, #{FETCH}]"));                    // output when the failing fetch started
    emitter.instruction(&format!("lsr x9, x9, #{}", PHP_READ.trailing_zeros())); // the php read during which it started
    emitter.instruction("add x9, x9, #1");                                      // that read still returns its bytes
    emitter.instruction(&format!("lsl x9, x9, #{}", PHP_READ.trailing_zeros())); // output at the end of that read
    emitter.instruction(&format!("ldr x10, [sp, #{OUT_LEN}]"));                 // output produced before the error
    emitter.instruction("cmp x10, x9");                                         // did the fetch decode past that read?
    emitter.instruction("csel x10, x10, x9, lo");                               // the next read fails, losing the rest
    emitter.instruction(&format!("str x10, [sp, #{OUT_LEN}]"));                 // save the surviving output length
    emitter.instruction("b __rt_sinf_finish");                                  // end the stream and return
    emitter.label("__rt_sinf_filter_error");
    emitter.instruction(&format!("ldr x9, [sp, #{COMMIT}]"));                   // output before the failing chunk
    emitter.instruction(&format!("str x9, [sp, #{OUT_LEN}]"));                  // drop the failing chunk's output
    emitter.instruction(&format!("ldr x9, [sp, #{RC}]"));                       // zlib error code
    emitter.instruction(&format!("str x9, [sp, #{STATUS}]"));                   // report it for the filter notice

    emitter.label("__rt_sinf_finish");
    emit_inflate_end_aarch64(emitter);
    emitter.label("__rt_sinf_return");
    emitter.instruction(&format!("ldr x0, [sp, #{STATUS}]"));                   // return the status
    emitter.instruction(&format!("ldr x1, [sp, #{OUT}]"));                      // return the output block
    emitter.instruction(&format!("ldr x2, [sp, #{OUT_LEN}]"));                  // return the decoded length
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{FRAME}"));                      // release the decoder frame
    emitter.instruction("ret");                                                 // return the decoded string

    // -- input that is not gzip is returned as it is --
    emitter.label("__rt_sinf_passthrough");
    emitter.instruction(&format!("ldr x0, [sp, #{OUT}]"));                      // memcpy destination = output block
    emitter.instruction(&format!("ldp x1, x2, [sp, #{IN_PTR}]"));               // memcpy source and length = the input
    emitter.instruction(&format!("str x2, [sp, #{OUT_LEN}]"));                  // the output is the input length
    emitter.bl_c("memcpy");                                                     // copy the raw input
    emitter.instruction("b __rt_sinf_return");                                  // return the copy
}

/// Emits an AArch64 `inflateEnd(strm)` call through the published slot.
fn emit_inflate_end_aarch64(emitter: &mut Emitter) {
    abi::emit_symbol_address(emitter, "x9", "_zlib_inflate_end_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the published inflateEnd entry
    emitter.instruction("mov x0, sp");                                          // arg 0 = z_stream
    emitter.instruction("blr x9");                                              // release the zlib stream state
}

/// Emits the Linux x86_64 `__rt_stream_inflate`, with the AArch64 frame layout at `rsp`.
fn emit_stream_inflate_linux_x86_64(emitter: &mut Emitter) {
    let locals = FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_inflate ---");
    emitter.label_global("__rt_stream_inflate");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the decoder frame pointer
    emitter.instruction(&format!("sub rsp, {locals}"));                         // reserve the z_stream and decoder state, 16-byte aligned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {IN_PTR}], rax"));       // save the compressed input pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {IN_LEN}], rdx"));       // save the compressed input length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {MODE}], rcx"));         // save the decoding mode
    for slot in [IN_POS, OUT_LEN, COMMIT, FETCH, STATUS] {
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

    // -- gzread transparency: mode 0 decodes only input that starts with a gzip header --
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {MODE}], 0"));           // gzread mode?
    emitter.instruction("jne __rt_sinf_init_x86");                              // the zlib.inflate filter always decodes
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {IN_LEN}], 4"));         // are the four header bytes there?
    emitter.instruction("jb __rt_sinf_passthrough_x86");                        // shorter input is read raw
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {IN_PTR}]"));       // reload the input pointer
    emitter.instruction("cmp BYTE PTR [r11], 0x1f");                            // gzip magic byte 1?
    emitter.instruction("jne __rt_sinf_passthrough_x86");                       // not gzip: gzread copies the bytes as they are
    emitter.instruction("cmp BYTE PTR [r11 + 1], 0x8b");                        // gzip magic byte 2?
    emitter.instruction("jne __rt_sinf_passthrough_x86");                       // not gzip: gzread copies the bytes as they are
    emitter.instruction("cmp BYTE PTR [r11 + 2], 8");                           // deflate compression method?
    emitter.instruction("jne __rt_sinf_passthrough_x86");                       // another method is read raw
    emitter.instruction("cmp BYTE PTR [r11 + 3], 32");                          // are the reserved flag bits clear?
    emitter.instruction("jae __rt_sinf_passthrough_x86");                       // no: zlib 1.3.2 reads the input raw

    // -- (re)start a zlib stream at IN_POS --
    emitter.label("__rt_sinf_init_x86");
    abi::emit_load_symbol_to_reg(emitter, "r11", "_zlib_inflate_init2_fn", 0);
    emitter.instruction("test r11, r11");                                       // was inflateInit2_ published?
    emitter.instruction("jz __rt_sinf_return_x86");                             // no libz in this program: nothing can be decoded
    emitter.instruction("pxor xmm0, xmm0");                                     // zero vector for clearing the z_stream
    for offset in (0..ZSTREAM_SIZE).step_by(16) {
        emitter.instruction(&format!("movdqu XMMWORD PTR [rsp + {offset}], xmm0")); // clear the z_stream (default allocators, no input yet)
    }
    emitter.instruction("mov rdi, rsp");                                        // arg 0 = z_stream
    emitter.instruction("mov esi, 31");                                         // window bits 15 + 16: gzip members only
    emitter.instruction("mov r10d, -15");                                       // window bits -15: raw deflate
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {MODE}], 0"));           // gzread mode?
    emitter.instruction("cmovne esi, r10d");                                    // the filter inflates raw deflate
    abi::emit_symbol_address(emitter, "rdx", "_zlib_version");
    emitter.instruction(&format!("mov ecx, {ZSTREAM_SIZE}"));                   // arg 3 = sizeof(z_stream)
    emitter.instruction("call r11");                                            // inflateInit2_(strm, bits, version, size)
    emitter.instruction("movsxd rax, eax");                                     // widen the C int result
    emitter.instruction("test rax, rax");                                       // Z_OK?
    emitter.instruction("jz __rt_sinf_chunk_x86");                              // start feeding input
    emitter.instruction(&format!("mov QWORD PTR [rsp + {STATUS}], rax"));       // report the initialization failure
    emitter.instruction("jmp __rt_sinf_return_x86");                            // nothing to end: inflateInit2_ failed

    // -- feed the next input chunk --
    emitter.label("__rt_sinf_chunk_x86");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {OUT_LEN}]"));      // output produced before this chunk
    emitter.instruction(&format!("mov QWORD PTR [rsp + {COMMIT}], r10"));       // a filter error keeps only this much
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {IN_POS}]"));        // input consumed so far
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {IN_LEN}]"));       // total input length
    emitter.instruction("cmp r11, r9");                                         // any input left?
    emitter.instruction("je __rt_sinf_finish_x86");                             // input ended before the stream did: keep the decoded prefix
    emitter.instruction(&format!("lea r10, [r9 + {CHUNK}]"));                   // one chunk further
    emitter.instruction(&format!("and r10, -{CHUNK}"));                         // chunks are aligned to the input start
    emitter.instruction("cmp r10, r11");                                        // past the end of the input?
    emitter.instruction("cmova r10, r11");                                      // the last chunk ends with the input
    emitter.instruction(&format!("mov QWORD PTR [rsp + {CHUNK_END}], r10"));    // save the chunk end
    emitter.instruction("mov r11, r10");                                        // chunk end
    emitter.instruction("sub r11, r9");                                         // bytes in this chunk
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {IN_PTR}]"));       // reload the input pointer
    emitter.instruction("add r10, r9");                                         // chunk start
    emitter.instruction(&format!("mov QWORD PTR [rsp + {ZS_NEXT_IN}], r10"));   // z_stream.next_in
    emitter.instruction(&format!("mov DWORD PTR [rsp + {ZS_AVAIL_IN}], r11d")); // z_stream.avail_in

    // -- one inflate() step with at least MIN_ROOM bytes of output room --
    emitter.label("__rt_sinf_step_x86");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {CAP}]"));           // output capacity
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {OUT_LEN}]"));      // output produced
    emitter.instruction("mov r11, r9");                                         // capacity
    emitter.instruction("sub r11, r10");                                        // free output room
    emitter.instruction(&format!("cmp r11, {MIN_ROOM}"));                       // enough room for another step?
    emitter.instruction("jae __rt_sinf_room_x86");                              // yes: keep the current block
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {OUT}]"));          // block to grow
    emitter.instruction("mov rsi, r10");                                        // keep every decoded byte
    emitter.instruction("lea rdx, [r9 + r9]");                                  // double the capacity
    emitter.instruction(&format!("mov QWORD PTR [rsp + {CAP}], rdx"));          // save the grown capacity
    emitter.instruction("call __rt_stream_out_grow");                           // move the output into the larger block
    emitter.instruction(&format!("mov QWORD PTR [rsp + {OUT}], rax"));          // save the grown block
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {CAP}]"));          // reload the capacity
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {OUT_LEN}]"));      // reload the produced length
    emitter.instruction("sub r11, r10");                                        // free output room after growing
    emitter.label("__rt_sinf_room_x86");
    emitter.instruction(&format!("mov r9, {MAX_ROOM}"));                        // avail_out is a 32-bit count
    emitter.instruction("cmp r11, r9");                                         // more room than one call can take?
    emitter.instruction("cmova r11, r9");                                       // offer at most MAX_ROOM bytes
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {MODE}], 0"));           // gzread mode?
    emitter.instruction("jne __rt_sinf_offer_x86");                             // the filter's output is not fetched in blocks
    emitter.instruction("mov r9, r10");                                         // output produced
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {FETCH}]"));         // output of the current fetch
    emitter.instruction(&format!("cmp r9, {GZ_FETCH}"));                        // is gzread's fetch buffer full?
    emitter.instruction("jb __rt_sinf_fetch_room_x86");                         // no: keep filling it
    emitter.instruction(&format!("mov QWORD PTR [rsp + {FETCH}], r10"));        // gzread starts its next fetch here
    emitter.instruction("xor r9d, r9d");                                        // the new fetch is empty
    emitter.label("__rt_sinf_fetch_room_x86");
    emitter.instruction("neg r9");                                              // minus the fetch output
    emitter.instruction(&format!("add r9, {GZ_FETCH}"));                        // room left in the fetch buffer
    emitter.instruction("cmp r11, r9");                                         // more room than the fetch has left?
    emitter.instruction("cmova r11, r9");                                       // inflate stops where gzread's buffer ends
    emitter.label("__rt_sinf_offer_x86");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {ROOM}], r11"));         // remember the room offered
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {OUT}]"));           // output block
    emitter.instruction("add r9, r10");                                         // first free output byte
    emitter.instruction(&format!("mov QWORD PTR [rsp + {ZS_NEXT_OUT}], r9"));   // z_stream.next_out
    emitter.instruction(&format!("mov DWORD PTR [rsp + {ZS_AVAIL_OUT}], r11d")); // z_stream.avail_out
    abi::emit_load_symbol_to_reg(emitter, "r11", "_zlib_inflate_fn", 0);
    emitter.instruction("mov rdi, rsp");                                        // arg 0 = z_stream
    emitter.instruction("xor esi, esi");                                        // arg 1 = Z_NO_FLUSH
    emitter.instruction("call r11");                                            // inflate(strm, Z_NO_FLUSH)
    emitter.instruction("movsxd rax, eax");                                     // widen the C int result
    emitter.instruction(&format!("mov QWORD PTR [rsp + {RC}], rax"));           // save the zlib return code
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {ROOM}]"));          // room offered
    emitter.instruction(&format!("mov r10d, DWORD PTR [rsp + {ZS_AVAIL_OUT}]")); // room left unused
    emitter.instruction("sub r9, r10");                                         // bytes produced by this step
    emitter.instruction(&format!("add QWORD PTR [rsp + {OUT_LEN}], r9"));       // include this step's output
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {CHUNK_END}]"));     // end of the current chunk
    emitter.instruction(&format!("mov r10d, DWORD PTR [rsp + {ZS_AVAIL_IN}]")); // chunk bytes not consumed yet
    emitter.instruction("sub r9, r10");                                         // input consumed so far
    emitter.instruction(&format!("mov QWORD PTR [rsp + {IN_POS}], r9"));        // save the input position
    emitter.instruction("cmp rax, 1");                                          // Z_STREAM_END?
    emitter.instruction("je __rt_sinf_stream_end_x86");                         // the stream (or gzip member) is complete
    emitter.instruction("test rax, rax");                                       // Z_OK?
    emitter.instruction("je __rt_sinf_progress_x86");                           // keep decoding
    emitter.instruction("cmp rax, -5");                                         // Z_BUF_ERROR (no progress this step)?
    emitter.instruction("jne __rt_sinf_error_x86");                             // any other code is a decoding error
    emitter.label("__rt_sinf_progress_x86");
    emitter.instruction(&format!("cmp DWORD PTR [rsp + {ZS_AVAIL_IN}], 0"));    // chunk bytes still pending?
    emitter.instruction("jne __rt_sinf_step_x86");                              // the output filled up first: step again
    emitter.instruction("jmp __rt_sinf_chunk_x86");                             // the chunk is consumed: feed the next one

    // -- end of a stream: the filter stops, gzread looks for another gzip member --
    emitter.label("__rt_sinf_stream_end_x86");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {MODE}], 0"));           // gzread mode?
    emitter.instruction("jne __rt_sinf_finish_x86");                            // zlib.inflate decodes the first stream only
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {OUT_LEN}]"));      // output produced so far
    emitter.instruction(&format!("mov QWORD PTR [rsp + {FETCH}], r10"));        // the next member starts a fresh fetch
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {IN_POS}]"));        // input consumed so far
    emitter.instruction(&format!("cmp r9, QWORD PTR [rsp + {IN_LEN}]"));        // any input left?
    emitter.instruction("je __rt_sinf_finish_x86");                             // no: the file ends here
    emit_inflate_end_x86_64(emitter);
    emitter.instruction("jmp __rt_sinf_init_x86");                              // decode what follows as a gzip member; garbage ends the read quietly

    // -- decoding error --
    emitter.label("__rt_sinf_error_x86");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {MODE}], 0"));           // gzread mode?
    emitter.instruction("jne __rt_sinf_filter_error_x86");                      // the filter drops the failing chunk instead
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {FETCH}]"));         // output when the failing fetch started
    emitter.instruction(&format!("and r9, -{PHP_READ}"));                       // start of the php read during which it started
    emitter.instruction(&format!("add r9, {PHP_READ}"));                        // that read still returns its bytes
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {OUT_LEN}]"));      // output produced before the error
    emitter.instruction("cmp r10, r9");                                         // did the fetch decode past that read?
    emitter.instruction("cmova r10, r9");                                       // the next read fails, losing the rest
    emitter.instruction(&format!("mov QWORD PTR [rsp + {OUT_LEN}], r10"));      // save the surviving output length
    emitter.instruction("jmp __rt_sinf_finish_x86");                            // end the stream and return
    emitter.label("__rt_sinf_filter_error_x86");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {COMMIT}]"));        // output before the failing chunk
    emitter.instruction(&format!("mov QWORD PTR [rsp + {OUT_LEN}], r9"));       // drop the failing chunk's output
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {RC}]"));            // zlib error code
    emitter.instruction(&format!("mov QWORD PTR [rsp + {STATUS}], r9"));        // report it for the filter notice

    emitter.label("__rt_sinf_finish_x86");
    emit_inflate_end_x86_64(emitter);
    emitter.label("__rt_sinf_return_x86");
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {STATUS}]"));       // return the status
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {OUT}]"));          // return the output block
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {OUT_LEN}]"));      // return the decoded length
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the decoder frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the decoded string

    // -- input that is not gzip is returned as it is --
    emitter.label("__rt_sinf_passthrough_x86");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {OUT}]"));          // memcpy destination = output block
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {IN_PTR}]"));       // memcpy source = the input
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {IN_LEN}]"));       // memcpy length = the input length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {OUT_LEN}], rdx"));      // the output is the input length
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("memcpy"));
    emitter.instruction("jmp __rt_sinf_return_x86");                            // return the copy
}

/// Emits an x86_64 `inflateEnd(strm)` call through the published slot.
fn emit_inflate_end_x86_64(emitter: &mut Emitter) {
    abi::emit_load_symbol_to_reg(emitter, "r11", "_zlib_inflate_end_fn", 0);
    emitter.instruction("mov rdi, rsp");                                        // arg 0 = z_stream
    emitter.instruction("call r11");                                            // release the zlib stream state
}
