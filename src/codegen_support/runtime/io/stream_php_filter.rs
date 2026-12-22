//! Purpose:
//! Emits `__rt_php_filter_contents`, the run-time `php://filter` reader: it opens the
//! `resource=` stream, builds php's read and write filter chains from the URL, and returns the
//! resource bytes passed through the read chain.
//!
//! Called from:
//! - `__rt_stream_url_contents` for `php://filter/` URLs, outer or nested.
//! - `crate::codegen_support::runtime::emitters` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - The URL grammar follows php 8.5: the first "/resource=" ends the filter list (none throws
//!   `Error`), the resource opens before any filter name is read, the list splits on '/' into
//!   `read=`, `write=` and bare segments and each segment on '|', and each name is url-decoded
//!   after that split. When "/resource=" directly follows "php://filter", php reads the filter
//!   list from the text after it, resource path included; so does this reader.
//! - Names are matched in two passes over the list. The first creates every filter, warning as
//!   php does for names it cannot find; the second applies the read chain to the resource bytes,
//!   so a decoder's notice follows every creation warning, as in php where it comes at read time.
//! - Write-chain filters are only created, since a reading open never writes through them.
//! - `FLAG_OPEN_ONLY` opens the resource without reading it, creates the filters and reports
//!   whether any was created, in this layer or a nested `php://filter` resource: php's filter
//!   stream is its resource with the filters attached, and php's compress wrappers cannot cast
//!   a filtered stream to a descriptor. `FLAG_MUST_SEEK` and `FLAG_INCLUDE` pass on to the
//!   resource open.
//! - Warnings and notices run the PHP error handler, which can throw. While the frame owns the
//!   resource (bytes or a kept descriptor) and the name buffer, a cleanup record in the
//!   exception activation chain points `__rt_php_filter_unwind` at it, which then releases
//!   both. Each owner slot is cleared before its normal release or hand-off, so a throw never
//!   releases anything twice; bytes passed to a `FLAG_APPLY` call belong to that call.
//! - Whether the resource is a phar stream (`_include_open_phar`, set by an include-style open
//!   through a `phar://` `include_path` entry) is kept in the frame once it opens and put back
//!   on the open-only return, so PHP code run while the filters are created cannot change the
//!   answer the caller's cast check reads.
//! - The resource opens with `FLAG_KEEP_OPEN`: a plain file or `php://` descriptor stays open,
//!   unread, until every layer has created its filters, as php reads its filter stream only
//!   then. A nested layer hands that open marker on; the outermost layer reads the descriptor
//!   (`__rt_stream_opened_take`) and applies the chains innermost first, re-walking each nested
//!   URL with `FLAG_APPLY`, which skips the open and the creation warnings. A resource read at
//!   open (`data:`, a compress wrapper, a user wrapper) applies each layer's chain as it returns.

use super::include_open::INCLUDE_PHAR_WORD;
use super::stream_url_contents::{
    emit_ci_prefix_test, emit_diag, emit_prefix_test, text_len, DiagPart, FLAG_APPLY,
    FLAG_INCLUDE, FLAG_KEEP_OPEN, FLAG_MUST_SEEK, FLAG_OPEN_ONLY, FLAG_QUIET,
};
use crate::codegen_support::runtime::arrays::value_error::{
    emit_throw_static_message_aarch64, emit_throw_static_message_x86_64,
    emit_throw_value_error_aarch64, emit_throw_value_error_x86_64,
};
use crate::codegen_support::stream_filters::catalog::{
    runtime_filter_names, FACTORY_ANY_PREFIXES, FACTORY_PREFIXES, FILTER_ID_BZIP2_DECOMPRESS,
    FILTER_ID_CONSUMED, FILTER_ID_FACTORY_MISS, FILTER_ID_UNSUPPORTED, FILTER_ID_ZLIB_INFLATE,
};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// zlib return codes with the text php's `zlib.inflate` filter prints for them (`zError()`).
const ZLIB_NOTICES: &[(i64, &str)] = &[
    (2, "_stream_diag_zlib_need_dict"),
    (-1, "_stream_diag_zlib_errno"),
    (-2, "_stream_diag_zlib_stream"),
    (-4, "_stream_diag_zlib_memory"),
    (-5, "_stream_diag_zlib_buffer"),
    (-6, "_stream_diag_zlib_version"),
];

/// Input bytes per `convert.base64-encode` step: a multiple of 3 whose 4/3 growth fills the
/// 64 KiB scratch `__rt_apply_stream_filter` encodes through.
const BASE64_CHUNK: i64 = 49152;
/// Input bytes per `convert.quoted-printable-encode` step: a third of that scratch.
const QPRINT_CHUNK: i64 = 21845;
/// Spare output room for one encoding step.
const STEP_ROOM: i64 = 65536;

/// Emits the packed filter-name table: `[length][case-sensitive prefix length][id][name]`
/// entries ended by a zero length byte.
pub(crate) fn emit_php_filter_data(out: &mut String) {
    out.push_str(".globl _stream_filter_names\n_stream_filter_names:\n");
    for (name, exact, id) in runtime_filter_names() {
        let mut bytes = vec![name.len() as u8, exact, id];
        bytes.extend_from_slice(name.as_bytes());
        let list = bytes.iter().map(u8::to_string).collect::<Vec<_>>().join(", ");
        out.push_str(&format!("    .byte {list}\n"));
    }
    out.push_str("    .byte 0\n");
}

// Frame of `__rt_php_filter_contents`, at the same offsets from `sp`/`rsp` on both targets.
const P_URL: usize = 0;
const P_URL_LEN: usize = 8;
const P_FN: usize = 16;
const P_FN_LEN: usize = 24;
const P_FLAGS: usize = 32;
const P_REG_START: usize = 40;
const P_REG_END: usize = 48;
const P_DATA: usize = 56;
const P_DATA_LEN: usize = 64;
const P_SCRATCH: usize = 72;
const P_PASS: usize = 80;
const P_CREATED: usize = 88;
const P_SEG_POS: usize = 96;
const P_CHAIN: usize = 104;
const P_TOK_POS: usize = 112;
const P_TOK_END: usize = 120;
const P_NAME: usize = 128;
const P_NAME_LEN: usize = 136;
const P_ID: usize = 144;
const P_STATUS: usize = 152;
const P_OUT: usize = 160;
const P_OUT_LEN: usize = 168;
const P_CHUNK: usize = 176;
const P_CHUNK_POS: usize = 184;
const P_CHUNK_LEN: usize = 192;
const P_RES: usize = 200;
const P_RES_LEN: usize = 208;
/// `_include_open_phar` as the resource open left it: a warning or a user filter's
/// `onCreate()` runs PHP code while the filters are created, and a nested include-style open
/// or compress read there rewrites the shared word, so the open-only return puts this back.
const P_PHAR: usize = 216;
/// The frame's cleanup record in the exception activation chain: previous activation, cleanup
/// callback (`__rt_php_filter_unwind`), its data (this frame's base), two unused words and the
/// GC owner visitor, null because the record publishes no owner slot.
const P_GUARD: usize = 224;
const P_FRAME: usize = 288;

/// Chain of the segment being read: 1 = read chain, 2 = write chain.
const CHAIN_WRITE: i64 = 2;

/// Emits `__rt_php_filter_contents` and its leaf helpers for the active target.
pub fn emit_stream_php_filter(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_url_decode_x86_64(emitter);
        emit_lookup_x86_64(emitter);
        emit_contents_x86_64(emitter);
    } else {
        emit_url_decode_aarch64(emitter);
        emit_lookup_aarch64(emitter);
        emit_contents_aarch64(emitter);
    }
    emit_unwind(emitter);
}

/// Emits the test for a resource that is itself a `php://filter` URL, in AArch64 `x1`/`x2`
/// (x86_64 `rax`/`rdx`), branching to `other` when it is not. It matches the prefix alone, as
/// `__rt_stream_url_kind` does before its registration scan: every layer of a nested URL opened
/// as a `php://filter` before any filter was created, so a wrapper an error handler registers
/// for `php` during a filter warning changes nothing for the chain already open.
fn emit_nested_filter_test(emitter: &mut Emitter, other: &str) {
    let (ptr, len) = if emitter.target.arch == Arch::AArch64 { ("x1", "x2") } else { ("rax", "rdx") };
    emit_ci_prefix_test(emitter, ptr, len, 0, "php://filter/", other);
}

/// Links the frame's cleanup record (`P_GUARD`) at the head of the exception activation chain,
/// so an error handler that throws from a warning or notice of this reader releases what the
/// frame owns.
fn emit_guard_link(emitter: &mut Emitter) {
    let scratch = if emitter.target.arch == Arch::AArch64 { "x10" } else { "r10" };
    abi::emit_load_symbol_to_reg(emitter, scratch, "_exc_call_frame_top", 0);
    abi::emit_store_to_sp(emitter, scratch, P_GUARD);
    abi::emit_symbol_address(emitter, scratch, "__rt_php_filter_unwind");
    abi::emit_store_to_sp(emitter, scratch, P_GUARD + 8);
    abi::emit_temporary_stack_address(emitter, scratch, 0);
    abi::emit_store_to_sp(emitter, scratch, P_GUARD + 16);
    abi::emit_load_int_immediate(emitter, scratch, 0);
    for offset in [24, 32, 40] {
        abi::emit_store_to_sp(emitter, scratch, P_GUARD + offset);
    }
    abi::emit_temporary_stack_address(emitter, scratch, P_GUARD);
    abi::emit_store_reg_to_symbol(emitter, scratch, "_exc_call_frame_top", 0);
}

/// Unlinks the frame's cleanup record on return; keeps the return registers.
fn emit_guard_unlink(emitter: &mut Emitter) {
    let scratch = if emitter.target.arch == Arch::AArch64 { "x10" } else { "r10" };
    abi::emit_load_temporary_stack_slot(emitter, scratch, P_GUARD);
    abi::emit_store_reg_to_symbol(emitter, scratch, "_exc_call_frame_top", 0);
}

/// Emits `__rt_php_filter_unwind`, the cleanup callback the exception unwinder calls with the
/// base of a `__rt_php_filter_contents` frame whose error handler threw: it frees the name
/// buffer and releases the resource (closing a kept descriptor, freeing bytes), clearing each
/// slot first. Input: AArch64 `x0`, x86_64 `rdi`.
fn emit_unwind(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: php_filter unwind cleanup ---");
    emitter.label_global("__rt_php_filter_unwind");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("stp x29, x30, [sp, #-32]!");                       // save frame pointer and return address
        emitter.instruction("mov x29, sp");                                     // establish the frame pointer
        emitter.instruction("str x0, [sp, #16]");                               // the unwound reader frame
        emitter.instruction(&format!("ldr x9, [x0, #{P_SCRATCH}]"));            // its name buffer
        emitter.instruction(&format!("str xzr, [x0, #{P_SCRATCH}]"));           // released once
        emitter.instruction("cbz x9, __rt_pfu_scratch_done");                   // not allocated yet
        emitter.instruction("mov x0, x9");                                      // the name buffer
        emitter.instruction("bl __rt_heap_free_safe");                          // release it
        emitter.label("__rt_pfu_scratch_done");
        emitter.instruction("ldr x9, [sp, #16]");                               // the unwound reader frame
        emitter.instruction(&format!("ldp x1, x2, [x9, #{P_DATA}]"));           // the resource it holds
        emitter.instruction(&format!("str xzr, [x9, #{P_DATA}]"));              // released once
        emitter.instruction("cbz x1, __rt_pfu_done");                           // nothing opened yet
        emitter.instruction("bl __rt_stream_opened_release");                   // close the descriptor or free the bytes
        emitter.label("__rt_pfu_done");
        emitter.instruction("ldp x29, x30, [sp], #32");                         // restore frame pointer and return address
    } else {
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the frame pointer
        emitter.instruction("sub rsp, 16");                                     // one slot, keeping the stack 16-byte aligned
        emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                    // the unwound reader frame
        emitter.instruction(&format!("mov rax, QWORD PTR [rdi + {P_SCRATCH}]")); // its name buffer
        emitter.instruction(&format!("mov QWORD PTR [rdi + {P_SCRATCH}], 0"));  // released once
        emitter.instruction("test rax, rax");                                   // allocated yet?
        emitter.instruction("jz __rt_pfu_scratch_done_x86");                    // no
        emitter.instruction("call __rt_heap_free_safe");                        // release it
        emitter.label("__rt_pfu_scratch_done_x86");
        emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                     // the unwound reader frame
        emitter.instruction(&format!("mov rax, QWORD PTR [r9 + {P_DATA}]"));    // the resource it holds
        emitter.instruction(&format!("mov rdx, QWORD PTR [r9 + {P_DATA_LEN}]")); // its length or descriptor
        emitter.instruction(&format!("mov QWORD PTR [r9 + {P_DATA}], 0"));      // released once
        emitter.instruction("test rax, rax");                                   // opened yet?
        emitter.instruction("jz __rt_pfu_done_x86");                            // no
        emitter.instruction("call __rt_stream_opened_release");                 // close the descriptor or free the bytes
        emitter.label("__rt_pfu_done_x86");
        emitter.instruction("leave");                                           // release the frame and restore the caller frame pointer
    }
    emitter.instruction("ret");                                                 // back to the unwinder
}

/// The diagnostic parts of the warnings and notices this reader prints.
fn filter_warning(kind: &'static str, tail: &'static str) -> [DiagPart; 6] {
    [
        DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(P_FN, P_FN_LEN),
        DiagPart::Text("_stream_diag_call_tail"), DiagPart::Text(kind),
        DiagPart::Slot(P_NAME, P_NAME_LEN), DiagPart::Text(tail),
    ]
}

/// A notice naming the calling function, as php's decoding filters report a failed read.
fn filter_notice(text: &'static str) -> [DiagPart; 4] {
    [
        DiagPart::Text("_stream_diag_notice"), DiagPart::Slot(P_FN, P_FN_LEN),
        DiagPart::Text("_stream_diag_call_tail"), DiagPart::Text(text),
    ]
}

/// Emits the AArch64 `__rt_pf_url_decode`: `x1`/`x2` = encoded name, `x3` = output buffer of at
/// least `x2` bytes; returns `x1` = the buffer and `x2` = the decoded length, cut at the first
/// NUL as php's C-string filter lookup does. `+` decodes to a space. A leaf.
fn emit_url_decode_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: php_filter url_decode ---");
    emitter.label_global("__rt_pf_url_decode");
    emitter.instruction("mov x4, #0");                                          // read index
    emitter.instruction("mov x5, #0");                                          // write index
    emitter.label("__rt_pfd_loop");
    emitter.instruction("cmp x4, x2");                                          // decoded the whole name?
    emitter.instruction("b.hs __rt_pfd_done");                                  // yes: return it
    emitter.instruction("ldrb w6, [x1, x4]");                                   // next encoded byte
    emitter.instruction("cmp w6, #0x2b");                                       // '+'?
    emitter.instruction("b.ne __rt_pfd_not_plus");                              // no: maybe an escape
    emitter.instruction("mov w6, #0x20");                                       // '+' decodes to a space
    emitter.instruction("b __rt_pfd_single");                                   // store it
    emitter.label("__rt_pfd_not_plus");
    emitter.instruction("cmp w6, #0x25");                                       // '%'?
    emitter.instruction("b.ne __rt_pfd_single");                                // no: copy the byte
    emitter.instruction("add x7, x4, #2");                                      // index of the second hex digit
    emitter.instruction("cmp x7, x2");                                          // are two more bytes present?
    emitter.instruction("b.hs __rt_pfd_single");                                // no: keep the '%'
    emitter.instruction("add x7, x1, x4");                                      // address of the '%'
    for (offset, reg, label) in [(1, "w8", "__rt_pfd_hi"), (2, "w10", "__rt_pfd_lo")] {
        emitter.instruction(&format!("ldrb {reg}, [x7, #{offset}]"));           // hex digit candidate
        emitter.instruction(&format!("sub w11, {reg}, #0x30"));                 // value if it is a decimal digit
        emitter.instruction("cmp w11, #9");                                     // a decimal digit?
        emitter.instruction(&format!("b.ls {label}"));                          // yes: keep its value
        emitter.instruction(&format!("orr w11, {reg}, #0x20"));                 // fold an ASCII letter to lowercase
        emitter.instruction("sub w11, w11, #0x61");                             // offset from 'a'
        emitter.instruction("cmp w11, #5");                                     // one of 'a'..'f'?
        emitter.instruction("b.hi __rt_pfd_single");                            // no: keep the '%'
        emitter.instruction("add w11, w11, #10");                               // hex letter value
        emitter.label(label);
        emitter.instruction(&format!("mov {reg}, w11"));                        // keep the digit value
    }
    emitter.instruction("lsl w6, w8, #4");                                      // high nibble
    emitter.instruction("orr w6, w6, w10");                                     // decoded byte
    emitter.instruction("cbz w6, __rt_pfd_done");                               // a NUL ends php's C-string name
    emitter.instruction("strb w6, [x3, x5]");                                   // store the decoded byte
    emitter.instruction("add x5, x5, #1");                                      // advance the write index
    emitter.instruction("add x4, x4, #3");                                      // skip the escape
    emitter.instruction("b __rt_pfd_loop");                                     // decode the next byte
    emitter.label("__rt_pfd_single");
    emitter.instruction("cbz w6, __rt_pfd_done");                               // a NUL ends php's C-string name
    emitter.instruction("strb w6, [x3, x5]");                                   // store the byte
    emitter.instruction("add x5, x5, #1");                                      // advance the write index
    emitter.instruction("add x4, x4, #1");                                      // advance the read index
    emitter.instruction("b __rt_pfd_loop");                                     // decode the next byte
    emitter.label("__rt_pfd_done");
    emitter.instruction("mov x1, x3");                                          // return the decoded name
    emitter.instruction("mov x2, x5");                                          // and its length
    emitter.instruction("ret");                                                 // return to the filter reader
}

/// Emits the x86_64 `__rt_pf_url_decode`: `rax`/`rdx` = encoded name, `rdi` = output buffer;
/// returns `rax`/`rdx` = the decoded name. A leaf that clobbers `rcx`, `rsi` and `r8`-`r11`.
fn emit_url_decode_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: php_filter url_decode ---");
    emitter.label_global("__rt_pf_url_decode");
    emitter.instruction("xor ecx, ecx");                                        // read index
    emitter.instruction("xor esi, esi");                                        // write index
    emitter.label("__rt_pfd_loop_x86");
    emitter.instruction("cmp rcx, rdx");                                        // decoded the whole name?
    emitter.instruction("jae __rt_pfd_done_x86");                               // yes: return it
    emitter.instruction("movzx r8d, BYTE PTR [rax + rcx]");                     // next encoded byte
    emitter.instruction("cmp r8d, 0x2b");                                       // '+'?
    emitter.instruction("jne __rt_pfd_not_plus_x86");                           // no: maybe an escape
    emitter.instruction("mov r8d, 0x20");                                       // '+' decodes to a space
    emitter.instruction("jmp __rt_pfd_single_x86");                             // store it
    emitter.label("__rt_pfd_not_plus_x86");
    emitter.instruction("cmp r8d, 0x25");                                       // '%'?
    emitter.instruction("jne __rt_pfd_single_x86");                             // no: copy the byte
    emitter.instruction("lea r9, [rcx + 2]");                                   // index of the second hex digit
    emitter.instruction("cmp r9, rdx");                                         // are two more bytes present?
    emitter.instruction("jae __rt_pfd_single_x86");                             // no: keep the '%'
    for (offset, reg, label) in [(1, "r10d", "__rt_pfd_hi_x86"), (2, "r11d", "__rt_pfd_lo_x86")] {
        emitter.instruction(&format!("movzx r9d, BYTE PTR [rax + rcx + {offset}]")); // hex digit candidate
        emitter.instruction(&format!("mov {reg}, r9d"));                        // copy the candidate
        emitter.instruction(&format!("sub {reg}, 0x30"));                       // value if it is a decimal digit
        emitter.instruction(&format!("cmp {reg}, 9"));                          // a decimal digit?
        emitter.instruction(&format!("jbe {label}"));                           // yes: keep its value
        emitter.instruction(&format!("mov {reg}, r9d"));                        // reload the candidate
        emitter.instruction(&format!("or {reg}, 0x20"));                        // fold an ASCII letter to lowercase
        emitter.instruction(&format!("sub {reg}, 0x61"));                       // offset from 'a'
        emitter.instruction(&format!("cmp {reg}, 5"));                          // one of 'a'..'f'?
        emitter.instruction("ja __rt_pfd_single_x86");                          // no: keep the '%'
        emitter.instruction(&format!("add {reg}, 10"));                         // hex letter value
        emitter.label(label);
    }
    emitter.instruction("shl r10d, 4");                                         // high nibble
    emitter.instruction("or r10d, r11d");                                       // decoded byte
    emitter.instruction("test r10d, r10d");                                     // a NUL?
    emitter.instruction("jz __rt_pfd_done_x86");                                // a NUL ends php's C-string name
    emitter.instruction("mov BYTE PTR [rdi + rsi], r10b");                      // store the decoded byte
    emitter.instruction("inc rsi");                                             // advance the write index
    emitter.instruction("add rcx, 3");                                          // skip the escape
    emitter.instruction("jmp __rt_pfd_loop_x86");                               // decode the next byte
    emitter.label("__rt_pfd_single_x86");
    emitter.instruction("test r8d, r8d");                                       // a NUL?
    emitter.instruction("jz __rt_pfd_done_x86");                                // a NUL ends php's C-string name
    emitter.instruction("mov BYTE PTR [rdi + rsi], r8b");                       // store the byte
    emitter.instruction("inc rsi");                                             // advance the write index
    emitter.instruction("inc rcx");                                             // advance the read index
    emitter.instruction("jmp __rt_pfd_loop_x86");                               // decode the next byte
    emitter.label("__rt_pfd_done_x86");
    emitter.instruction("mov rax, rdi");                                        // return the decoded name
    emitter.instruction("mov rdx, rsi");                                        // and its length
    emitter.instruction("ret");                                                 // return to the filter reader
}

/// Emits the factory-prefix tail shared by both lookup bodies: names under a factory prefix
/// that matched no table entry.
fn emit_lookup_prefixes(emitter: &mut Emitter, ptr: &str, len: &str, out: &str, suffix: &str) {
    let mut rules: Vec<(&str, u8)> = FACTORY_ANY_PREFIXES.to_vec();
    rules.extend(FACTORY_PREFIXES.iter().map(|prefix| (*prefix, FILTER_ID_FACTORY_MISS)));
    for (index, (prefix, id)) in rules.iter().enumerate() {
        let next = format!("__rt_pfl_prefix_{index}{suffix}");
        emit_prefix_test(emitter, ptr, len, 0, prefix, &next, false);
        abi::emit_load_int_immediate(emitter, out, *id as i64);
        emitter.instruction("ret");                                             // a factory prefix decides the result
        emitter.label(&next);
    }
    abi::emit_load_int_immediate(emitter, out, 0);
    emitter.instruction("ret");                                                 // no filter of that name
}

/// Emits the AArch64 `__rt_pf_lookup`: `x1`/`x2` = decoded name; returns `x0` = runtime id,
/// 0 for an unknown name or 255 for an unknown name under a factory prefix. A leaf.
fn emit_lookup_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: php_filter lookup ---");
    emitter.label_global("__rt_pf_lookup");
    abi::emit_symbol_address(emitter, "x4", "_stream_filter_names");
    emitter.label("__rt_pfl_entry");
    emitter.instruction("ldrb w5, [x4]");                                       // entry name length
    emitter.instruction("cbz w5, __rt_pfl_prefixes");                           // end of the table
    emitter.instruction("ldrb w6, [x4, #1]");                                   // case-sensitive prefix length
    emitter.instruction("ldrb w7, [x4, #2]");                                   // entry id
    emitter.instruction("add x8, x4, #3");                                      // entry name bytes
    emitter.instruction("cmp x5, x2");                                          // same length as the name?
    emitter.instruction("b.ne __rt_pfl_next");                                  // no: next entry
    emitter.instruction("mov x10, #0");                                         // byte index
    emitter.label("__rt_pfl_cmp");
    emitter.instruction("cmp x10, x5");                                         // compared every byte?
    emitter.instruction("b.hs __rt_pfl_found");                                 // yes: this entry
    emitter.instruction("ldrb w11, [x1, x10]");                                 // name byte
    emitter.instruction("cmp x10, x6");                                         // inside the case-sensitive prefix?
    emitter.instruction("b.lo __rt_pfl_exact");                                 // yes: compare it as is
    emitter.instruction("sub w12, w11, #0x41");                                 // offset from 'A'
    emitter.instruction("cmp w12, #25");                                        // an uppercase letter?
    emitter.instruction("b.hi __rt_pfl_exact");                                 // no: compare it as is
    emitter.instruction("add w11, w11, #32");                                   // lowercase it for the factory's strcasecmp
    emitter.label("__rt_pfl_exact");
    emitter.instruction("ldrb w12, [x8, x10]");                                 // entry byte
    emitter.instruction("cmp w11, w12");                                        // the same byte?
    emitter.instruction("b.ne __rt_pfl_next");                                  // no: next entry
    emitter.instruction("add x10, x10, #1");                                    // next byte
    emitter.instruction("b __rt_pfl_cmp");                                      // keep comparing
    emitter.label("__rt_pfl_found");
    emitter.instruction("mov x0, x7");                                          // return the entry id
    emitter.instruction("ret");                                                 // found
    emitter.label("__rt_pfl_next");
    emitter.instruction("add x4, x8, x5");                                      // skip to the next entry
    emitter.instruction("b __rt_pfl_entry");                                    // compare it
    emitter.label("__rt_pfl_prefixes");
    emit_lookup_prefixes(emitter, "x1", "x2", "x0", "");
}

/// Emits the x86_64 `__rt_pf_lookup`: `rax`/`rdx` = decoded name; returns the id in `r8`.
/// A leaf that clobbers `rcx`, `rsi`, `rdi` and `r9`-`r11`.
fn emit_lookup_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: php_filter lookup ---");
    emitter.label_global("__rt_pf_lookup");
    abi::emit_symbol_address(emitter, "r10", "_stream_filter_names");
    emitter.label("__rt_pfl_entry_x86");
    emitter.instruction("movzx r11d, BYTE PTR [r10]");                          // entry name length
    emitter.instruction("test r11d, r11d");                                     // end of the table?
    emitter.instruction("jz __rt_pfl_prefixes_x86");                            // yes: try the factory prefixes
    emitter.instruction("movzx ecx, BYTE PTR [r10 + 1]");                       // case-sensitive prefix length
    emitter.instruction("cmp r11, rdx");                                        // same length as the name?
    emitter.instruction("jne __rt_pfl_next_x86");                               // no: next entry
    emitter.instruction("xor esi, esi");                                        // byte index
    emitter.label("__rt_pfl_cmp_x86");
    emitter.instruction("cmp rsi, r11");                                        // compared every byte?
    emitter.instruction("jae __rt_pfl_found_x86");                              // yes: this entry
    emitter.instruction("movzx edi, BYTE PTR [rax + rsi]");                     // name byte
    emitter.instruction("cmp rsi, rcx");                                        // inside the case-sensitive prefix?
    emitter.instruction("jb __rt_pfl_exact_x86");                               // yes: compare it as is
    emitter.instruction("mov r9d, edi");                                        // copy the name byte
    emitter.instruction("sub r9d, 0x41");                                       // offset from 'A'
    emitter.instruction("cmp r9d, 25");                                         // an uppercase letter?
    emitter.instruction("ja __rt_pfl_exact_x86");                               // no: compare it as is
    emitter.instruction("add edi, 32");                                         // lowercase it for the factory's strcasecmp
    emitter.label("__rt_pfl_exact_x86");
    emitter.instruction("movzx r9d, BYTE PTR [r10 + rsi + 3]");                 // entry byte
    emitter.instruction("cmp edi, r9d");                                        // the same byte?
    emitter.instruction("jne __rt_pfl_next_x86");                               // no: next entry
    emitter.instruction("inc rsi");                                             // next byte
    emitter.instruction("jmp __rt_pfl_cmp_x86");                                // keep comparing
    emitter.label("__rt_pfl_found_x86");
    emitter.instruction("movzx r8d, BYTE PTR [r10 + 2]");                       // return the entry id
    emitter.instruction("ret");                                                 // found
    emitter.label("__rt_pfl_next_x86");
    emitter.instruction("lea r10, [r10 + r11 + 3]");                            // skip to the next entry
    emitter.instruction("jmp __rt_pfl_entry_x86");                              // compare it
    emitter.label("__rt_pfl_prefixes_x86");
    emit_lookup_prefixes(emitter, "rax", "rdx", "r8", "_x86");
}

/// Emits the AArch64 `__rt_php_filter_contents`.
///
/// Input: `x1`/`x2` = `php://filter/` URL, `x3`/`x4` = calling function name, `x5` = flags,
/// and under `FLAG_APPLY` `x6`/`x7` = owned bytes to filter (the call consumes them).
/// Output: `x1`/`x2` = owned filtered bytes, or `x1` = 0 when the resource did not open;
/// under `FLAG_KEEP_OPEN`, the resource's open marker when it kept a descriptor unread;
/// under `FLAG_OPEN_ONLY`, what the resource open returned unfiltered (the caller reads it with
/// `__rt_stream_opened_take` or releases it with `__rt_stream_opened_release`) and `x0` = 1
/// when a filter was created, else 0.
fn emit_contents_aarch64(emitter: &mut Emitter) {
    let record = P_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: php_filter_contents ---");
    emitter.label_global("__rt_php_filter_contents");
    emitter.instruction(&format!("sub sp, sp, #{P_FRAME}"));                    // reserve the filter reader frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{record}]"));             // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{record}"));                    // establish the filter reader frame pointer
    emitter.instruction(&format!("stp x1, x2, [sp, #{P_URL}]"));                // save the URL
    emitter.instruction(&format!("stp x3, x4, [sp, #{P_FN}]"));                 // save the calling function name
    emitter.instruction(&format!("str x5, [sp, #{P_FLAGS}]"));                  // save the open flags
    emitter.instruction(&format!("tst x5, #{FLAG_APPLY}"));                     // does the caller pass bytes?
    emitter.instruction("csel x6, x6, xzr, ne");                                // their pointer, or none
    emitter.instruction("csel x7, x7, xzr, ne");                                // their length, or none
    emitter.instruction(&format!("stp x6, x7, [sp, #{P_DATA}]"));               // the bytes this frame owns
    emitter.instruction(&format!("str xzr, [sp, #{P_SCRATCH}]"));               // no name buffer yet
    emitter.instruction(&format!("str xzr, [sp, #{P_CREATED}]"));               // no filter created yet
    emitter.instruction(&format!("str xzr, [sp, #{P_PASS}]"));                  // the first pass creates the filters

    // -- the first "/resource=" after "php://filter" ends the filter list --
    emitter.instruction("mov x9, #12");                                         // candidate index of the '/'
    emitter.label("__rt_pfc_find");
    emitter.instruction("add x10, x9, #10");                                    // end of a "/resource=" there
    emitter.instruction("cmp x10, x2");                                         // does it fit in the URL?
    emitter.instruction("b.hi __rt_pfc_no_resource");                           // no: php throws
    emitter.instruction("add x11, x1, x9");                                     // candidate address
    for (index, byte) in b"/resource=".iter().enumerate() {
        emitter.instruction(&format!("ldrb w12, [x11, #{index}]"));             // candidate byte
        emitter.instruction(&format!("cmp w12, #{byte}"));                      // matches "/resource="?
        emitter.instruction("b.ne __rt_pfc_find_next");                         // no: try the next index
    }
    emitter.instruction("b __rt_pfc_found");                                    // found the resource
    emitter.label("__rt_pfc_find_next");
    emitter.instruction("add x9, x9, #1");                                      // next candidate index
    emitter.instruction("b __rt_pfc_find");                                     // keep searching
    emitter.label("__rt_pfc_no_resource");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address before throwing
    emitter.instruction(&format!("add sp, sp, #{P_FRAME}"));                    // release the frame before the non-returning throw
    emit_throw_static_message_aarch64(
        emitter, "_spl_error_class_id", "_stream_msg_no_resource", text_len("_stream_msg_no_resource"),
    );

    emitter.label("__rt_pfc_found");
    emitter.instruction("add x11, x1, #12");                                    // the '/' after "php://filter"
    emitter.instruction("add x12, x11, #1");                                    // the filter list starts after it
    emitter.instruction("add x13, x1, x2");                                     // end of the URL
    emitter.instruction("add x10, x1, x9");                                     // the '/' of "/resource="
    emitter.instruction("cmp x10, x11");                                        // does "/resource=" follow "php://filter"?
    emitter.instruction("csel x14, x10, x13, ne");                              // then php reads the list to the end of the URL
    emitter.instruction(&format!("stp x12, x14, [sp, #{P_REG_START}]"));        // save the filter list bounds
    emitter.instruction("add x10, x10, #10");                                   // the resource path
    emitter.instruction("sub x11, x13, x10");                                   // its length
    emitter.instruction(&format!("stp x10, x11, [sp, #{P_RES}]"));              // save the resource path
    emitter.instruction("cbnz x11, __rt_pfc_open");                             // a resource to open
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address before throwing
    emitter.instruction(&format!("add sp, sp, #{P_FRAME}"));                    // release the frame before the non-returning throw
    emit_throw_value_error_aarch64(emitter, "_stream_msg_path_empty", text_len("_stream_msg_path_empty"));

    // -- php opens the resource, quietly, before reading any filter name --
    emitter.label("__rt_pfc_open");
    emit_guard_link(emitter);
    emitter.instruction(&format!("ldr x5, [sp, #{P_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x5, #{FLAG_APPLY}"));                     // applying the chain to given bytes?
    emitter.instruction("b.ne __rt_pfc_scratch");                               // yes: the resource is already read
    emitter.instruction(&format!("mov x9, #{}", FLAG_OPEN_ONLY | FLAG_MUST_SEEK | FLAG_INCLUDE)); // the flags the resource inherits
    emitter.instruction("and x5, x5, x9");                                      // the resource opens the same way
    emitter.instruction(&format!("orr x5, x5, #{FLAG_KEEP_OPEN}"));             // and stays unread until the filters exist
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_RES}]"));                // resource path
    emitter.instruction(&format!("ldp x3, x4, [sp, #{P_FN}]"));                 // calling function name
    emitter.instruction("bl __rt_stream_inner_read");                           // open the resource, x0 = 1 when it carries a filter
    emitter.instruction("cbz x1, __rt_pfc_fail");                               // the resource did not open
    emitter.instruction(&format!("stp x1, x2, [sp, #{P_DATA}]"));               // save the resource bytes or open marker
    emitter.instruction(&format!("str x0, [sp, #{P_CREATED}]"));                // a nested php://filter's filters are on this stream too
    abi::emit_load_symbol_to_reg(emitter, "x9", INCLUDE_PHAR_WORD, 0);
    emitter.instruction(&format!("str x9, [sp, #{P_PHAR}]"));                   // keep whether the resource is a phar stream
    emitter.label("__rt_pfc_scratch");
    emitter.instruction(&format!("ldp x9, x10, [sp, #{P_REG_START}]"));         // filter list bounds
    emitter.instruction("sub x0, x10, x9");                                     // the longest decoded name
    emitter.instruction("add x0, x0, #8");                                      // never an empty block
    emitter.instruction("bl __rt_stream_out_alloc");                            // buffer for decoded names
    emitter.instruction(&format!("str x0, [sp, #{P_SCRATCH}]"));                // save it
    emitter.instruction(&format!("ldr x9, [sp, #{P_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x9, #{FLAG_APPLY}"));                     // applying the chain to given bytes?
    emitter.instruction("b.ne __rt_pfc_nested");                                // yes: nested chains first, then this one

    // -- walk the filter list: '/' separates segments --
    emitter.label("__rt_pfc_walk");
    emitter.instruction(&format!("ldr x9, [sp, #{P_REG_START}]"));              // first segment
    emitter.instruction(&format!("str x9, [sp, #{P_SEG_POS}]"));                // start the segment cursor
    emitter.label("__rt_pfc_segment");
    emitter.instruction(&format!("ldr x10, [sp, #{P_SEG_POS}]"));               // segment start
    emitter.instruction(&format!("ldr x11, [sp, #{P_REG_END}]"));               // end of the filter list
    emitter.instruction("cmp x10, x11");                                        // past the last segment?
    emitter.instruction("b.hs __rt_pfc_walked");                                // yes: this pass is complete
    emitter.instruction("mov x12, x10");                                        // segment end cursor
    emitter.label("__rt_pfc_segment_scan");
    emitter.instruction("cmp x12, x11");                                        // at the end of the list?
    emitter.instruction("b.hs __rt_pfc_segment_found");                         // yes: the segment ends here
    emitter.instruction("ldrb w13, [x12]");                                     // next byte
    emitter.instruction("cmp w13, #0x2f");                                      // '/'?
    emitter.instruction("b.eq __rt_pfc_segment_found");                         // yes: the segment ends here
    emitter.instruction("add x12, x12, #1");                                    // advance the cursor
    emitter.instruction("b __rt_pfc_segment_scan");                             // keep scanning
    emitter.label("__rt_pfc_segment_found");
    emitter.instruction("add x13, x12, #1");                                    // the next segment follows the '/'
    emitter.instruction(&format!("str x13, [sp, #{P_SEG_POS}]"));               // advance the segment cursor
    emitter.instruction("cmp x10, x12");                                        // an empty segment?
    emitter.instruction("b.eq __rt_pfc_segment");                               // php's strtok skips it
    emitter.instruction("sub x13, x12, x10");                                   // segment length
    emitter.instruction("mov x14, #1");                                         // a bare segment joins the read chain
    emit_prefix_test(emitter, "x10", "x13", 0, "read=", "__rt_pfc_not_read", true);
    emitter.instruction("add x10, x10, #5");                                    // the read chain list
    emitter.instruction("b __rt_pfc_chain");                                    // split it
    emitter.label("__rt_pfc_not_read");
    emit_prefix_test(emitter, "x10", "x13", 0, "write=", "__rt_pfc_chain", true);
    emitter.instruction("add x10, x10, #6");                                    // the write chain list
    emitter.instruction(&format!("mov x14, #{CHAIN_WRITE}"));                   // these filters join the write chain
    emitter.label("__rt_pfc_chain");
    emitter.instruction(&format!("str x14, [sp, #{P_CHAIN}]"));                 // save the segment's chain
    emitter.instruction(&format!("stp x10, x12, [sp, #{P_TOK_POS}]"));          // save the segment's name list

    // -- '|' separates the names of a segment --
    emitter.label("__rt_pfc_token");
    emitter.instruction(&format!("ldp x10, x11, [sp, #{P_TOK_POS}]"));          // name cursor and segment end
    emitter.instruction("cmp x10, x11");                                        // past the last name?
    emitter.instruction("b.hs __rt_pfc_segment");                               // yes: next segment
    emitter.instruction("mov x12, x10");                                        // name end cursor
    emitter.label("__rt_pfc_token_scan");
    emitter.instruction("cmp x12, x11");                                        // at the segment end?
    emitter.instruction("b.hs __rt_pfc_token_found");                           // yes: the name ends here
    emitter.instruction("ldrb w13, [x12]");                                     // next byte
    emitter.instruction("cmp w13, #0x7c");                                      // '|'?
    emitter.instruction("b.eq __rt_pfc_token_found");                           // yes: the name ends here
    emitter.instruction("add x12, x12, #1");                                    // advance the cursor
    emitter.instruction("b __rt_pfc_token_scan");                               // keep scanning
    emitter.label("__rt_pfc_token_found");
    emitter.instruction("add x13, x12, #1");                                    // the next name follows the '|'
    emitter.instruction(&format!("str x13, [sp, #{P_TOK_POS}]"));               // advance the name cursor
    emitter.instruction("cmp x10, x12");                                        // an empty name?
    emitter.instruction("b.eq __rt_pfc_token");                                 // php's strtok skips it
    emitter.instruction("mov x1, x10");                                         // encoded name
    emitter.instruction("sub x2, x12, x10");                                    // its length
    emitter.instruction(&format!("ldr x3, [sp, #{P_SCRATCH}]"));                // decode into the name buffer
    emitter.instruction("bl __rt_pf_url_decode");                               // x1/x2 = decoded name
    emitter.instruction(&format!("stp x1, x2, [sp, #{P_NAME}]"));               // save it for the diagnostics
    emitter.instruction("bl __rt_pf_lookup");                                   // x0 = filter id
    emit_decoder_availability(emitter);
    emitter.instruction(&format!("str x0, [sp, #{P_ID}]"));                     // save the filter id
    emitter.instruction(&format!("ldr x9, [sp, #{P_PASS}]"));                   // which pass?
    emitter.instruction("cbnz x9, __rt_pfc_apply");                             // the second pass applies the filter

    // -- first pass: create the filter or warn as php does --
    emitter.instruction("cbz x0, __rt_pfc_warn_locate");                        // no such filter
    emitter.instruction(&format!("cmp x0, #{FILTER_ID_FACTORY_MISS}"));         // unknown name under a factory prefix?
    emitter.instruction("b.eq __rt_pfc_warn_create_locate");                    // the factory found no such filter
    emitter.instruction(&format!("cmp x0, #{FILTER_ID_UNSUPPORTED}"));          // a filter this reader cannot apply?
    emitter.instruction("b.ne __rt_pfc_created");                               // no: created
    emitter.instruction(&format!("ldr x9, [sp, #{P_CHAIN}]"));                  // reload the chain
    emitter.instruction(&format!("cmp x9, #{CHAIN_WRITE}"));                    // only created for the write chain?
    emitter.instruction("b.ne __rt_pfc_warn_create");                           // a read chain would need it applied
    emitter.label("__rt_pfc_created");
    emitter.instruction(&format!("ldr x9, [sp, #{P_CREATED}]"));                // created filters
    emitter.instruction("add x9, x9, #1");                                      // one more
    emitter.instruction(&format!("str x9, [sp, #{P_CREATED}]"));                // save the count
    emitter.instruction("b __rt_pfc_token");                                    // next name
    emitter.label("__rt_pfc_warn_locate");
    emit_diag(emitter, &filter_warning("_stream_diag_locate", "_stream_diag_quote_end"));
    emitter.instruction("b __rt_pfc_warn_create");                              // then php's chain warning
    emitter.label("__rt_pfc_warn_create_locate");
    emit_diag(emitter, &filter_warning("_stream_diag_create_or_locate", "_stream_diag_quote_end"));
    emitter.label("__rt_pfc_warn_create");
    emit_diag(emitter, &filter_warning("_stream_diag_create", "_stream_diag_paren_end"));
    emitter.instruction("b __rt_pfc_token");                                    // next name

    // -- second pass: apply the read chain to the resource bytes --
    emitter.label("__rt_pfc_apply");
    emitter.instruction(&format!("ldr x9, [sp, #{P_CHAIN}]"));                  // reload the chain
    emitter.instruction(&format!("cmp x9, #{CHAIN_WRITE}"));                    // a write-chain filter?
    emitter.instruction("b.eq __rt_pfc_token");                                 // a reading open never writes through it
    emitter.instruction(&format!("cmp x0, #{FILTER_ID_ZLIB_INFLATE}"));         // zlib.inflate?
    emitter.instruction("b.eq __rt_pfc_inflate");                               // decode with zlib
    emitter.instruction(&format!("cmp x0, #{FILTER_ID_BZIP2_DECOMPRESS}"));     // bzip2.decompress?
    emitter.instruction("b.eq __rt_pfc_bunzip");                                // decode with bzip2
    emitter.instruction("cmp x0, #6");                                          // convert.base64-encode?
    emitter.instruction("b.eq __rt_pfc_grow");                                  // grows the bytes
    emitter.instruction("cmp x0, #8");                                          // convert.quoted-printable-encode?
    emitter.instruction("b.eq __rt_pfc_grow");                                  // grows the bytes
    emitter.instruction(&format!("cmp x0, #{FILTER_ID_CONSUMED}"));             // consumed?
    emitter.instruction("b.ne __rt_pfc_not_consumed");                          // no: another filter
    emitter.instruction(&format!("str xzr, [sp, #{P_DATA_LEN}]"));              // a read chain through consumed yields nothing
    emitter.instruction("b __rt_pfc_token");                                    // next name
    emitter.label("__rt_pfc_not_consumed");
    emitter.instruction("cbz x0, __rt_pfc_token");                              // not created: nothing to apply
    emitter.instruction("cmp x0, #9");                                          // an in-place transform?
    emitter.instruction("b.hi __rt_pfc_token");                                 // no: nothing this reader applies
    emitter.instruction("mov x3, x0");                                          // filter id
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_DATA}]"));               // the bytes
    emitter.instruction("bl __rt_apply_stream_filter");                         // transform them in place, x2 = new length
    emitter.instruction(&format!("str x2, [sp, #{P_DATA_LEN}]"));               // save the new length
    emitter.instruction("b __rt_pfc_token");                                    // next name

    emitter.label("__rt_pfc_inflate");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_DATA}]"));               // the compressed bytes
    emitter.instruction("mov x3, #1");                                          // zlib.inflate filter mode
    emitter.instruction("bl __rt_stream_inflate");                              // x1/x2 = decoded bytes, x0 = status
    emitter.instruction("b __rt_pfc_decoded");                                  // replace the bytes
    emitter.label("__rt_pfc_bunzip");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_DATA}]"));               // the compressed bytes
    emitter.instruction("mov x3, #1");                                          // bzip2.decompress filter mode
    emitter.instruction("bl __rt_stream_bunzip");                               // x1/x2 = decoded bytes, x0 = status
    emitter.label("__rt_pfc_decoded");
    emitter.instruction(&format!("str x0, [sp, #{P_STATUS}]"));                 // save the decoder status
    emitter.instruction(&format!("ldr x0, [sp, #{P_DATA}]"));                   // the compressed bytes
    emitter.instruction(&format!("stp x1, x2, [sp, #{P_DATA}]"));               // keep the decoded bytes
    emitter.instruction("bl __rt_heap_free_safe");                              // release the compressed bytes
    emitter.instruction(&format!("ldr x9, [sp, #{P_STATUS}]"));                 // reload the decoder status
    emitter.instruction("cbz x9, __rt_pfc_token");                              // decoded cleanly
    emitter.instruction(&format!("ldr x10, [sp, #{P_ID}]"));                    // which decoder?
    emitter.instruction(&format!("cmp x10, #{FILTER_ID_BZIP2_DECOMPRESS}"));    // bzip2?
    emitter.instruction("b.eq __rt_pfc_notice_bzip2");                          // bzip2's notice
    for (code, symbol) in ZLIB_NOTICES {
        let next = format!("__rt_pfc_notice_not_{}", code.unsigned_abs() + if *code < 0 { 100 } else { 0 });
        if *code < 0 {
            emitter.instruction(&format!("cmn x9, #{}", -code));                // this zlib code?
        } else {
            emitter.instruction(&format!("cmp x9, #{code}"));                   // this zlib code?
        }
        emitter.instruction(&format!("b.ne {next}"));                           // no: the next code
        emit_diag(emitter, &filter_notice(symbol));
        emitter.instruction("b __rt_pfc_token");                                // next name
        emitter.label(&next);
    }
    emit_diag(emitter, &filter_notice("_stream_diag_zlib_data"));
    emitter.instruction("b __rt_pfc_token");                                    // next name
    emitter.label("__rt_pfc_notice_bzip2");
    emit_diag(emitter, &filter_notice("_stream_diag_bzip2_failed"));
    emitter.instruction("b __rt_pfc_token");                                    // next name

    // -- growing encoders run through their scratch in steps --
    emitter.label("__rt_pfc_grow");
    emitter.instruction(&format!("ldr x9, [sp, #{P_DATA_LEN}]"));               // input length
    emitter.instruction("cmp x0, #6");                                          // base64?
    emitter.instruction("b.ne __rt_pfc_grow_qp");                               // no: quoted-printable
    abi::emit_load_int_immediate(emitter, "x10", BASE64_CHUNK);
    emitter.instruction("mov x11, #3");                                         // base64 groups of three bytes
    emitter.instruction("udiv x12, x9, x11");                                   // whole groups
    emitter.instruction("lsl x12, x12, #2");                                    // four output bytes each
    emitter.instruction("b __rt_pfc_grow_alloc");                               // allocate the output
    emitter.label("__rt_pfc_grow_qp");
    abi::emit_load_int_immediate(emitter, "x10", QPRINT_CHUNK);
    emitter.instruction("add x12, x9, x9, lsl #1");                             // at most three output bytes per input byte
    emitter.label("__rt_pfc_grow_alloc");
    emitter.instruction(&format!("str x10, [sp, #{P_CHUNK}]"));                 // save the step size
    abi::emit_load_int_immediate(emitter, "x11", STEP_ROOM);
    emitter.instruction("add x0, x12, x11");                                    // room for the last step
    emitter.instruction("bl __rt_stream_out_alloc");                            // output block
    emitter.instruction(&format!("str x0, [sp, #{P_OUT}]"));                    // save it
    emitter.instruction(&format!("str xzr, [sp, #{P_OUT_LEN}]"));               // nothing encoded yet
    emitter.instruction(&format!("str xzr, [sp, #{P_CHUNK_POS}]"));             // from the first input byte
    emitter.label("__rt_pfc_grow_step");
    emitter.instruction(&format!("ldr x9, [sp, #{P_CHUNK_POS}]"));              // input position
    emitter.instruction(&format!("ldr x10, [sp, #{P_DATA_LEN}]"));              // input length
    emitter.instruction("cmp x9, x10");                                         // encoded everything?
    emitter.instruction("b.hs __rt_pfc_grow_done");                             // yes: keep the output
    emitter.instruction("sub x11, x10, x9");                                    // remaining input
    emitter.instruction(&format!("ldr x12, [sp, #{P_CHUNK}]"));                 // step size
    emitter.instruction("cmp x11, x12");                                        // more than one step left?
    emitter.instruction("csel x11, x12, x11, hi");                              // this step's input length
    emitter.instruction(&format!("str x11, [sp, #{P_CHUNK_LEN}]"));             // save it
    emitter.instruction(&format!("ldr x0, [sp, #{P_OUT}]"));                    // output block
    emitter.instruction(&format!("ldr x12, [sp, #{P_OUT_LEN}]"));               // encoded so far
    emitter.instruction("add x0, x0, x12");                                     // the step encodes in place after it
    emitter.instruction(&format!("ldr x1, [sp, #{P_DATA}]"));                   // input bytes
    emitter.instruction("add x1, x1, x9");                                      // this step's input
    emitter.instruction("mov x2, x11");                                         // its length
    emitter.bl_c("memcpy");                                                     // stage the step's input
    emitter.instruction(&format!("ldr x1, [sp, #{P_OUT}]"));                    // output block
    emitter.instruction(&format!("ldr x12, [sp, #{P_OUT_LEN}]"));               // encoded so far
    emitter.instruction("add x1, x1, x12");                                     // the staged input
    emitter.instruction(&format!("ldr x2, [sp, #{P_CHUNK_LEN}]"));              // its length
    emitter.instruction(&format!("ldr x3, [sp, #{P_ID}]"));                     // filter id
    emitter.instruction("bl __rt_apply_stream_filter");                         // encode it in place, x2 = output length
    emitter.instruction(&format!("ldr x12, [sp, #{P_OUT_LEN}]"));               // encoded so far
    emitter.instruction("add x12, x12, x2");                                    // plus this step
    emitter.instruction(&format!("str x12, [sp, #{P_OUT_LEN}]"));               // save it
    emitter.instruction(&format!("ldr x9, [sp, #{P_CHUNK_POS}]"));              // input position
    emitter.instruction(&format!("ldr x11, [sp, #{P_CHUNK_LEN}]"));             // this step's input length
    emitter.instruction("add x9, x9, x11");                                     // advance past it
    emitter.instruction(&format!("str x9, [sp, #{P_CHUNK_POS}]"));              // save the position
    emitter.instruction("b __rt_pfc_grow_step");                                // next step
    emitter.label("__rt_pfc_grow_done");
    emitter.instruction(&format!("ldr x0, [sp, #{P_DATA}]"));                   // the input bytes
    emitter.instruction("bl __rt_heap_free_safe");                              // release them
    emitter.instruction(&format!("ldr x9, [sp, #{P_OUT}]"));                    // the encoded bytes
    emitter.instruction(&format!("ldr x10, [sp, #{P_OUT_LEN}]"));               // their length
    emitter.instruction(&format!("stp x9, x10, [sp, #{P_DATA}]"));              // become the bytes
    emitter.instruction("b __rt_pfc_token");                                    // next name

    // -- after the first pass: an open-only probe stops here, a read applies the chain --
    emitter.label("__rt_pfc_walked");
    emitter.instruction(&format!("ldr x9, [sp, #{P_PASS}]"));                   // which pass ended?
    emitter.instruction("cbnz x9, __rt_pfc_done");                              // the second: return the bytes
    emitter.instruction(&format!("ldr x9, [sp, #{P_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x9, #{FLAG_OPEN_ONLY}"));                 // only opening the stream?
    emitter.instruction("b.ne __rt_pfc_opened");                                // yes: return what the open returned
    emitter.instruction(&format!("ldr x10, [sp, #{P_DATA}]"));                  // what the resource open returned
    abi::emit_symbol_address(emitter, "x11", "_stream_opened");
    emitter.instruction("cmp x10, x11");                                        // a descriptor kept open, unread?
    emitter.instruction("b.ne __rt_pfc_second_pass");                           // no: bytes, with nested chains applied
    emitter.instruction(&format!("tst x9, #{FLAG_KEEP_OPEN}"));                 // the resource of an outer php://filter?
    emitter.instruction("b.ne __rt_pfc_opened");                                // yes: it reads after its own warnings
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_DATA}]"));               // the open marker
    emitter.instruction("bl __rt_stream_opened_take");                          // x1/x2 = the bytes, read now that every filter exists
    emitter.instruction(&format!("stp x1, x2, [sp, #{P_DATA}]"));               // they become the bytes
    emitter.instruction("cbz x1, __rt_pfc_take_failed");                        // nothing was open to read

    // -- the chains of nested php://filter resources apply first, innermost first --
    emitter.label("__rt_pfc_nested");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_RES}]"));                // resource path
    emit_nested_filter_test(emitter, "__rt_pfc_second_pass");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_RES}]"));                // the nested URL
    emitter.instruction(&format!("ldp x3, x4, [sp, #{P_FN}]"));                 // calling function name
    emitter.instruction(&format!("mov x5, #{}", FLAG_APPLY | FLAG_QUIET));      // apply its chains to these bytes
    emitter.instruction(&format!("ldp x6, x7, [sp, #{P_DATA}]"));               // the bytes, owned by the call
    emitter.instruction(&format!("stp xzr, xzr, [sp, #{P_DATA}]"));             // no longer this frame's to release
    emitter.instruction("bl __rt_php_filter_contents");                         // x1/x2 = the bytes through the nested chains
    emitter.instruction(&format!("stp x1, x2, [sp, #{P_DATA}]"));               // they become the bytes
    emitter.instruction("b __rt_pfc_second_pass");                              // then this layer's chain

    emitter.label("__rt_pfc_take_failed");
    emitter.instruction(&format!("ldr x0, [sp, #{P_SCRATCH}]"));                // the name buffer
    emitter.instruction(&format!("str xzr, [sp, #{P_SCRATCH}]"));               // released once
    emitter.instruction("bl __rt_heap_free_safe");                              // release it
    emitter.instruction("b __rt_pfc_fail");                                     // the stream cannot be read
    emitter.label("__rt_pfc_opened");
    emitter.instruction(&format!("ldr x0, [sp, #{P_SCRATCH}]"));                // the name buffer
    emitter.instruction(&format!("str xzr, [sp, #{P_SCRATCH}]"));               // released once
    emitter.instruction("bl __rt_heap_free_safe");                              // release it
    emitter.instruction(&format!("ldr x0, [sp, #{P_CREATED}]"));                // created filters
    emitter.instruction("cmp x0, #0");                                          // was any created?
    emitter.instruction("cset x0, ne");                                         // then php cannot cast this stream
    emitter.instruction(&format!("ldr x9, [sp, #{P_PHAR}]"));                   // whether the resource is a phar stream
    abi::emit_store_reg_to_symbol(emitter, "x9", INCLUDE_PHAR_WORD, 0);
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_DATA}]"));               // return what the resource open returned
    emitter.instruction("b __rt_pfc_return");                                   // return the probe result
    emitter.label("__rt_pfc_second_pass");
    emitter.instruction("mov x9, #1");                                          // the second pass
    emitter.instruction(&format!("str x9, [sp, #{P_PASS}]"));                   // applies the read chain
    emitter.instruction("b __rt_pfc_walk");                                     // walk the list again
    emitter.label("__rt_pfc_done");
    emitter.instruction(&format!("ldr x0, [sp, #{P_SCRATCH}]"));                // the name buffer
    emitter.instruction(&format!("str xzr, [sp, #{P_SCRATCH}]"));               // released once
    emitter.instruction("bl __rt_heap_free_safe");                              // release it
    emitter.instruction("mov x0, #0");                                          // not a cast failure
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_DATA}]"));               // return the filtered bytes
    emitter.instruction("b __rt_pfc_return");                                   // done

    emitter.label("__rt_pfc_fail");
    emitter.instruction(&format!("ldr x9, [sp, #{P_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x9, #{FLAG_QUIET}"));                     // an inner open?
    emitter.instruction("b.ne __rt_pfc_fail_quiet");                            // an inner open fails silently
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(P_FN, P_FN_LEN),
        DiagPart::Text("_stream_diag_open_paren"), DiagPart::Slot(P_URL, P_URL_LEN),
        DiagPart::Text("_stream_diag_open_failed"),
    ]);
    emitter.label("__rt_pfc_fail_quiet");
    emitter.instruction("mov x0, #0");                                          // not a cast failure
    emitter.instruction("mov x1, #0");                                          // null string pointer = PHP false
    emitter.instruction("mov x2, #0");                                          // zero failure length
    emitter.label("__rt_pfc_return");
    emit_guard_unlink(emitter);
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{P_FRAME}"));                    // release the filter reader frame
    emitter.instruction("ret");                                                 // return the filtered bytes
}

/// Emits the decoder-availability check after `__rt_pf_lookup`: a decoder whose library this
/// program does not link counts as a filter the reader cannot apply.
fn emit_decoder_availability(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let id_reg = if arm { "x0" } else { "r8" };
    for (id, slot) in [
        (FILTER_ID_ZLIB_INFLATE, "_zlib_inflate_init2_fn"),
        (FILTER_ID_BZIP2_DECOMPRESS, "_bz2_decompress_init_fn"),
    ] {
        let next = format!("__rt_pfc_avail_{id}");
        if arm {
            emitter.instruction(&format!("cmp {id_reg}, #{id}"));               // this decoder?
            emitter.instruction(&format!("b.ne {next}"));                       // no: keep the id
            abi::emit_symbol_address(emitter, "x9", slot);
            emitter.instruction("ldr x9, [x9]");                                // was its library published?
            emitter.instruction(&format!("cbnz x9, {next}"));                   // yes: keep the id
            emitter.instruction(&format!("mov {id_reg}, #{FILTER_ID_UNSUPPORTED}")); // no: it cannot be applied
        } else {
            emitter.instruction(&format!("cmp {id_reg}, {id}"));                // this decoder?
            emitter.instruction(&format!("jne {next}_x86"));                    // no: keep the id
            abi::emit_load_symbol_to_reg(emitter, "r9", slot, 0);
            emitter.instruction("test r9, r9");                                 // was its library published?
            emitter.instruction(&format!("jnz {next}_x86"));                    // yes: keep the id
            emitter.instruction(&format!("mov {id_reg}, {FILTER_ID_UNSUPPORTED}")); // no: it cannot be applied
        }
        emitter.label(&if arm { next } else { format!("{next}_x86") });
    }
}

/// Emits the x86_64 `__rt_php_filter_contents`, with the AArch64 frame layout at `rsp`.
///
/// Input: `rax`/`rdx` = URL, `rdi`/`rsi` = calling function name, `rcx` = flags, and under
/// `FLAG_APPLY` `r8`/`r9` = owned bytes to filter.
/// Output: `rax`/`rdx` = owned filtered bytes or `rax` = 0; `rcx` = 1 for a filtered
/// open-only probe.
fn emit_contents_x86_64(emitter: &mut Emitter) {
    let locals = P_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: php_filter_contents ---");
    emitter.label_global("__rt_php_filter_contents");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the filter reader frame pointer
    emitter.instruction(&format!("sub rsp, {locals}"));                         // reserve the filter reader frame, 16-byte aligned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_URL}], rax"));        // save the URL pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_URL_LEN}], rdx"));    // save the URL length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_FN}], rdi"));         // save the calling function name pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_FN_LEN}], rsi"));     // save the calling function name length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_FLAGS}], rcx"));      // save the open flags
    emitter.instruction(&format!("test ecx, {FLAG_APPLY}"));                    // does the caller pass bytes?
    emitter.instruction("jnz __rt_pfc_given_x86");                              // yes: keep them
    emitter.instruction("xor r8d, r8d");                                        // no bytes
    emitter.instruction("xor r9d, r9d");                                        // and no length
    emitter.label("__rt_pfc_given_x86");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA}], r8"));        // the bytes this frame owns
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA_LEN}], r9"));    // and their length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_SCRATCH}], 0"));      // no name buffer yet
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_CREATED}], 0"));      // no filter created yet
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_PASS}], 0"));         // the first pass creates the filters

    // -- the first "/resource=" after "php://filter" ends the filter list --
    emitter.instruction("mov r9d, 12");                                         // candidate index of the '/'
    emitter.label("__rt_pfc_find_x86");
    emitter.instruction("lea r10, [r9 + 10]");                                  // end of a "/resource=" there
    emitter.instruction("cmp r10, rdx");                                        // does it fit in the URL?
    emitter.instruction("ja __rt_pfc_no_resource_x86");                         // no: php throws
    for (index, byte) in b"/resource=".iter().enumerate() {
        emitter.instruction(&format!("cmp BYTE PTR [rax + r9 + {index}], {byte}")); // matches "/resource="?
        emitter.instruction("jne __rt_pfc_find_next_x86");                      // no: try the next index
    }
    emitter.instruction("jmp __rt_pfc_found_x86");                              // found the resource
    emitter.label("__rt_pfc_find_next_x86");
    emitter.instruction("inc r9");                                              // next candidate index
    emitter.instruction("jmp __rt_pfc_find_x86");                               // keep searching
    emitter.label("__rt_pfc_no_resource_x86");
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the frame before the non-returning throw
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before throwing
    emit_throw_static_message_x86_64(
        emitter, "_spl_error_class_id", "_stream_msg_no_resource", text_len("_stream_msg_no_resource"),
    );

    emitter.label("__rt_pfc_found_x86");
    emitter.instruction("lea r11, [rax + 12]");                                 // the '/' after "php://filter"
    emitter.instruction("lea r8, [r11 + 1]");                                   // the filter list starts after it
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_REG_START}], r8"));   // save the list start
    emitter.instruction("lea rcx, [rax + rdx]");                                // end of the URL
    emitter.instruction("lea r10, [rax + r9]");                                 // the '/' of "/resource="
    emitter.instruction("mov r8, r10");                                         // the list ends there
    emitter.instruction("cmp r10, r11");                                        // does "/resource=" follow "php://filter"?
    emitter.instruction("cmove r8, rcx");                                       // then php reads the list to the end of the URL
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_REG_END}], r8"));     // save the list end
    emitter.instruction("add r10, 10");                                         // the resource path
    emitter.instruction("sub rcx, r10");                                        // its length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_RES}], r10"));        // save the resource path
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_RES_LEN}], rcx"));    // save its length
    emitter.instruction("test rcx, rcx");                                       // an empty resource?
    emitter.instruction("jnz __rt_pfc_open_x86");                               // no: open it
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the frame before the non-returning throw
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before throwing
    emit_throw_value_error_x86_64(emitter, "_stream_msg_path_empty", text_len("_stream_msg_path_empty"));

    // -- php opens the resource, quietly, before reading any filter name --
    emitter.label("__rt_pfc_open_x86");
    emit_guard_link(emitter);
    emitter.instruction(&format!("test QWORD PTR [rsp + {P_FLAGS}], {FLAG_APPLY}")); // applying the chain to given bytes?
    emitter.instruction("jnz __rt_pfc_scratch_x86");                            // yes: the resource is already read
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_RES}]"));        // resource path pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_RES_LEN}]"));    // resource path length
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {P_FN}]"));         // calling function name pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {P_FN_LEN}]"));     // calling function name length
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {P_FLAGS}]"));      // reload the open flags
    emitter.instruction(&format!("and ecx, {}", FLAG_OPEN_ONLY | FLAG_MUST_SEEK | FLAG_INCLUDE)); // the resource opens the same way
    emitter.instruction(&format!("or ecx, {FLAG_KEEP_OPEN}"));                  // and stays unread until the filters exist
    emitter.instruction("call __rt_stream_inner_read");                         // open the resource, rcx = 1 when it carries a filter
    emitter.instruction("test rax, rax");                                       // did it open?
    emitter.instruction("jz __rt_pfc_fail_x86");                                // no: the wrapper does not open
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA}], rax"));       // save the resource bytes or open marker
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA_LEN}], rdx"));   // save their length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_CREATED}], rcx"));    // a nested php://filter's filters are on this stream too
    abi::emit_load_symbol_to_reg(emitter, "r8", INCLUDE_PHAR_WORD, 0);
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_PHAR}], r8"));        // keep whether the resource is a phar stream
    emitter.label("__rt_pfc_scratch_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_REG_END}]"));    // end of the filter list
    emitter.instruction(&format!("sub rax, QWORD PTR [rsp + {P_REG_START}]"));  // the longest decoded name
    emitter.instruction("add rax, 8");                                          // never an empty block
    emitter.instruction("call __rt_stream_out_alloc");                          // buffer for decoded names
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_SCRATCH}], rax"));    // save it
    emitter.instruction(&format!("test QWORD PTR [rsp + {P_FLAGS}], {FLAG_APPLY}")); // applying the chain to given bytes?
    emitter.instruction("jnz __rt_pfc_nested_x86");                             // yes: nested chains first, then this one

    // -- walk the filter list: '/' separates segments --
    emitter.label("__rt_pfc_walk_x86");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {P_REG_START}]"));  // first segment
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_SEG_POS}], r10"));    // start the segment cursor
    emitter.label("__rt_pfc_segment_x86");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {P_SEG_POS}]"));    // segment start
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {P_REG_END}]"));    // end of the filter list
    emitter.instruction("cmp r10, r11");                                        // past the last segment?
    emitter.instruction("jae __rt_pfc_walked_x86");                             // yes: this pass is complete
    emitter.instruction("mov rcx, r10");                                        // segment end cursor
    emitter.label("__rt_pfc_segment_scan_x86");
    emitter.instruction("cmp rcx, r11");                                        // at the end of the list?
    emitter.instruction("jae __rt_pfc_segment_found_x86");                      // yes: the segment ends here
    emitter.instruction("cmp BYTE PTR [rcx], 0x2f");                            // '/'?
    emitter.instruction("je __rt_pfc_segment_found_x86");                       // yes: the segment ends here
    emitter.instruction("inc rcx");                                             // advance the cursor
    emitter.instruction("jmp __rt_pfc_segment_scan_x86");                       // keep scanning
    emitter.label("__rt_pfc_segment_found_x86");
    emitter.instruction("lea r8, [rcx + 1]");                                   // the next segment follows the '/'
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_SEG_POS}], r8"));     // advance the segment cursor
    emitter.instruction("cmp r10, rcx");                                        // an empty segment?
    emitter.instruction("je __rt_pfc_segment_x86");                             // php's strtok skips it
    emitter.instruction("mov rdx, rcx");                                        // segment end
    emitter.instruction("sub rdx, r10");                                        // segment length
    emitter.instruction("mov r8d, 1");                                          // a bare segment joins the read chain
    emit_prefix_test(emitter, "r10", "rdx", 0, "read=", "__rt_pfc_not_read_x86", true);
    emitter.instruction("add r10, 5");                                          // the read chain list
    emitter.instruction("jmp __rt_pfc_chain_x86");                              // split it
    emitter.label("__rt_pfc_not_read_x86");
    emit_prefix_test(emitter, "r10", "rdx", 0, "write=", "__rt_pfc_chain_x86", true);
    emitter.instruction("add r10, 6");                                          // the write chain list
    emitter.instruction(&format!("mov r8d, {CHAIN_WRITE}"));                    // these filters join the write chain
    emitter.label("__rt_pfc_chain_x86");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_CHAIN}], r8"));       // save the segment's chain
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_TOK_POS}], r10"));    // save the name cursor
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_TOK_END}], rcx"));    // save the segment end

    // -- '|' separates the names of a segment --
    emitter.label("__rt_pfc_token_x86");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {P_TOK_POS}]"));    // name cursor
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {P_TOK_END}]"));    // segment end
    emitter.instruction("cmp r10, r11");                                        // past the last name?
    emitter.instruction("jae __rt_pfc_segment_x86");                            // yes: next segment
    emitter.instruction("mov rcx, r10");                                        // name end cursor
    emitter.label("__rt_pfc_token_scan_x86");
    emitter.instruction("cmp rcx, r11");                                        // at the segment end?
    emitter.instruction("jae __rt_pfc_token_found_x86");                        // yes: the name ends here
    emitter.instruction("cmp BYTE PTR [rcx], 0x7c");                            // '|'?
    emitter.instruction("je __rt_pfc_token_found_x86");                         // yes: the name ends here
    emitter.instruction("inc rcx");                                             // advance the cursor
    emitter.instruction("jmp __rt_pfc_token_scan_x86");                         // keep scanning
    emitter.label("__rt_pfc_token_found_x86");
    emitter.instruction("lea r8, [rcx + 1]");                                   // the next name follows the '|'
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_TOK_POS}], r8"));     // advance the name cursor
    emitter.instruction("cmp r10, rcx");                                        // an empty name?
    emitter.instruction("je __rt_pfc_token_x86");                               // php's strtok skips it
    emitter.instruction("mov rax, r10");                                        // encoded name
    emitter.instruction("mov rdx, rcx");                                        // name end
    emitter.instruction("sub rdx, r10");                                        // its length
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {P_SCRATCH}]"));    // decode into the name buffer
    emitter.instruction("call __rt_pf_url_decode");                             // rax/rdx = decoded name
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_NAME}], rax"));       // save it for the diagnostics
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_NAME_LEN}], rdx"));   // and its length
    emitter.instruction("call __rt_pf_lookup");                                 // r8 = filter id
    emit_decoder_availability(emitter);
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_ID}], r8"));          // save the filter id
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {P_PASS}], 0"));         // which pass?
    emitter.instruction("jne __rt_pfc_apply_x86");                              // the second pass applies the filter

    // -- first pass: create the filter or warn as php does --
    emitter.instruction("test r8, r8");                                         // no such filter?
    emitter.instruction("jz __rt_pfc_warn_locate_x86");                         // warn
    emitter.instruction(&format!("cmp r8, {FILTER_ID_FACTORY_MISS}"));          // unknown name under a factory prefix?
    emitter.instruction("je __rt_pfc_warn_create_locate_x86");                  // the factory found no such filter
    emitter.instruction(&format!("cmp r8, {FILTER_ID_UNSUPPORTED}"));           // a filter this reader cannot apply?
    emitter.instruction("jne __rt_pfc_created_x86");                            // no: created
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {P_CHAIN}], {CHAIN_WRITE}")); // only created for the write chain?
    emitter.instruction("jne __rt_pfc_warn_create_x86");                        // a read chain would need it applied
    emitter.label("__rt_pfc_created_x86");
    emitter.instruction(&format!("inc QWORD PTR [rsp + {P_CREATED}]"));         // one more created filter
    emitter.instruction("jmp __rt_pfc_token_x86");                              // next name
    emitter.label("__rt_pfc_warn_locate_x86");
    emit_diag(emitter, &filter_warning("_stream_diag_locate", "_stream_diag_quote_end"));
    emitter.instruction("jmp __rt_pfc_warn_create_x86");                        // then php's chain warning
    emitter.label("__rt_pfc_warn_create_locate_x86");
    emit_diag(emitter, &filter_warning("_stream_diag_create_or_locate", "_stream_diag_quote_end"));
    emitter.label("__rt_pfc_warn_create_x86");
    emit_diag(emitter, &filter_warning("_stream_diag_create", "_stream_diag_paren_end"));
    emitter.instruction("jmp __rt_pfc_token_x86");                              // next name

    // -- second pass: apply the read chain to the resource bytes --
    emitter.label("__rt_pfc_apply_x86");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {P_CHAIN}], {CHAIN_WRITE}")); // a write-chain filter?
    emitter.instruction("je __rt_pfc_token_x86");                               // a reading open never writes through it
    emitter.instruction(&format!("cmp r8, {FILTER_ID_ZLIB_INFLATE}"));          // zlib.inflate?
    emitter.instruction("je __rt_pfc_inflate_x86");                             // decode with zlib
    emitter.instruction(&format!("cmp r8, {FILTER_ID_BZIP2_DECOMPRESS}"));      // bzip2.decompress?
    emitter.instruction("je __rt_pfc_bunzip_x86");                              // decode with bzip2
    emitter.instruction("cmp r8, 6");                                           // convert.base64-encode?
    emitter.instruction("je __rt_pfc_grow_x86");                                // grows the bytes
    emitter.instruction("cmp r8, 8");                                           // convert.quoted-printable-encode?
    emitter.instruction("je __rt_pfc_grow_x86");                                // grows the bytes
    emitter.instruction(&format!("cmp r8, {FILTER_ID_CONSUMED}"));              // consumed?
    emitter.instruction("jne __rt_pfc_not_consumed_x86");                       // no: another filter
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA_LEN}], 0"));     // a read chain through consumed yields nothing
    emitter.instruction("jmp __rt_pfc_token_x86");                              // next name
    emitter.label("__rt_pfc_not_consumed_x86");
    emitter.instruction("test r8, r8");                                         // not created?
    emitter.instruction("jz __rt_pfc_token_x86");                               // nothing to apply
    emitter.instruction("cmp r8, 9");                                           // an in-place transform?
    emitter.instruction("ja __rt_pfc_token_x86");                               // no: nothing this reader applies
    emitter.instruction("mov rcx, r8");                                         // filter id
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_DATA}]"));       // the bytes
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_DATA_LEN}]"));   // their length
    emit_apply_filter_call_x86_64(emitter);
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA_LEN}], rdx"));   // save the new length
    emitter.instruction("jmp __rt_pfc_token_x86");                              // next name

    emitter.label("__rt_pfc_inflate_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_DATA}]"));       // the compressed bytes
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_DATA_LEN}]"));   // their length
    emitter.instruction("mov ecx, 1");                                          // zlib.inflate filter mode
    emitter.instruction("call __rt_stream_inflate");                            // rax/rdx = decoded bytes, rcx = status
    emitter.instruction("jmp __rt_pfc_decoded_x86");                            // replace the bytes
    emitter.label("__rt_pfc_bunzip_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_DATA}]"));       // the compressed bytes
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_DATA_LEN}]"));   // their length
    emitter.instruction("mov ecx, 1");                                          // bzip2.decompress filter mode
    emitter.instruction("call __rt_stream_bunzip");                             // rax/rdx = decoded bytes, rcx = status
    emitter.label("__rt_pfc_decoded_x86");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_STATUS}], rcx"));     // save the decoder status
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {P_DATA}]"));        // the compressed bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA}], rax"));       // keep the decoded bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA_LEN}], rdx"));   // and their length
    emitter.instruction("mov rax, r8");                                         // release the compressed bytes
    emitter.instruction("call __rt_heap_free_safe");                            // free them
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {P_STATUS}]"));      // reload the decoder status
    emitter.instruction("test r9, r9");                                         // decoded cleanly?
    emitter.instruction("jz __rt_pfc_token_x86");                               // yes: next name
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {P_ID}], {FILTER_ID_BZIP2_DECOMPRESS}")); // bzip2?
    emitter.instruction("je __rt_pfc_notice_bzip2_x86");                        // bzip2's notice
    for (code, symbol) in ZLIB_NOTICES {
        let next = format!("__rt_pfc_notice_not_{}_x86", code.unsigned_abs() + if *code < 0 { 100 } else { 0 });
        emitter.instruction(&format!("cmp r9, {code}"));                        // this zlib code?
        emitter.instruction(&format!("jne {next}"));                            // no: the next code
        emit_diag(emitter, &filter_notice(symbol));
        emitter.instruction("jmp __rt_pfc_token_x86");                          // next name
        emitter.label(&next);
    }
    emit_diag(emitter, &filter_notice("_stream_diag_zlib_data"));
    emitter.instruction("jmp __rt_pfc_token_x86");                              // next name
    emitter.label("__rt_pfc_notice_bzip2_x86");
    emit_diag(emitter, &filter_notice("_stream_diag_bzip2_failed"));
    emitter.instruction("jmp __rt_pfc_token_x86");                              // next name

    // -- growing encoders run through their scratch in steps --
    emitter.label("__rt_pfc_grow_x86");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {P_DATA_LEN}]"));    // input length
    emitter.instruction("cmp r8, 6");                                           // base64?
    emitter.instruction("jne __rt_pfc_grow_qp_x86");                            // no: quoted-printable
    emitter.instruction(&format!("mov r10, {BASE64_CHUNK}"));                   // base64 step size
    emitter.instruction("mov rax, r9");                                         // input length
    emitter.instruction("xor edx, edx");                                        // clear the dividend's high half
    emitter.instruction("mov ecx, 3");                                          // base64 groups of three bytes
    emitter.instruction("div rcx");                                             // whole groups
    emitter.instruction("shl rax, 2");                                          // four output bytes each
    emitter.instruction("jmp __rt_pfc_grow_alloc_x86");                         // allocate the output
    emitter.label("__rt_pfc_grow_qp_x86");
    emitter.instruction(&format!("mov r10, {QPRINT_CHUNK}"));                   // quoted-printable step size
    emitter.instruction("lea rax, [r9 + r9 * 2]");                              // at most three output bytes per input byte
    emitter.label("__rt_pfc_grow_alloc_x86");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_CHUNK}], r10"));      // save the step size
    emitter.instruction(&format!("add rax, {STEP_ROOM}"));                      // room for the last step
    emitter.instruction("call __rt_stream_out_alloc");                          // output block
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_OUT}], rax"));        // save it
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_OUT_LEN}], 0"));      // nothing encoded yet
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_CHUNK_POS}], 0"));    // from the first input byte
    emitter.label("__rt_pfc_grow_step_x86");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {P_CHUNK_POS}]"));   // input position
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {P_DATA_LEN}]"));   // input length
    emitter.instruction("cmp r9, r10");                                         // encoded everything?
    emitter.instruction("jae __rt_pfc_grow_done_x86");                          // yes: keep the output
    emitter.instruction("sub r10, r9");                                         // remaining input
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {P_CHUNK}]"));      // step size
    emitter.instruction("cmp r10, r11");                                        // more than one step left?
    emitter.instruction("cmova r10, r11");                                      // this step's input length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_CHUNK_LEN}], r10"));  // save it
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {P_OUT}]"));        // output block
    emitter.instruction(&format!("add rdi, QWORD PTR [rsp + {P_OUT_LEN}]"));    // the step encodes in place after the output
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {P_DATA}]"));       // input bytes
    emitter.instruction("add rsi, r9");                                         // this step's input
    emitter.instruction("mov rdx, r10");                                        // its length
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("memcpy"));
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_OUT}]"));        // output block
    emitter.instruction(&format!("add rax, QWORD PTR [rsp + {P_OUT_LEN}]"));    // the staged input
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_CHUNK_LEN}]"));  // its length
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {P_ID}]"));         // filter id
    emit_apply_filter_call_x86_64(emitter);
    emitter.instruction(&format!("add QWORD PTR [rsp + {P_OUT_LEN}], rdx"));    // add this step's output
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {P_CHUNK_LEN}]"));   // this step's input length
    emitter.instruction(&format!("add QWORD PTR [rsp + {P_CHUNK_POS}], r9"));   // advance past it
    emitter.instruction("jmp __rt_pfc_grow_step_x86");                          // next step
    emitter.label("__rt_pfc_grow_done_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_DATA}]"));       // the input bytes
    emitter.instruction("call __rt_heap_free_safe");                            // release them
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {P_OUT}]"));         // the encoded bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA}], r9"));        // become the bytes
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {P_OUT_LEN}]"));     // their length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA_LEN}], r9"));    // becomes the length
    emitter.instruction("jmp __rt_pfc_token_x86");                              // next name

    // -- after the first pass: an open-only probe stops here, a read applies the chain --
    emitter.label("__rt_pfc_walked_x86");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {P_PASS}], 0"));         // which pass ended?
    emitter.instruction("jne __rt_pfc_done_x86");                               // the second: return the bytes
    emitter.instruction(&format!("test QWORD PTR [rsp + {P_FLAGS}], {FLAG_OPEN_ONLY}")); // only opening the stream?
    emitter.instruction("jnz __rt_pfc_opened_x86");                             // yes: return what the open returned
    abi::emit_symbol_address(emitter, "r11", "_stream_opened");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {P_DATA}], r11"));       // a descriptor kept open, unread?
    emitter.instruction("jne __rt_pfc_second_pass_x86");                        // no: bytes, with nested chains applied
    emitter.instruction(&format!("test QWORD PTR [rsp + {P_FLAGS}], {FLAG_KEEP_OPEN}")); // the resource of an outer php://filter?
    emitter.instruction("jnz __rt_pfc_opened_x86");                             // yes: it reads after its own warnings
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_DATA}]"));       // the open marker
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_DATA_LEN}]"));   // with its descriptor
    emitter.instruction("call __rt_stream_opened_take");                        // rax/rdx = the bytes, read now that every filter exists
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA}], rax"));       // they become the bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA_LEN}], rdx"));   // and their length
    emitter.instruction("test rax, rax");                                       // was anything open to read?
    emitter.instruction("jz __rt_pfc_take_failed_x86");                         // no: the stream cannot be read

    // -- the chains of nested php://filter resources apply first, innermost first --
    emitter.label("__rt_pfc_nested_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_RES}]"));        // resource path pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_RES_LEN}]"));    // resource path length
    emit_nested_filter_test(emitter, "__rt_pfc_second_pass_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_RES}]"));        // the nested URL pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_RES_LEN}]"));    // the nested URL length
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {P_FN}]"));         // calling function name pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {P_FN_LEN}]"));     // calling function name length
    emitter.instruction(&format!("mov ecx, {}", FLAG_APPLY | FLAG_QUIET));      // apply its chains to these bytes
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {P_DATA}]"));        // the bytes, owned by the call
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {P_DATA_LEN}]"));    // and their length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA}], 0"));         // no longer this frame's to release
    emitter.instruction("call __rt_php_filter_contents");                       // rax/rdx = the bytes through the nested chains
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA}], rax"));       // they become the bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_DATA_LEN}], rdx"));   // and their length
    emitter.instruction("jmp __rt_pfc_second_pass_x86");                        // then this layer's chain

    emitter.label("__rt_pfc_take_failed_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_SCRATCH}]"));    // the name buffer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_SCRATCH}], 0"));      // released once
    emitter.instruction("call __rt_heap_free_safe");                            // release it
    emitter.instruction("jmp __rt_pfc_fail_x86");                               // the stream cannot be read
    emitter.label("__rt_pfc_opened_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_SCRATCH}]"));    // the name buffer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_SCRATCH}], 0"));      // released once
    emitter.instruction("call __rt_heap_free_safe");                            // release it
    emitter.instruction("xor ecx, ecx");                                        // assume no filter
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {P_CREATED}], 0"));      // was any created?
    emitter.instruction("setne cl");                                            // then php cannot cast this stream
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {P_PHAR}]"));        // whether the resource is a phar stream
    abi::emit_store_reg_to_symbol(emitter, "r8", INCLUDE_PHAR_WORD, 0);
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_DATA}]"));       // return what the resource open returned
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_DATA_LEN}]"));   // and its length
    emitter.instruction("jmp __rt_pfc_return_x86");                             // return the probe result
    emitter.label("__rt_pfc_second_pass_x86");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_PASS}], 1"));         // the second pass applies the read chain
    emitter.instruction("jmp __rt_pfc_walk_x86");                               // walk the list again
    emitter.label("__rt_pfc_done_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_SCRATCH}]"));    // the name buffer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_SCRATCH}], 0"));      // released once
    emitter.instruction("call __rt_heap_free_safe");                            // release it
    emitter.instruction("xor ecx, ecx");                                        // not a cast failure
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_DATA}]"));       // return the filtered bytes
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_DATA_LEN}]"));   // and their length
    emitter.instruction("jmp __rt_pfc_return_x86");                             // done

    emitter.label("__rt_pfc_fail_x86");
    emitter.instruction(&format!("test QWORD PTR [rsp + {P_FLAGS}], {FLAG_QUIET}")); // an inner open?
    emitter.instruction("jnz __rt_pfc_fail_quiet_x86");                         // an inner open fails silently
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(P_FN, P_FN_LEN),
        DiagPart::Text("_stream_diag_open_paren"), DiagPart::Slot(P_URL, P_URL_LEN),
        DiagPart::Text("_stream_diag_open_failed"),
    ]);
    emitter.label("__rt_pfc_fail_quiet_x86");
    emitter.instruction("xor ecx, ecx");                                        // not a cast failure
    emitter.instruction("xor eax, eax");                                        // null string pointer = PHP false
    emitter.instruction("xor edx, edx");                                        // zero failure length
    emitter.label("__rt_pfc_return_x86");
    emit_guard_unlink(emitter);
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the filter reader frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the filtered bytes
}

/// Calls `__rt_apply_stream_filter` on x86_64 with `rax`/`rdx`/`rcx` loaded, keeping `r12` and
/// `r13`, which its base64 decoder uses without saving them.
fn emit_apply_filter_call_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push r12");                                            // keep the caller's r12 across the filter
    emitter.instruction("push r13");                                            // keep the caller's r13 across the filter
    emitter.instruction("call __rt_apply_stream_filter");                       // transform the bytes in place, rdx = new length
    emitter.instruction("pop r13");                                             // restore r13
    emitter.instruction("pop r12");                                             // restore r12
}
