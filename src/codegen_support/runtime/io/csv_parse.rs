//! Purpose:
//! Emits `__rt_csv_parse`, the one CSV record parser shared by `str_getcsv()` and
//! `fgetcsv()`. It follows php-src's `php_fgetcsv()` state machine byte for byte.
//!
//! Called from:
//! - `crate::codegen_support::runtime::io::fgetcsv::emit_fgetcsv()`, which owns the CSV runtime family.
//! - `__rt_fgetcsv` (stream mode) and the `str_getcsv()` lowering (string mode).
//!
//! Key details:
//! - Input is one record buffer, a descriptor (`-1` = string mode), and the packed control
//!   word from `__rt_csv_controls`. Output is a fresh indexed `array<string>`.
//! - One trailing `\n`, `\r\n`, or `\r` is the line end. Inside an enclosure that reaches
//!   the line end, the line end joins the field and, in stream mode, the next line is read
//!   through `__rt_fgets`; at EOF the unterminated field keeps what was read.
//! - Leading whitespace is skipped only when an enclosure follows it. Unquoted fields lose
//!   one trailing line end only. An escape byte keeps itself and protects the next byte; an
//!   escape of `256` (PHP's `""`) never matches.
//! - A blank record yields one empty-string field: php-src returns `[null]`, which the
//!   `array<string>` result type cannot represent (documented incompatibility).
//! - Each field is assembled in a heap scratch block sized from the record, grown when a
//!   continuation line arrives, and freed before returning; `__rt_array_push_str` stores
//!   an owned copy of each field.
//! - A continuation line longer than the 64 KiB concat scratch is owned heap storage: it is
//!   released through `__rt_heap_free_safe` once consumed (before the next read, or at the
//!   finish). The record line itself belongs to the caller (`__rt_fgetcsv` frees it).

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits `__rt_csv_parse` for the current target.
///
/// AArch64 input: `x0` = record ptr, `x1` = record len, `x2` = fd or -1, `x3` = controls.
/// x86_64 input: `rdi` = record ptr, `rsi` = record len, `rdx` = fd or -1, `rcx` = controls.
/// Output: `x0` / `rax` = fresh indexed array of owned field strings.
pub fn emit_csv_parse(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_csv_parse_x86_64(emitter);
        return;
    }

    // Register plan (callee-saved, preserved across every helper call):
    //   x19 = scan pointer        x20 = line limit (line end start)  x21 = buffer end
    //   x22 = line-end length     x23 = field scratch base           x24 = field write cursor
    //   x25 = hunk start          x26 = packed controls              x27 = fd (-1 = string)
    //   x28 = result array
    // Stack: [80] scratch capacity, [88] first-field flag, [96]/[104] continuation line.
    emitter.blank();
    emitter.comment("--- runtime: csv_parse ---");
    emitter.label_global("__rt_csv_parse");
    emitter.instruction("sub sp, sp, #144");                                    // reserve callee-saved spills and parser state
    emitter.instruction("stp x29, x30, [sp, #128]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #128");                                   // establish the parser frame
    emitter.instruction("stp x19, x20, [sp, #0]");                              // preserve callee-saved x19/x20
    emitter.instruction("stp x21, x22, [sp, #16]");                             // preserve callee-saved x21/x22
    emitter.instruction("stp x23, x24, [sp, #32]");                             // preserve callee-saved x23/x24
    emitter.instruction("stp x25, x26, [sp, #48]");                             // preserve callee-saved x25/x26
    emitter.instruction("stp x27, x28, [sp, #64]");                             // preserve callee-saved x27/x28
    emitter.instruction("mov x19, x0");                                         // scanning starts at the record
    emitter.instruction("add x21, x0, x1");                                     // remember the buffer end
    emitter.instruction("mov x27, x2");                                         // keep the stream fd (-1 = string mode)
    emitter.instruction("mov x26, x3");                                         // keep the packed control word
    emit_trailing_aarch64(emitter, "x19", "x21", "x20", "init");
    emitter.instruction("sub x22, x21, x20");                                   // line-end length
    emitter.instruction("add x0, x1, #1");                                      // scratch holds the record plus one byte
    emitter.instruction("str x0, [sp, #80]");                                   // remember the scratch capacity
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the field scratch block
    emitter.instruction("mov x23, x0");                                         // keep the field scratch base
    emitter.instruction("mov x0, #8");                                          // initial field capacity
    emitter.instruction("mov x1, #16");                                         // string slots are 16 bytes
    emitter.instruction("bl __rt_array_new");                                   // allocate the result array
    emitter.instruction("mov x28, x0");                                         // keep the result array
    emitter.instruction("mov x9, #1");                                          // the next field is the first one
    emitter.instruction("str x9, [sp, #88]");                                   // store the first-field flag
    emitter.instruction("str xzr, [sp, #96]");                                  // no continuation line is owned yet

    // -- start one field: skip whitespace only when an enclosure follows it --
    emitter.label("__rt_csv_parse_field");
    emitter.instruction("mov x24, x23");                                        // the field starts empty
    emitter.instruction("cmp x19, x20");                                        // is any field byte left?
    emitter.instruction("b.hs __rt_csv_parse_first_check");                     // nothing to skip at the line end
    emitter.instruction("and w11, w26, #0xff");                                 // separator byte
    emitter.instruction("mov x10, x19");                                        // whitespace probe cursor
    emitter.label("__rt_csv_parse_ws");
    emitter.instruction("cmp x10, x21");                                        // the probe stops at the buffer end
    emitter.instruction("b.hs __rt_csv_parse_ws_done");                         // like php-src's NUL terminator
    emitter.instruction("ldrb w12, [x10]");                                     // probe byte
    emitter.instruction("cmp w12, w11");                                        // the separator ends the skip
    emitter.instruction("b.eq __rt_csv_parse_ws_done");                         // keep a whitespace separator
    emitter.instruction("cmp w12, #32");                                        // is the byte a space?
    emitter.instruction("b.eq __rt_csv_parse_ws_next");                         // spaces are skippable
    emitter.instruction("sub w13, w12, #9");                                    // map \t..\r onto 0..4
    emitter.instruction("cmp w13, #4");                                         // is the byte \t, \n, \v, \f or \r?
    emitter.instruction("b.hi __rt_csv_parse_ws_done");                         // any other byte ends the skip
    emitter.label("__rt_csv_parse_ws_next");
    emitter.instruction("add x10, x10, #1");                                    // skip the whitespace byte
    emitter.instruction("b __rt_csv_parse_ws");                                 // keep probing
    emitter.label("__rt_csv_parse_ws_done");
    emitter.instruction("cmp x10, x20");                                        // an enclosure must precede the line end
    emitter.instruction("b.hs __rt_csv_parse_first_check");                     // otherwise keep the whitespace
    emitter.instruction("ldrb w12, [x10]");                                     // byte after the whitespace
    emitter.instruction("ubfx w13, w26, #8, #8");                               // enclosure byte
    emitter.instruction("cmp w12, w13");                                        // does an enclosure follow?
    emitter.instruction("b.ne __rt_csv_parse_first_check");                     // otherwise keep the whitespace
    emitter.instruction("mov x19, x10");                                        // drop the whitespace before the enclosure
    emitter.label("__rt_csv_parse_first_check");
    emitter.instruction("ldr x9, [sp, #88]");                                   // load the first-field flag
    emitter.instruction("cbz x9, __rt_csv_parse_dispatch");                     // later fields skip the blank check
    emitter.instruction("str xzr, [sp, #88]");                                  // clear the first-field flag
    emitter.instruction("cmp x19, x20");                                        // is the record blank?
    emitter.instruction("b.ne __rt_csv_parse_dispatch");                        // parse a real first field
    emitter.instruction("mov x0, x28");                                         // the result array built above is unused
    emitter.instruction("bl __rt_decref_array");                                // release it together with its buffer
    emitter.instruction("mov x28, #0");                                         // `php_fgetcsv()` answers NULL for a blank record
    emitter.instruction("b __rt_csv_parse_finish");                             // let the epilogue release the scratch

    // -- choose the enclosed or the plain field path --
    emitter.label("__rt_csv_parse_dispatch");
    emitter.instruction("cmp x19, x20");                                        // is a field byte left?
    emitter.instruction("b.hs __rt_csv_parse_plain");                           // an empty trailing field is plain
    emitter.instruction("ldrb w12, [x19]");                                     // first field byte
    emitter.instruction("ubfx w13, w26, #8, #8");                               // enclosure byte
    emitter.instruction("cmp w12, w13");                                        // does the field open an enclosure?
    emitter.instruction("b.ne __rt_csv_parse_plain");                           // otherwise parse a plain field
    emitter.instruction("add x19, x19, #1");                                    // step past the opening enclosure
    emitter.instruction("mov x25, x19");                                        // the first hunk starts here
    emitter.instruction("mov x15, #0");                                         // state 0: ordinary enclosed byte

    // -- enclosed field: state 0 plain, 1 after escape, 2 after enclosure --
    emitter.label("__rt_csv_parse_enc");
    emitter.instruction("cmp x19, x20");                                        // reached the line end?
    emitter.instruction("b.lo __rt_csv_parse_enc_byte");                        // classify the next byte
    emitter.instruction("cmp x15, #2");                                         // was the last byte an enclosure?
    emitter.instruction("b.eq __rt_csv_parse_enc_close_end");                   // it closed the field at the line end
    emitter.instruction("sub x9, x19, x25");                                    // bytes in the pending hunk
    emit_copy_aarch64(emitter, "x25", "x9", "enc_hunk");
    emitter.instruction("mov x25, x19");                                        // the hunk is consumed
    emit_copy_aarch64(emitter, "x20", "x22", "enc_eol");
    emitter.instruction("tbnz x27, #63, __rt_csv_parse_seek");                  // string mode keeps the open field
    emitter.instruction("ldr x0, [sp, #96]");                                   // the previous continuation line, fully consumed
    emitter.instruction("bl __rt_heap_free_safe");                              // release it when it is owned heap storage (scratch is skipped)
    emitter.instruction("str xzr, [sp, #96]");                                  // it is no longer owned
    emitter.instruction("mov x0, x27");                                         // stream mode reads the next line
    emitter.instruction("mov x1, #0");                                          // a continuation line is never length-bounded
    emitter.instruction("bl __rt_fgets");                                       // x1 = line ptr, x2 = line len
    emitter.instruction("cbz x2, __rt_csv_parse_seek");                         // EOF keeps the unterminated field
    emitter.instruction("stp x1, x2, [sp, #96]");                               // keep the continuation line
    emitter.instruction("sub x9, x24, x23");                                    // field bytes already assembled
    emitter.instruction("add x9, x9, x2");                                      // plus the continuation line
    emitter.instruction("add x9, x9, #1");                                      // plus one spare byte
    emitter.instruction("ldr x10, [sp, #80]");                                  // current scratch capacity
    emitter.instruction("cmp x9, x10");                                         // does the scratch still fit?
    emitter.instruction("b.ls __rt_csv_parse_enc_next_line");                   // no growth needed
    emitter.instruction("str x9, [sp, #80]");                                   // remember the grown capacity
    emitter.instruction("mov x0, x9");                                          // request the grown scratch
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the grown scratch block
    emitter.instruction("sub x11, x24, x23");                                   // bytes to move
    emitter.instruction("mov x12, x23");                                        // old scratch cursor
    emitter.instruction("mov x13, x0");                                         // new scratch cursor
    emitter.instruction("add x24, x0, x11");                                    // the write cursor moves too
    emitter.label("__rt_csv_parse_grow_copy");
    emitter.instruction("cbz x11, __rt_csv_parse_grow_done");                   // all assembled bytes moved?
    emitter.instruction("ldrb w14, [x12], #1");                                 // load one assembled byte
    emitter.instruction("strb w14, [x13], #1");                                 // store it in the grown scratch
    emitter.instruction("sub x11, x11, #1");                                    // one byte fewer to move
    emitter.instruction("b __rt_csv_parse_grow_copy");                          // keep moving
    emitter.label("__rt_csv_parse_grow_done");
    emitter.instruction("mov x10, x23");                                        // the old scratch block
    emitter.instruction("mov x23, x0");                                         // adopt the grown scratch block
    emitter.instruction("mov x0, x10");                                         // release the old scratch block
    emitter.instruction("bl __rt_heap_free");                                   // free the old scratch block
    emitter.label("__rt_csv_parse_enc_next_line");
    emitter.instruction("ldp x1, x2, [sp, #96]");                               // reload the continuation line
    emitter.instruction("mov x19, x1");                                         // scan the continuation line
    emitter.instruction("mov x25, x1");                                         // a new hunk starts at its start
    emitter.instruction("add x21, x1, x2");                                     // its buffer end
    emit_trailing_aarch64(emitter, "x19", "x21", "x20", "cont");
    emitter.instruction("sub x22, x21, x20");                                   // its line-end length
    emitter.instruction("mov x15, #0");                                         // the enclosure is still open
    emitter.instruction("b __rt_csv_parse_enc");                                // keep parsing the field

    emitter.label("__rt_csv_parse_enc_close_end");
    emitter.instruction("sub x9, x19, x25");                                    // hunk bytes plus the closing enclosure
    emitter.instruction("sub x9, x9, #1");                                      // drop the closing enclosure
    emit_copy_aarch64(emitter, "x25", "x9", "enc_close_end");
    emitter.instruction("mov x25, x19");                                        // the hunk is consumed
    emitter.instruction("b __rt_csv_parse_seek");                               // look for the separator

    emitter.label("__rt_csv_parse_enc_byte");
    emitter.instruction("cmp x15, #1");                                         // is the byte escaped?
    emitter.instruction("b.eq __rt_csv_parse_enc_escaped");                     // keep it verbatim
    emitter.instruction("cmp x15, #2");                                         // did an enclosure precede it?
    emitter.instruction("b.eq __rt_csv_parse_enc_after");                       // decide doubled or closing
    emitter.instruction("ldrb w12, [x19]");                                     // current enclosed byte
    emitter.instruction("ubfx w13, w26, #8, #8");                               // enclosure byte
    emitter.instruction("cmp w12, w13");                                        // is it an enclosure?
    emitter.instruction("b.ne __rt_csv_parse_enc_check_esc");                   // otherwise test for the escape
    emitter.instruction("mov x15, #2");                                         // state 2: enclosure seen
    emitter.instruction("b __rt_csv_parse_enc_advance");                        // consume it
    emitter.label("__rt_csv_parse_enc_check_esc");
    emitter.instruction("lsr x13, x26, #16");                                   // escape byte (256 = none)
    emitter.instruction("cmp w12, w13");                                        // is it the escape byte?
    emitter.instruction("b.ne __rt_csv_parse_enc_advance");                     // ordinary byte
    emitter.instruction("mov x15, #1");                                         // state 1: the next byte is escaped
    emitter.label("__rt_csv_parse_enc_advance");
    emitter.instruction("add x19, x19, #1");                                    // consume the byte
    emitter.instruction("b __rt_csv_parse_enc");                                // continue the enclosed field
    emitter.label("__rt_csv_parse_enc_escaped");
    emitter.instruction("add x19, x19, #1");                                    // keep the escaped byte
    emitter.instruction("mov x15, #0");                                         // back to state 0
    emitter.instruction("b __rt_csv_parse_enc");                                // continue the enclosed field
    emitter.label("__rt_csv_parse_enc_after");
    emitter.instruction("ldrb w12, [x19]");                                     // byte after the enclosure
    emitter.instruction("ubfx w13, w26, #8, #8");                               // enclosure byte
    emitter.instruction("cmp w12, w13");                                        // is the enclosure doubled?
    emitter.instruction("b.eq __rt_csv_parse_enc_doubled");                     // keep one enclosure byte
    emitter.instruction("sub x9, x19, x25");                                    // hunk bytes plus the closing enclosure
    emitter.instruction("sub x9, x9, #1");                                      // drop the closing enclosure
    emit_copy_aarch64(emitter, "x25", "x9", "enc_close");
    emitter.instruction("mov x25, x19");                                        // trailing bytes start a new hunk
    emitter.instruction("b __rt_csv_parse_seek");                               // look for the separator
    emitter.label("__rt_csv_parse_enc_doubled");
    emitter.instruction("sub x9, x19, x25");                                    // hunk bytes including one enclosure
    emit_copy_aarch64(emitter, "x25", "x9", "enc_doubled");
    emitter.instruction("add x19, x19, #1");                                    // skip the doubling enclosure
    emitter.instruction("mov x25, x19");                                        // a new hunk starts after it
    emitter.instruction("mov x15, #0");                                         // back to state 0
    emitter.instruction("b __rt_csv_parse_enc");                                // continue the enclosed field

    // -- after the closing enclosure: bytes up to the separator join the field --
    emitter.label("__rt_csv_parse_seek");
    emitter.instruction("and w11, w26, #0xff");                                 // separator byte
    emitter.label("__rt_csv_parse_seek_loop");
    emitter.instruction("cmp x19, x20");                                        // reached the line end?
    emitter.instruction("b.hs __rt_csv_parse_enc_last");                        // this is the last field
    emitter.instruction("ldrb w12, [x19]");                                     // next byte
    emitter.instruction("cmp w12, w11");                                        // is it the separator?
    emitter.instruction("b.eq __rt_csv_parse_enc_more");                        // another field follows
    emitter.instruction("add x19, x19, #1");                                    // keep scanning
    emitter.instruction("b __rt_csv_parse_seek_loop");                          // continue to the separator
    emitter.label("__rt_csv_parse_enc_more");
    emitter.instruction("sub x9, x19, x25");                                    // trailing hunk bytes
    emit_copy_aarch64(emitter, "x25", "x9", "enc_more");
    emitter.instruction("add x19, x19, #1");                                    // step past the separator
    emitter.instruction("sub x9, x24, x23");                                    // assembled field length
    emit_push_field_aarch64(emitter);
    emitter.instruction("b __rt_csv_parse_field");                              // parse the next field
    emitter.label("__rt_csv_parse_enc_last");
    emitter.instruction("sub x9, x19, x25");                                    // trailing hunk bytes
    emit_copy_aarch64(emitter, "x25", "x9", "enc_last");
    emitter.instruction("sub x9, x24, x23");                                    // assembled field length
    emit_push_field_aarch64(emitter);
    emitter.instruction("b __rt_csv_parse_finish");                             // the record is complete

    // -- plain field: everything up to the separator, minus one trailing line end --
    emitter.label("__rt_csv_parse_plain");
    emitter.instruction("mov x25, x19");                                        // the field hunk starts here
    emitter.instruction("and w11, w26, #0xff");                                 // separator byte
    emitter.label("__rt_csv_parse_plain_scan");
    emitter.instruction("cmp x19, x20");                                        // reached the line end?
    emitter.instruction("b.hs __rt_csv_parse_plain_last");                      // this is the last field
    emitter.instruction("ldrb w12, [x19]");                                     // next byte
    emitter.instruction("cmp w12, w11");                                        // is it the separator?
    emitter.instruction("b.eq __rt_csv_parse_plain_more");                      // another field follows
    emitter.instruction("add x19, x19, #1");                                    // keep scanning
    emitter.instruction("b __rt_csv_parse_plain_scan");                         // continue to the separator
    emitter.label("__rt_csv_parse_plain_more");
    emitter.instruction("sub x9, x19, x25");                                    // plain field bytes
    emit_copy_aarch64(emitter, "x25", "x9", "plain_more");
    emitter.instruction("add x19, x19, #1");                                    // step past the separator
    emit_trailing_aarch64(emitter, "x23", "x24", "x10", "plain_more");
    emitter.instruction("sub x9, x10, x23");                                    // field length without a line end
    emit_push_field_aarch64(emitter);
    emitter.instruction("b __rt_csv_parse_field");                              // parse the next field
    emitter.label("__rt_csv_parse_plain_last");
    emitter.instruction("sub x9, x19, x25");                                    // plain field bytes
    emit_copy_aarch64(emitter, "x25", "x9", "plain_last");
    emit_trailing_aarch64(emitter, "x23", "x24", "x10", "plain_last");
    emitter.instruction("sub x9, x10, x23");                                    // field length without a line end
    emit_push_field_aarch64(emitter);

    // -- release the field scratch and return the array --
    emitter.label("__rt_csv_parse_finish");
    emitter.instruction("mov x0, x23");                                         // the field scratch block
    emitter.instruction("bl __rt_heap_free");                                   // release the field scratch block
    emitter.instruction("ldr x0, [sp, #96]");                                   // the last continuation line, if any
    emitter.instruction("bl __rt_heap_free_safe");                              // release it when it is owned heap storage
    emitter.instruction("mov x0, x28");                                         // return the result array
    emitter.instruction("ldp x19, x20, [sp, #0]");                              // restore callee-saved x19/x20
    emitter.instruction("ldp x21, x22, [sp, #16]");                             // restore callee-saved x21/x22
    emitter.instruction("ldp x23, x24, [sp, #32]");                             // restore callee-saved x23/x24
    emitter.instruction("ldp x25, x26, [sp, #48]");                             // restore callee-saved x25/x26
    emitter.instruction("ldp x27, x28, [sp, #64]");                             // restore callee-saved x27/x28
    emitter.instruction("ldp x29, x30, [sp, #128]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #144");                                    // release the parser frame
    emitter.instruction("ret");                                                 // return the parsed record
}

/// Emits an AArch64 byte copy of `len` bytes from `src` to the field cursor `x24`.
///
/// Clobbers `x12`-`x14`; advances `x24` past the copied bytes.
fn emit_copy_aarch64(emitter: &mut Emitter, src: &str, len: &str, tag: &str) {
    let lp = format!("__rt_csv_parse_copy_{}", tag);
    let done = format!("__rt_csv_parse_copy_{}_done", tag);
    emitter.instruction(&format!("mov x12, {}", src));                          // copy source cursor
    emitter.instruction(&format!("mov x13, {}", len));                          // bytes left to copy
    emitter.label(&lp);
    emitter.instruction(&format!("cbz x13, {}", done));                         // stop once every byte moved
    emitter.instruction("ldrb w14, [x12], #1");                                 // load one source byte
    emitter.instruction("strb w14, [x24], #1");                                 // append it to the field
    emitter.instruction("sub x13, x13, #1");                                    // one byte fewer to copy
    emitter.instruction(&format!("b {}", lp));                                  // copy the next byte
    emitter.label(&done);
}

/// Emits php-src's trailing line-end lookup: `out` = `end` minus one `\n`, `\r\n`, or `\r`.
///
/// `start`/`end` bound the bytes; `out` must differ from both. Clobbers `x12`/`x13`.
fn emit_trailing_aarch64(emitter: &mut Emitter, start: &str, end: &str, out: &str, tag: &str) {
    let done = format!("__rt_csv_parse_trail_{}_done", tag);
    let newline = format!("__rt_csv_parse_trail_{}_nl", tag);
    emitter.instruction(&format!("mov {}, {}", out, end));                      // assume no line end
    emitter.instruction(&format!("sub x12, {}, {}", end, start));               // bytes available
    emitter.instruction(&format!("cbz x12, {}", done));                         // an empty slice has no line end
    emitter.instruction(&format!("ldrb w13, [{}, #-1]", end));                  // last byte
    emitter.instruction("cmp w13, #10");                                        // does it end with \n?
    emitter.instruction(&format!("b.eq {}", newline));                          // check for a preceding \r
    emitter.instruction("cmp w13, #13");                                        // does it end with a lone \r?
    emitter.instruction(&format!("b.ne {}", done));                             // no line end at all
    emitter.instruction(&format!("sub {}, {}, #1", out, end));                  // drop the lone \r
    emitter.instruction(&format!("b {}", done));                                // line end found
    emitter.label(&newline);
    emitter.instruction(&format!("sub {}, {}, #1", out, end));                  // drop the \n
    emitter.instruction("cmp x12, #2");                                         // is there room for \r\n?
    emitter.instruction(&format!("b.lo {}", done));                             // a single \n
    emitter.instruction(&format!("ldrb w13, [{}, #-2]", end));                  // byte before the \n
    emitter.instruction("cmp w13, #13");                                        // is it \r?
    emitter.instruction(&format!("b.ne {}", done));                             // a plain \n
    emitter.instruction(&format!("sub {}, {}, #2", out, end));                  // drop \r\n
    emitter.label(&done);
}

/// Emits an AArch64 push of the scratch field (`x23`, length `x9`) onto the result array.
///
/// `__rt_array_push_str` persists its own copy, so the scratch block stays reusable.
fn emit_push_field_aarch64(emitter: &mut Emitter) {
    emitter.instruction("mov x1, x23");                                         // field bytes start at the scratch base
    emitter.instruction("mov x2, x9");                                          // field length
    emitter.instruction("mov x0, x28");                                         // result array
    emitter.instruction("bl __rt_array_push_str");                              // append an owned copy of the field
    emitter.instruction("mov x28, x0");                                         // keep the possibly grown array
}

/// x86_64 variant of [`emit_csv_parse`].
///
/// Register plan: `r12` = scan pointer, `r13` = line limit, `r14` = field write cursor,
/// `r15` = hunk start, `rbx` = field scratch base, `r11` = enclosure state (no calls while
/// it is live). Frame slots below the five callee-saved pushes: `[rbp-48]` buffer end,
/// `[rbp-56]` line-end length, `[rbp-64]` controls, `[rbp-72]` fd, `[rbp-80]` result array,
/// `[rbp-88]` scratch capacity, `[rbp-96]` first-field flag, `[rbp-104]`/`[rbp-112]`
/// continuation line.
fn emit_csv_parse_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: csv_parse ---");
    emitter.label_global("__rt_csv_parse");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the parser frame
    emitter.instruction("push rbx");                                            // preserve callee-saved rbx
    emitter.instruction("push r12");                                            // preserve callee-saved r12
    emitter.instruction("push r13");                                            // preserve callee-saved r13
    emitter.instruction("push r14");                                            // preserve callee-saved r14
    emitter.instruction("push r15");                                            // preserve callee-saved r15
    emitter.instruction("sub rsp, 72");                                         // reserve aligned parser state slots
    emitter.instruction("mov r12, rdi");                                        // scanning starts at the record
    emitter.instruction("lea rax, [rdi + rsi]");                                // buffer end
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // remember the buffer end
    emitter.instruction("mov QWORD PTR [rbp - 72], rdx");                       // keep the stream fd (-1 = string mode)
    emitter.instruction("mov QWORD PTR [rbp - 64], rcx");                       // keep the packed control word
    emitter.instruction("mov QWORD PTR [rbp - 112], rsi");                      // keep the record length
    emitter.instruction("mov rdi, rax");                                        // trailing lookup end
    emit_trailing_x86_64(emitter, "r12", "rdi", "r13", "init");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // buffer end
    emitter.instruction("sub rax, r13");                                        // line-end length
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // remember the line-end length
    emitter.instruction("mov rax, QWORD PTR [rbp - 112]");                      // record length
    emitter.instruction("add rax, 1");                                          // scratch holds the record plus one byte
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // remember the scratch capacity
    emitter.instruction("call __rt_heap_alloc");                                // allocate the field scratch block
    emitter.instruction("mov rbx, rax");                                        // keep the field scratch base
    emitter.instruction("mov edi, 8");                                          // initial field capacity
    emitter.instruction("mov esi, 16");                                         // string slots are 16 bytes
    emitter.instruction("call __rt_array_new");                                 // allocate the result array
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep the result array
    emitter.instruction("mov QWORD PTR [rbp - 96], 1");                         // the next field is the first one
    emitter.instruction("mov QWORD PTR [rbp - 104], 0");                        // no continuation line is owned yet

    // -- start one field: skip whitespace only when an enclosure follows it --
    emitter.label("__rt_csv_parse_field_x86");
    emitter.instruction("mov r14, rbx");                                        // the field starts empty
    emitter.instruction("cmp r12, r13");                                        // is any field byte left?
    emitter.instruction("jae __rt_csv_parse_first_check_x86");                  // nothing to skip at the line end
    emitter.instruction("movzx r8d, BYTE PTR [rbp - 64]");                      // separator byte
    emitter.instruction("mov r10, r12");                                        // whitespace probe cursor
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // buffer end
    emitter.label("__rt_csv_parse_ws_x86");
    emitter.instruction("cmp r10, r9");                                         // the probe stops at the buffer end
    emitter.instruction("jae __rt_csv_parse_ws_done_x86");                      // like php-src's NUL terminator
    emitter.instruction("movzx eax, BYTE PTR [r10]");                           // probe byte
    emitter.instruction("cmp eax, r8d");                                        // the separator ends the skip
    emitter.instruction("je __rt_csv_parse_ws_done_x86");                       // keep a whitespace separator
    emitter.instruction("cmp eax, 32");                                         // is the byte a space?
    emitter.instruction("je __rt_csv_parse_ws_next_x86");                       // spaces are skippable
    emitter.instruction("sub eax, 9");                                          // map \t..\r onto 0..4
    emitter.instruction("cmp eax, 4");                                          // is the byte \t, \n, \v, \f or \r?
    emitter.instruction("ja __rt_csv_parse_ws_done_x86");                       // any other byte ends the skip
    emitter.label("__rt_csv_parse_ws_next_x86");
    emitter.instruction("add r10, 1");                                          // skip the whitespace byte
    emitter.instruction("jmp __rt_csv_parse_ws_x86");                           // keep probing
    emitter.label("__rt_csv_parse_ws_done_x86");
    emitter.instruction("cmp r10, r13");                                        // an enclosure must precede the line end
    emitter.instruction("jae __rt_csv_parse_first_check_x86");                  // otherwise keep the whitespace
    emitter.instruction("movzx eax, BYTE PTR [r10]");                           // byte after the whitespace
    emitter.instruction("cmp al, BYTE PTR [rbp - 63]");                         // does an enclosure follow?
    emitter.instruction("jne __rt_csv_parse_first_check_x86");                  // otherwise keep the whitespace
    emitter.instruction("mov r12, r10");                                        // drop the whitespace before the enclosure
    emitter.label("__rt_csv_parse_first_check_x86");
    emitter.instruction("cmp QWORD PTR [rbp - 96], 0");                         // is this the first field?
    emitter.instruction("je __rt_csv_parse_dispatch_x86");                      // later fields skip the blank check
    emitter.instruction("mov QWORD PTR [rbp - 96], 0");                         // clear the first-field flag
    emitter.instruction("cmp r12, r13");                                        // is the record blank?
    emitter.instruction("jne __rt_csv_parse_dispatch_x86");                     // parse a real first field
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // the result array built above is unused
    emitter.instruction("call __rt_decref_array");                              // release it together with its buffer
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // `php_fgetcsv()` answers NULL for a blank record
    emitter.instruction("jmp __rt_csv_parse_finish_x86");                       // let the epilogue release the scratch

    // -- choose the enclosed or the plain field path --
    emitter.label("__rt_csv_parse_dispatch_x86");
    emitter.instruction("cmp r12, r13");                                        // is a field byte left?
    emitter.instruction("jae __rt_csv_parse_plain_x86");                        // an empty trailing field is plain
    emitter.instruction("movzx eax, BYTE PTR [r12]");                           // first field byte
    emitter.instruction("cmp al, BYTE PTR [rbp - 63]");                         // does the field open an enclosure?
    emitter.instruction("jne __rt_csv_parse_plain_x86");                        // otherwise parse a plain field
    emitter.instruction("add r12, 1");                                          // step past the opening enclosure
    emitter.instruction("mov r15, r12");                                        // the first hunk starts here
    emitter.instruction("xor r11d, r11d");                                      // state 0: ordinary enclosed byte

    // -- enclosed field: state 0 plain, 1 after escape, 2 after enclosure --
    emitter.label("__rt_csv_parse_enc_x86");
    emitter.instruction("cmp r12, r13");                                        // reached the line end?
    emitter.instruction("jb __rt_csv_parse_enc_byte_x86");                      // classify the next byte
    emitter.instruction("cmp r11, 2");                                          // was the last byte an enclosure?
    emitter.instruction("je __rt_csv_parse_enc_close_end_x86");                 // it closed the field at the line end
    emitter.instruction("mov rdx, r12");                                        // pending hunk end
    emitter.instruction("sub rdx, r15");                                        // bytes in the pending hunk
    emit_copy_x86_64(emitter, "r15", "rdx", "enc_hunk");
    emitter.instruction("mov r15, r12");                                        // the hunk is consumed
    emitter.instruction("mov rdx, QWORD PTR [rbp - 56]");                       // line-end length
    emit_copy_x86_64(emitter, "r13", "rdx", "enc_eol");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 72]");                       // stream fd
    emitter.instruction("test rdi, rdi");                                       // is this string mode?
    emitter.instruction("js __rt_csv_parse_seek_x86");                          // string mode keeps the open field
    emitter.instruction("mov rax, QWORD PTR [rbp - 104]");                      // the previous continuation line, fully consumed
    emitter.instruction("call __rt_heap_free_safe");                            // release it when it is owned heap storage (scratch is skipped)
    emitter.instruction("mov QWORD PTR [rbp - 104], 0");                        // it is no longer owned
    emitter.instruction("mov rdi, QWORD PTR [rbp - 72]");                       // reload the stream fd
    emitter.instruction("xor esi, esi");                                        // a continuation line is never length-bounded
    emitter.instruction("call __rt_fgets");                                     // rax = line ptr, rdx = line len
    emitter.instruction("test rdx, rdx");                                       // did the stream reach EOF?
    emitter.instruction("jz __rt_csv_parse_seek_x86");                          // EOF keeps the unterminated field
    emitter.instruction("mov QWORD PTR [rbp - 104], rax");                      // keep the continuation line pointer
    emitter.instruction("mov QWORD PTR [rbp - 112], rdx");                      // keep the continuation line length
    emitter.instruction("mov rax, r14");                                        // write cursor
    emitter.instruction("sub rax, rbx");                                        // field bytes already assembled
    emitter.instruction("lea rax, [rax + rdx + 1]");                            // plus the line and one spare byte
    emitter.instruction("cmp rax, QWORD PTR [rbp - 88]");                       // does the scratch still fit?
    emitter.instruction("jbe __rt_csv_parse_enc_next_line_x86");                // no growth needed
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // remember the grown capacity
    emitter.instruction("call __rt_heap_alloc");                                // allocate the grown scratch block
    emitter.instruction("mov rcx, r14");                                        // write cursor
    emitter.instruction("sub rcx, rbx");                                        // bytes to move
    emitter.instruction("mov rsi, rbx");                                        // old scratch cursor
    emitter.instruction("mov rdi, rax");                                        // new scratch cursor
    emitter.instruction("lea r14, [rax + rcx]");                                // the write cursor moves too
    emitter.label("__rt_csv_parse_grow_copy_x86");
    emitter.instruction("test rcx, rcx");                                       // all assembled bytes moved?
    emitter.instruction("jz __rt_csv_parse_grow_done_x86");                     // the grown scratch is ready
    emitter.instruction("movzx edx, BYTE PTR [rsi]");                           // load one assembled byte
    emitter.instruction("mov BYTE PTR [rdi], dl");                              // store it in the grown scratch
    emitter.instruction("add rsi, 1");                                          // advance the old cursor
    emitter.instruction("add rdi, 1");                                          // advance the new cursor
    emitter.instruction("sub rcx, 1");                                          // one byte fewer to move
    emitter.instruction("jmp __rt_csv_parse_grow_copy_x86");                    // keep moving
    emitter.label("__rt_csv_parse_grow_done_x86");
    emitter.instruction("xchg rax, rbx");                                       // adopt the grown block, free the old
    emitter.instruction("call __rt_heap_free");                                 // free the old scratch block
    emitter.label("__rt_csv_parse_enc_next_line_x86");
    emitter.instruction("mov r12, QWORD PTR [rbp - 104]");                      // scan the continuation line
    emitter.instruction("mov r15, r12");                                        // a new hunk starts at its start
    emitter.instruction("mov rdi, r12");                                        // continuation line start
    emitter.instruction("add rdi, QWORD PTR [rbp - 112]");                      // its buffer end
    emitter.instruction("mov QWORD PTR [rbp - 48], rdi");                       // remember its buffer end
    emit_trailing_x86_64(emitter, "r12", "rdi", "r13", "cont");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // buffer end
    emitter.instruction("sub rax, r13");                                        // its line-end length
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // remember the line-end length
    emitter.instruction("xor r11d, r11d");                                      // the enclosure is still open
    emitter.instruction("jmp __rt_csv_parse_enc_x86");                          // keep parsing the field

    emitter.label("__rt_csv_parse_enc_close_end_x86");
    emitter.instruction("mov rdx, r12");                                        // hunk end
    emitter.instruction("sub rdx, r15");                                        // hunk bytes plus the closing enclosure
    emitter.instruction("sub rdx, 1");                                          // drop the closing enclosure
    emit_copy_x86_64(emitter, "r15", "rdx", "enc_close_end");
    emitter.instruction("mov r15, r12");                                        // the hunk is consumed
    emitter.instruction("jmp __rt_csv_parse_seek_x86");                         // look for the separator

    emitter.label("__rt_csv_parse_enc_byte_x86");
    emitter.instruction("cmp r11, 1");                                          // is the byte escaped?
    emitter.instruction("je __rt_csv_parse_enc_escaped_x86");                   // keep it verbatim
    emitter.instruction("cmp r11, 2");                                          // did an enclosure precede it?
    emitter.instruction("je __rt_csv_parse_enc_after_x86");                     // decide doubled or closing
    emitter.instruction("movzx eax, BYTE PTR [r12]");                           // current enclosed byte
    emitter.instruction("cmp al, BYTE PTR [rbp - 63]");                         // is it an enclosure?
    emitter.instruction("jne __rt_csv_parse_enc_check_esc_x86");                // otherwise test for the escape
    emitter.instruction("mov r11d, 2");                                         // state 2: enclosure seen
    emitter.instruction("jmp __rt_csv_parse_enc_advance_x86");                  // consume it
    emitter.label("__rt_csv_parse_enc_check_esc_x86");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 64]");                       // packed controls
    emitter.instruction("shr rcx, 16");                                         // escape byte (256 = none)
    emitter.instruction("cmp rax, rcx");                                        // is it the escape byte?
    emitter.instruction("jne __rt_csv_parse_enc_advance_x86");                  // ordinary byte
    emitter.instruction("mov r11d, 1");                                         // state 1: the next byte is escaped
    emitter.label("__rt_csv_parse_enc_advance_x86");
    emitter.instruction("add r12, 1");                                          // consume the byte
    emitter.instruction("jmp __rt_csv_parse_enc_x86");                          // continue the enclosed field
    emitter.label("__rt_csv_parse_enc_escaped_x86");
    emitter.instruction("add r12, 1");                                          // keep the escaped byte
    emitter.instruction("xor r11d, r11d");                                      // back to state 0
    emitter.instruction("jmp __rt_csv_parse_enc_x86");                          // continue the enclosed field
    emitter.label("__rt_csv_parse_enc_after_x86");
    emitter.instruction("movzx eax, BYTE PTR [r12]");                           // byte after the enclosure
    emitter.instruction("cmp al, BYTE PTR [rbp - 63]");                         // is the enclosure doubled?
    emitter.instruction("je __rt_csv_parse_enc_doubled_x86");                   // keep one enclosure byte
    emitter.instruction("mov rdx, r12");                                        // hunk end
    emitter.instruction("sub rdx, r15");                                        // hunk bytes plus the closing enclosure
    emitter.instruction("sub rdx, 1");                                          // drop the closing enclosure
    emit_copy_x86_64(emitter, "r15", "rdx", "enc_close");
    emitter.instruction("mov r15, r12");                                        // trailing bytes start a new hunk
    emitter.instruction("jmp __rt_csv_parse_seek_x86");                         // look for the separator
    emitter.label("__rt_csv_parse_enc_doubled_x86");
    emitter.instruction("mov rdx, r12");                                        // hunk end
    emitter.instruction("sub rdx, r15");                                        // hunk bytes including one enclosure
    emit_copy_x86_64(emitter, "r15", "rdx", "enc_doubled");
    emitter.instruction("add r12, 1");                                          // skip the doubling enclosure
    emitter.instruction("mov r15, r12");                                        // a new hunk starts after it
    emitter.instruction("xor r11d, r11d");                                      // back to state 0
    emitter.instruction("jmp __rt_csv_parse_enc_x86");                          // continue the enclosed field

    // -- after the closing enclosure: bytes up to the separator join the field --
    emitter.label("__rt_csv_parse_seek_x86");
    emitter.instruction("movzx r8d, BYTE PTR [rbp - 64]");                      // separator byte
    emitter.label("__rt_csv_parse_seek_loop_x86");
    emitter.instruction("cmp r12, r13");                                        // reached the line end?
    emitter.instruction("jae __rt_csv_parse_enc_last_x86");                     // this is the last field
    emitter.instruction("movzx eax, BYTE PTR [r12]");                           // next byte
    emitter.instruction("cmp eax, r8d");                                        // is it the separator?
    emitter.instruction("je __rt_csv_parse_enc_more_x86");                      // another field follows
    emitter.instruction("add r12, 1");                                          // keep scanning
    emitter.instruction("jmp __rt_csv_parse_seek_loop_x86");                    // continue to the separator
    emitter.label("__rt_csv_parse_enc_more_x86");
    emitter.instruction("mov rdx, r12");                                        // hunk end
    emitter.instruction("sub rdx, r15");                                        // trailing hunk bytes
    emit_copy_x86_64(emitter, "r15", "rdx", "enc_more");
    emitter.instruction("add r12, 1");                                          // step past the separator
    emitter.instruction("mov rdx, r14");                                        // write cursor
    emitter.instruction("sub rdx, rbx");                                        // assembled field length
    emit_push_field_x86_64(emitter);
    emitter.instruction("jmp __rt_csv_parse_field_x86");                        // parse the next field
    emitter.label("__rt_csv_parse_enc_last_x86");
    emitter.instruction("mov rdx, r12");                                        // hunk end
    emitter.instruction("sub rdx, r15");                                        // trailing hunk bytes
    emit_copy_x86_64(emitter, "r15", "rdx", "enc_last");
    emitter.instruction("mov rdx, r14");                                        // write cursor
    emitter.instruction("sub rdx, rbx");                                        // assembled field length
    emit_push_field_x86_64(emitter);
    emitter.instruction("jmp __rt_csv_parse_finish_x86");                       // the record is complete

    // -- plain field: everything up to the separator, minus one trailing line end --
    emitter.label("__rt_csv_parse_plain_x86");
    emitter.instruction("mov r15, r12");                                        // the field hunk starts here
    emitter.instruction("movzx r8d, BYTE PTR [rbp - 64]");                      // separator byte
    emitter.label("__rt_csv_parse_plain_scan_x86");
    emitter.instruction("cmp r12, r13");                                        // reached the line end?
    emitter.instruction("jae __rt_csv_parse_plain_last_x86");                   // this is the last field
    emitter.instruction("movzx eax, BYTE PTR [r12]");                           // next byte
    emitter.instruction("cmp eax, r8d");                                        // is it the separator?
    emitter.instruction("je __rt_csv_parse_plain_more_x86");                    // another field follows
    emitter.instruction("add r12, 1");                                          // keep scanning
    emitter.instruction("jmp __rt_csv_parse_plain_scan_x86");                   // continue to the separator
    emitter.label("__rt_csv_parse_plain_more_x86");
    emitter.instruction("mov rdx, r12");                                        // hunk end
    emitter.instruction("sub rdx, r15");                                        // plain field bytes
    emit_copy_x86_64(emitter, "r15", "rdx", "plain_more");
    emitter.instruction("add r12, 1");                                          // step past the separator
    emit_trailing_x86_64(emitter, "rbx", "r14", "rdi", "plain_more");
    emitter.instruction("mov rdx, rdi");                                        // field end without a line end
    emitter.instruction("sub rdx, rbx");                                        // field length
    emit_push_field_x86_64(emitter);
    emitter.instruction("jmp __rt_csv_parse_field_x86");                        // parse the next field
    emitter.label("__rt_csv_parse_plain_last_x86");
    emitter.instruction("mov rdx, r12");                                        // hunk end
    emitter.instruction("sub rdx, r15");                                        // plain field bytes
    emit_copy_x86_64(emitter, "r15", "rdx", "plain_last");
    emit_trailing_x86_64(emitter, "rbx", "r14", "rdi", "plain_last");
    emitter.instruction("mov rdx, rdi");                                        // field end without a line end
    emitter.instruction("sub rdx, rbx");                                        // field length
    emit_push_field_x86_64(emitter);

    // -- release the field scratch and return the array --
    emitter.label("__rt_csv_parse_finish_x86");
    emitter.instruction("mov rax, rbx");                                        // the field scratch block
    emitter.instruction("call __rt_heap_free");                                 // release the field scratch block
    emitter.instruction("mov rax, QWORD PTR [rbp - 104]");                      // the last continuation line, if any
    emitter.instruction("call __rt_heap_free_safe");                            // release it when it is owned heap storage
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // return the result array
    emitter.instruction("add rsp, 72");                                         // release the parser state slots
    emitter.instruction("pop r15");                                             // restore callee-saved r15
    emitter.instruction("pop r14");                                             // restore callee-saved r14
    emitter.instruction("pop r13");                                             // restore callee-saved r13
    emitter.instruction("pop r12");                                             // restore callee-saved r12
    emitter.instruction("pop rbx");                                             // restore callee-saved rbx
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the parsed record
}

/// Emits an x86_64 byte copy of `len` bytes from `src` to the field cursor `r14`.
///
/// Clobbers `rax`, `rcx`, `rsi`; advances `r14` past the copied bytes.
fn emit_copy_x86_64(emitter: &mut Emitter, src: &str, len: &str, tag: &str) {
    let lp = format!("__rt_csv_parse_copy_{}_x86", tag);
    let done = format!("__rt_csv_parse_copy_{}_done_x86", tag);
    emitter.instruction(&format!("mov rsi, {}", src));                          // copy source cursor
    emitter.instruction(&format!("mov rcx, {}", len));                          // bytes left to copy
    emitter.label(&lp);
    emitter.instruction("test rcx, rcx");                                       // any byte left to copy?
    emitter.instruction(&format!("jz {}", done));                               // stop once every byte moved
    emitter.instruction("movzx eax, BYTE PTR [rsi]");                           // load one source byte
    emitter.instruction("mov BYTE PTR [r14], al");                              // append it to the field
    emitter.instruction("add rsi, 1");                                          // advance the source cursor
    emitter.instruction("add r14, 1");                                          // advance the field cursor
    emitter.instruction("sub rcx, 1");                                          // one byte fewer to copy
    emitter.instruction(&format!("jmp {}", lp));                                // copy the next byte
    emitter.label(&done);
}

/// Emits php-src's trailing line-end lookup: `out` = `end` minus one `\n`, `\r\n`, or `\r`.
///
/// `start`/`end` are registers bounding the bytes; `out` must differ from both. Clobbers
/// `rax`/`rcx`.
fn emit_trailing_x86_64(emitter: &mut Emitter, start: &str, end: &str, out: &str, tag: &str) {
    let done = format!("__rt_csv_parse_trail_{}_done_x86", tag);
    let newline = format!("__rt_csv_parse_trail_{}_nl_x86", tag);
    emitter.instruction(&format!("mov {}, {}", out, end));                      // assume no line end
    emitter.instruction(&format!("mov rcx, {}", end));                          // slice end
    emitter.instruction(&format!("sub rcx, {}", start));                        // bytes available
    emitter.instruction(&format!("jz {}", done));                               // an empty slice has no line end
    emitter.instruction(&format!("movzx eax, BYTE PTR [{} - 1]", end));         // last byte
    emitter.instruction("cmp eax, 10");                                         // does it end with \n?
    emitter.instruction(&format!("je {}", newline));                            // check for a preceding \r
    emitter.instruction("cmp eax, 13");                                         // does it end with a lone \r?
    emitter.instruction(&format!("jne {}", done));                              // no line end at all
    emitter.instruction(&format!("lea {}, [{} - 1]", out, end));                // drop the lone \r
    emitter.instruction(&format!("jmp {}", done));                              // line end found
    emitter.label(&newline);
    emitter.instruction(&format!("lea {}, [{} - 1]", out, end));                // drop the \n
    emitter.instruction("cmp rcx, 2");                                          // is there room for \r\n?
    emitter.instruction(&format!("jb {}", done));                               // a single \n
    emitter.instruction(&format!("movzx eax, BYTE PTR [{} - 2]", end));         // byte before the \n
    emitter.instruction("cmp eax, 13");                                         // is it \r?
    emitter.instruction(&format!("jne {}", done));                              // a plain \n
    emitter.instruction(&format!("lea {}, [{} - 2]", out, end));                // drop \r\n
    emitter.label(&done);
}

/// Emits an x86_64 push of the scratch field (`rbx`, length `rdx`) onto the result array.
fn emit_push_field_x86_64(emitter: &mut Emitter) {
    emitter.instruction("mov rsi, rbx");                                        // field bytes start at the scratch base
    emitter.instruction("mov rdi, QWORD PTR [rbp - 80]");                       // result array
    emitter.instruction("call __rt_array_push_str");                            // append an owned copy of the field
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep the possibly grown array
}
