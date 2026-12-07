//! Purpose:
//! Emits the `__rt_hebrev` runtime helper for the PHP `hebrev` builtin, and builds the two
//! byte tables it reads.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//! - `crate::codegen_support::runtime::data::fixed`, which emits `_hebrev_class` and
//!   `_hebrev_mirror` from `hebrev_class_table()` and `hebrev_mirror_table()`.
//!
//! Key details:
//! - AArch64 ABI: `x1`/`x2` = string, `x3` = `$max_chars_per_line`; result in `x1`/`x2`.
//!   x86_64 ABI: `rax`/`rdx` = string, `rdi` = the limit; result in `rax`/`rdx`.
//! - It is php-src's `hebrev()` for ISO-8859-8 logical text, where bytes 224 to 250 are the
//!   Hebrew letters. The first pass writes the text right to left into a heap workspace:
//!   a Hebrew run (letters plus the blanks, punctuation and line feeds inside it) is copied
//!   reversed with its brackets and slashes mirrored, and every other run keeps its reading
//!   order, after giving its trailing blanks and punctuation (but not `/` and `-`) back to
//!   the Hebrew text. The second pass emits the workspace line by line from its end,
//!   breaking after `$max_chars_per_line` bytes at a blank when the line holds one, and
//!   turning the blank it breaks at into a line feed.
//! - The result is exactly as long as the input, so it is reserved up front.
//! - Both passes classify bytes through `_hebrev_class`; the masks used are contiguous
//!   bit runs so that AArch64 can test them with a logical immediate.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Class bit: C-locale punctuation (`ispunct`).
const PUNCT: u8 = 1;
/// Class bit: a space or a tab.
const BLANK: u8 = 2;
/// Class bit: a Hebrew letter of ISO-8859-8.
const HEBREW: u8 = 4;
/// Class bit: a line feed.
const LINE_FEED: u8 = 8;
/// Class bit: `/` or `-`, which stay with a non-Hebrew run.
const SLASH_DASH: u8 = 16;
/// Class bit: a line feed or a carriage return.
const LINE_END: u8 = 32;
/// Class bit: a space, a tab, a line feed or a carriage return.
const WHITESPACE: u8 = 64;

/// Bytes that extend a Hebrew run.
const HEBREW_RUN: u8 = PUNCT | BLANK | HEBREW | LINE_FEED;
/// Bytes that end a non-Hebrew run.
const PLAIN_RUN_END: u8 = HEBREW | LINE_FEED;
/// Trailing bytes a non-Hebrew run gives back.
const TRAILING: u8 = PUNCT | BLANK;

/// Returns the per-byte class bits emitted as the `_hebrev_class` data table.
pub fn hebrev_class_table() -> [u8; 256] {
    let mut table = [0u8; 256];
    for (byte, class) in table.iter_mut().enumerate() {
        let byte = byte as u8;
        if byte.is_ascii_punctuation() {
            *class |= PUNCT;
        }
        if byte == b' ' || byte == b'\t' {
            *class |= BLANK | WHITESPACE;
        }
        if (224..=250).contains(&byte) {
            *class |= HEBREW;
        }
        if byte == b'\n' {
            *class |= LINE_FEED;
        }
        if byte == b'/' || byte == b'-' {
            *class |= SLASH_DASH;
        }
        if byte == b'\n' || byte == b'\r' {
            *class |= LINE_END | WHITESPACE;
        }
    }
    table
}

/// Returns the `_hebrev_mirror` data table: every byte maps to itself, except the brackets
/// and slashes php-src swaps inside a Hebrew run.
pub fn hebrev_mirror_table() -> [u8; 256] {
    let mut table = [0u8; 256];
    for (byte, mirrored) in table.iter_mut().enumerate() {
        *mirrored = byte as u8;
    }
    for (from, to) in b"()[]{}<>\\/".iter().zip(b")(][}{></\\") {
        table[*from as usize] = *to;
    }
    table
}

/// Emits `__rt_hebrev` for the active target.
pub fn emit_hebrev(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_hebrev_linux_x86_64(emitter);
        return;
    }
    emit_hebrev_aarch64(emitter);
}

/// Emits the AArch64 `__rt_hebrev` helper.
///
/// Held across calls: `x19`/`x20` = string, `x21` = limit, `x22` = workspace, `x23` = result,
/// `x26` = result cursor. First pass: `x24` = workspace write index, `x25`/`x26` = run start
/// and end, `x27` = whether the run is Hebrew, `x11` = last index. Second pass: `x24`/`x25` =
/// line begin and end, `x27` = bytes stepped, `x12` = the line's own begin. `x28` = class
/// table throughout.
fn emit_hebrev_aarch64(e: &mut Emitter) {
    let p = "__rt_hebrev";
    e.blank();
    e.comment("--- runtime: hebrev ---");
    e.label_global(p);
    e.instruction(&format!("cbz x2, {p}_empty"));                               // an empty string is returned as it is
    e.instruction("sub sp, sp, #96");                                           // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #80]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #80");                                          // establish the helper frame pointer
    e.instruction("stp x19, x20, [sp]");                                        // preserve the string registers
    e.instruction("stp x21, x22, [sp, #16]");                                   // preserve the limit and workspace registers
    e.instruction("stp x23, x24, [sp, #32]");                                   // preserve the result and index registers
    e.instruction("stp x25, x26, [sp, #48]");                                   // preserve the run bound registers
    e.instruction("stp x27, x28, [sp, #64]");                                   // preserve the flag and table registers
    e.instruction("mov x19, x1");                                               // string pointer
    e.instruction("mov x20, x2");                                               // string length
    e.instruction("mov x21, x3");                                               // line limit
    e.instruction("mov x0, x20");                                               // the workspace is as long as the string
    e.instruction("bl __rt_heap_alloc");                                        // allocate it
    e.instruction("mov x22, x0");                                               // workspace pointer
    e.instruction("mov x0, x20");                                               // so is the result
    e.instruction("bl __rt_concat_reserve");                                    // reserve it
    e.instruction("mov x23, x0");                                               // result pointer
    abi::emit_symbol_address(e, "x28", "_hebrev_class");

    // -- first pass: write the runs right to left --
    e.instruction("sub x24, x20, #1");                                          // the workspace fills from its last byte
    e.instruction("sub x11, x20, #1");                                          // last string index
    e.instruction("mov x25, #0");                                               // run start
    e.instruction("mov x26, #0");                                               // run end
    e.instruction("ldrb w9, [x19]");                                            // first string byte
    e.instruction("ldrb w9, [x28, x9]");                                        // its class
    e.instruction("ubfx x27, x9, #2, #1");                                      // the first run is Hebrew when it opens with a letter
    e.label(&format!("{p}_run"));
    e.instruction(&format!("cbz x27, {p}_plain"));                              // which kind of run is this?
    e.label(&format!("{p}_hebrew_grow"));
    e.instruction("cmp x26, x11");                                              // does the string continue?
    e.instruction(&format!("b.ge {p}_hebrew_copy"));                            // no: the run ends at the string end
    e.instruction("add x9, x26, #1");                                           // index of the next byte
    e.instruction("ldrb w9, [x19, x9]");                                        // load it
    e.instruction("ldrb w9, [x28, x9]");                                        // its class
    e.instruction(&format!("tst w9, #{HEBREW_RUN}"));                           // does it stay inside Hebrew text?
    e.instruction(&format!("b.eq {p}_hebrew_copy"));                            // no: the run ends before it
    e.instruction("add x26, x26, #1");                                          // the run takes the byte
    e.instruction(&format!("b {p}_hebrew_grow"));                               // look at the next one
    e.label(&format!("{p}_hebrew_copy"));
    abi::emit_symbol_address(e, "x15", "_hebrev_mirror");
    e.instruction("mov x12, x25");                                              // copy from the run start
    e.label(&format!("{p}_hebrew_copy_loop"));
    e.instruction("cmp x12, x26");                                              // was the whole run copied?
    e.instruction(&format!("b.gt {p}_hebrew_done"));                            // yes
    e.instruction("ldrb w9, [x19, x12]");                                       // load a run byte
    e.instruction("ldrb w9, [x15, x9]");                                        // mirror brackets and slashes
    e.instruction("strb w9, [x22, x24]");                                       // write it right to left
    e.instruction("sub x24, x24, #1");                                          // the workspace index moves left
    e.instruction("add x12, x12, #1");                                          // the run index moves right
    e.instruction(&format!("b {p}_hebrew_copy_loop"));                          // keep copying
    e.label(&format!("{p}_hebrew_done"));
    e.instruction("mov x27, #0");                                               // a non-Hebrew run follows
    e.instruction(&format!("b {p}_run_next"));                                  // step to it
    e.label(&format!("{p}_plain"));
    e.instruction("cmp x26, x11");                                              // does the string continue?
    e.instruction(&format!("b.ge {p}_plain_trim"));                             // no: the run ends at the string end
    e.instruction("add x9, x26, #1");                                           // index of the next byte
    e.instruction("ldrb w9, [x19, x9]");                                        // load it
    e.instruction("ldrb w9, [x28, x9]");                                        // its class
    e.instruction(&format!("tst w9, #{PLAIN_RUN_END}"));                        // a Hebrew letter or a line feed?
    e.instruction(&format!("b.ne {p}_plain_trim"));                             // the run ends before it
    e.instruction("add x26, x26, #1");                                          // the run takes the byte
    e.instruction(&format!("b {p}_plain"));                                     // look at the next one
    e.label(&format!("{p}_plain_trim"));
    e.instruction("cmp x26, x25");                                              // is more than one byte left in the run?
    e.instruction(&format!("b.le {p}_plain_copy"));                             // no: keep it
    e.instruction("ldrb w9, [x19, x26]");                                       // last byte of the run
    e.instruction("ldrb w9, [x28, x9]");                                        // its class
    e.instruction(&format!("tst w9, #{TRAILING}"));                             // a blank or punctuation?
    e.instruction(&format!("b.eq {p}_plain_copy"));                             // no: the run ends here
    e.instruction(&format!("tst w9, #{SLASH_DASH}"));                           // a slash or a dash?
    e.instruction(&format!("b.ne {p}_plain_copy"));                             // those stay with the run
    e.instruction("sub x26, x26, #1");                                          // give the byte back to the Hebrew text
    e.instruction(&format!("b {p}_plain_trim"));                                // test the one before it
    e.label(&format!("{p}_plain_copy"));
    e.instruction("mov x12, x26");                                              // copy from the run end
    e.label(&format!("{p}_plain_copy_loop"));
    e.instruction("cmp x12, x25");                                              // was the whole run copied?
    e.instruction(&format!("b.lt {p}_plain_done"));                             // yes
    e.instruction("ldrb w9, [x19, x12]");                                       // load a run byte
    e.instruction("strb w9, [x22, x24]");                                       // writing right to left keeps its reading order
    e.instruction("sub x24, x24, #1");                                          // the workspace index moves left
    e.instruction("sub x12, x12, #1");                                          // so does the run index
    e.instruction(&format!("b {p}_plain_copy_loop"));                           // keep copying
    e.label(&format!("{p}_plain_done"));
    e.instruction("mov x27, #1");                                               // a Hebrew run follows
    e.label(&format!("{p}_run_next"));
    e.instruction("add x25, x26, #1");                                          // the next run starts after this one
    e.instruction("cmp x26, x11");                                              // was the last byte consumed?
    e.instruction(&format!("b.lt {p}_run"));                                    // no: process the next run

    // -- second pass: emit the lines from the end of the workspace --
    e.instruction("sub x24, x20, #1");                                          // line begin
    e.instruction("mov x25, x24");                                              // line end
    e.instruction("mov x26, x23");                                              // result cursor
    e.label(&format!("{p}_line"));
    e.instruction("mov x27, #0");                                               // bytes stepped over for this line
    e.label(&format!("{p}_step"));
    e.instruction(&format!("cbz x21, {p}_step_allowed"));                       // no limit: step to the line start
    e.instruction("cmp x21, #0");                                               // a negative limit never steps
    e.instruction(&format!("b.lt {p}_step_done"));                              // leave the line one byte long
    e.instruction("cmp x27, x21");                                              // was the limit reached?
    e.instruction(&format!("b.ge {p}_step_done"));                              // the line is full
    e.label(&format!("{p}_step_allowed"));
    e.instruction("cmp x24, #0");                                               // is the workspace start reached?
    e.instruction(&format!("b.le {p}_step_done"));                              // nothing is left to step over
    e.instruction("add x27, x27, #1");                                          // count the byte
    e.instruction("sub x24, x24, #1");                                          // step over it
    e.instruction("ldrb w9, [x22, x24]");                                       // the byte now at the line begin
    e.instruction("ldrb w9, [x28, x9]");                                        // its class
    e.instruction(&format!("tst w9, #{LINE_END}"));                             // does a line end here?
    e.instruction(&format!("b.eq {p}_step"));                                   // no: keep stepping
    e.label(&format!("{p}_line_ends"));
    e.instruction("cmp x24, #0");                                               // is the workspace start reached?
    e.instruction(&format!("b.le {p}_step_done"));                              // no further line end
    e.instruction("sub x10, x24, #1");                                          // index of the byte before
    e.instruction("ldrb w9, [x22, x10]");                                       // load it
    e.instruction("ldrb w9, [x28, x9]");                                        // its class
    e.instruction(&format!("tst w9, #{LINE_END}"));                             // another line end?
    e.instruction(&format!("b.eq {p}_step_done"));                              // no: the line begins here
    e.instruction("sub x24, x24, #1");                                          // take the line end too
    e.instruction("add x27, x27, #1");                                          // and count it
    e.instruction(&format!("b {p}_line_ends"));                                 // look further back
    e.label(&format!("{p}_step_done"));
    e.instruction("cmp x21, #0");                                               // a negative limit never wraps
    e.instruction(&format!("b.lt {p}_placed"));                                 // keep the line begin
    e.instruction("cmp x27, x21");                                              // did the line fill exactly?
    e.instruction(&format!("b.ne {p}_placed"));                                 // no: it ended at a line end or the start
    e.instruction("mov x13, x27");                                              // bytes left to look at
    e.instruction("mov x14, x24");                                              // candidate line begin
    e.label(&format!("{p}_word"));
    e.instruction("cmp x13, #0");                                               // was the whole line searched?
    e.instruction(&format!("b.le {p}_word_done"));                              // no blank in it
    e.instruction("ldrb w9, [x22, x14]");                                       // byte at the candidate
    e.instruction("ldrb w9, [x28, x9]");                                        // its class
    e.instruction(&format!("tst w9, #{WHITESPACE}"));                           // can the line break here?
    e.instruction(&format!("b.ne {p}_word_done"));                              // yes
    e.instruction("add x14, x14, #1");                                          // move the candidate right
    e.instruction("sub x13, x13, #1");                                          // one byte fewer to look at
    e.instruction(&format!("b {p}_word"));                                      // keep searching
    e.label(&format!("{p}_word_done"));
    e.instruction("cmp x13, #0");                                               // was a break point found?
    e.instruction(&format!("b.le {p}_placed"));                                 // no: break inside the word
    e.instruction("mov x24, x14");                                              // break at the blank instead
    e.label(&format!("{p}_placed"));
    e.instruction("mov x12, x24");                                              // remember where this line begins
    e.instruction("ldrb w9, [x22, x24]");                                       // byte at the line begin
    e.instruction("ldrb w10, [x28, x9]");                                       // its class
    e.instruction(&format!("tst w10, #{BLANK}"));                               // does the line break at a blank?
    e.instruction(&format!("b.eq {p}_skip"));                                   // no
    e.instruction("mov w9, #10");                                               // the blank becomes
    e.instruction("strb w9, [x22, x24]");                                       // a line feed
    e.label(&format!("{p}_skip"));
    e.instruction("cmp x24, x25");                                              // is the line exhausted?
    e.instruction(&format!("b.gt {p}_emit"));                                   // nothing left to skip
    e.instruction("ldrb w9, [x22, x24]");                                       // leading byte
    e.instruction("ldrb w9, [x28, x9]");                                        // its class
    e.instruction(&format!("tst w9, #{LINE_END}"));                             // a leading line end?
    e.instruction(&format!("b.eq {p}_emit"));                                   // no: the text starts here
    e.instruction("add x24, x24, #1");                                          // it is written after the text
    e.instruction(&format!("b {p}_skip"));                                      // test the next byte
    e.label(&format!("{p}_emit"));
    e.instruction("mov x13, x24");                                              // emit from the first text byte
    e.label(&format!("{p}_emit_loop"));
    e.instruction("cmp x13, x25");                                              // was the line emitted?
    e.instruction(&format!("b.gt {p}_tail"));                                   // yes
    e.instruction("ldrb w9, [x22, x13]");                                       // load a line byte
    e.instruction("strb w9, [x26], #1");                                        // append it to the result
    e.instruction("add x13, x13, #1");                                          // next byte
    e.instruction(&format!("b {p}_emit_loop"));                                 // keep emitting
    e.label(&format!("{p}_tail"));
    e.instruction("mov x13, x12");                                              // then the line ends that opened it
    e.label(&format!("{p}_tail_loop"));
    e.instruction("cmp x13, x25");                                              // is the line exhausted?
    e.instruction(&format!("b.gt {p}_line_done"));                              // yes
    e.instruction("ldrb w9, [x22, x13]");                                       // load the byte
    e.instruction("ldrb w10, [x28, x9]");                                       // its class
    e.instruction(&format!("tst w10, #{LINE_END}"));                            // still a line end?
    e.instruction(&format!("b.eq {p}_line_done"));                              // no: the text was emitted already
    e.instruction("strb w9, [x26], #1");                                        // append the line end
    e.instruction("add x13, x13, #1");                                          // next byte
    e.instruction(&format!("b {p}_tail_loop"));                                 // keep appending
    e.label(&format!("{p}_line_done"));
    e.instruction("mov x24, x12");                                              // back to where the line began
    e.instruction(&format!("cbz x24, {p}_finish"));                             // the workspace start ends the walk
    e.instruction("sub x24, x24, #1");                                          // the previous line ends just before it
    e.instruction("mov x25, x24");                                              // and that is its end
    e.instruction(&format!("b {p}_line"));                                      // emit it

    e.label(&format!("{p}_finish"));
    e.instruction("mov x0, x22");                                               // the workspace
    e.instruction("bl __rt_heap_free");                                         // is released
    e.instruction("mov x1, x23");                                               // result pointer
    e.instruction("sub x2, x26, x23");                                          // result length
    e.instruction("bl __rt_concat_publish");                                    // publish the result
    e.instruction("ldp x19, x20, [sp]");                                        // restore the string registers
    e.instruction("ldp x21, x22, [sp, #16]");                                   // restore the limit and workspace registers
    e.instruction("ldp x23, x24, [sp, #32]");                                   // restore the result and index registers
    e.instruction("ldp x25, x26, [sp, #48]");                                   // restore the run bound registers
    e.instruction("ldp x27, x28, [sp, #64]");                                   // restore the flag and table registers
    e.instruction("ldp x29, x30, [sp, #80]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #96");                                           // release the frame
    e.label(&format!("{p}_empty"));
    e.instruction("ret");                                                       // return to the caller
}

/// Emits the x86_64 SysV `__rt_hebrev` helper.
///
/// Held across calls: `r12` = string pointer (then the result cursor), `r13` = workspace,
/// `r14` = string length, `r15` = limit, `rbx` = result. Neither pass calls anything, so the
/// rest lives in caller-saved registers: `r8` = class table; first pass `rsi` = workspace
/// write index, `rdi`/`rcx` = run start and end, `r11` = whether the run is Hebrew, `r10` =
/// last index, `r9` = mirror table; second pass `rsi`/`rdi` = line begin and end, `r9` =
/// result cursor, `r11` = bytes stepped, `r10` = the line's own begin.
fn emit_hebrev_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_hebrev";
    let x = "_linux_x86_64";
    e.blank();
    e.comment("--- runtime: hebrev ---");
    e.label_global(p);
    e.instruction("test rdx, rdx");                                             // an empty string is returned as it is
    e.instruction(&format!("jz {p}_empty{x}"));                                 // nothing to reorder
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("push rbx");                                                  // preserve the result register
    e.instruction("push r12");                                                  // preserve the string pointer register
    e.instruction("push r13");                                                  // preserve the workspace register
    e.instruction("push r14");                                                  // preserve the string length register
    e.instruction("push r15");                                                  // preserve the limit register
    e.instruction("sub rsp, 8");                                                // keep the stack aligned for the calls
    e.instruction("mov r12, rax");                                              // string pointer
    e.instruction("mov r14, rdx");                                              // string length
    e.instruction("mov r15, rdi");                                              // line limit
    e.instruction("mov rax, r14");                                              // the workspace is as long as the string
    e.instruction("call __rt_heap_alloc");                                      // allocate it
    e.instruction("mov r13, rax");                                              // workspace pointer
    e.instruction("mov rax, r14");                                              // so is the result
    e.instruction("call __rt_concat_reserve");                                  // reserve it
    e.instruction("mov rbx, rax");                                              // result pointer
    abi::emit_symbol_address(e, "r8", "_hebrev_class");
    abi::emit_symbol_address(e, "r9", "_hebrev_mirror");

    // -- first pass: write the runs right to left --
    e.instruction("lea rsi, [r14 - 1]");                                        // the workspace fills from its last byte
    e.instruction("lea r10, [r14 - 1]");                                        // last string index
    e.instruction("xor edi, edi");                                              // run start
    e.instruction("xor ecx, ecx");                                              // run end
    e.instruction("movzx eax, BYTE PTR [r12]");                                 // first string byte
    e.instruction("movzx eax, BYTE PTR [r8 + rax]");                            // its class
    e.instruction("shr eax, 2");                                                // bring the Hebrew letter bit down
    e.instruction("and eax, 1");                                                // the first run is Hebrew when it opens with a letter
    e.instruction("mov r11d, eax");                                             // keep the run kind
    e.label(&format!("{p}_run{x}"));
    e.instruction("test r11, r11");                                             // which kind of run is this?
    e.instruction(&format!("jz {p}_plain{x}"));                                 // a non-Hebrew one
    e.label(&format!("{p}_hebrew_grow{x}"));
    e.instruction("cmp rcx, r10");                                              // does the string continue?
    e.instruction(&format!("jge {p}_hebrew_copy{x}"));                          // no: the run ends at the string end
    e.instruction("movzx eax, BYTE PTR [r12 + rcx + 1]");                       // the next byte
    e.instruction("movzx eax, BYTE PTR [r8 + rax]");                            // its class
    e.instruction(&format!("test eax, {HEBREW_RUN}"));                          // does it stay inside Hebrew text?
    e.instruction(&format!("jz {p}_hebrew_copy{x}"));                           // no: the run ends before it
    e.instruction("add rcx, 1");                                                // the run takes the byte
    e.instruction(&format!("jmp {p}_hebrew_grow{x}"));                          // look at the next one
    e.label(&format!("{p}_hebrew_copy{x}"));
    e.instruction("mov rdx, rdi");                                              // copy from the run start
    e.label(&format!("{p}_hebrew_copy_loop{x}"));
    e.instruction("cmp rdx, rcx");                                              // was the whole run copied?
    e.instruction(&format!("jg {p}_hebrew_done{x}"));                           // yes
    e.instruction("movzx eax, BYTE PTR [r12 + rdx]");                           // load a run byte
    e.instruction("movzx eax, BYTE PTR [r9 + rax]");                            // mirror brackets and slashes
    e.instruction("mov BYTE PTR [r13 + rsi], al");                              // write it right to left
    e.instruction("sub rsi, 1");                                                // the workspace index moves left
    e.instruction("add rdx, 1");                                                // the run index moves right
    e.instruction(&format!("jmp {p}_hebrew_copy_loop{x}"));                     // keep copying
    e.label(&format!("{p}_hebrew_done{x}"));
    e.instruction("xor r11d, r11d");                                            // a non-Hebrew run follows
    e.instruction(&format!("jmp {p}_run_next{x}"));                             // step to it
    e.label(&format!("{p}_plain{x}"));
    e.instruction("cmp rcx, r10");                                              // does the string continue?
    e.instruction(&format!("jge {p}_plain_trim{x}"));                           // no: the run ends at the string end
    e.instruction("movzx eax, BYTE PTR [r12 + rcx + 1]");                       // the next byte
    e.instruction("movzx eax, BYTE PTR [r8 + rax]");                            // its class
    e.instruction(&format!("test eax, {PLAIN_RUN_END}"));                       // a Hebrew letter or a line feed?
    e.instruction(&format!("jnz {p}_plain_trim{x}"));                           // the run ends before it
    e.instruction("add rcx, 1");                                                // the run takes the byte
    e.instruction(&format!("jmp {p}_plain{x}"));                                // look at the next one
    e.label(&format!("{p}_plain_trim{x}"));
    e.instruction("cmp rcx, rdi");                                              // is more than one byte left in the run?
    e.instruction(&format!("jle {p}_plain_copy{x}"));                           // no: keep it
    e.instruction("movzx eax, BYTE PTR [r12 + rcx]");                           // last byte of the run
    e.instruction("movzx eax, BYTE PTR [r8 + rax]");                            // its class
    e.instruction(&format!("test eax, {TRAILING}"));                            // a blank or punctuation?
    e.instruction(&format!("jz {p}_plain_copy{x}"));                            // no: the run ends here
    e.instruction(&format!("test eax, {SLASH_DASH}"));                          // a slash or a dash?
    e.instruction(&format!("jnz {p}_plain_copy{x}"));                           // those stay with the run
    e.instruction("sub rcx, 1");                                                // give the byte back to the Hebrew text
    e.instruction(&format!("jmp {p}_plain_trim{x}"));                           // test the one before it
    e.label(&format!("{p}_plain_copy{x}"));
    e.instruction("mov rdx, rcx");                                              // copy from the run end
    e.label(&format!("{p}_plain_copy_loop{x}"));
    e.instruction("cmp rdx, rdi");                                              // was the whole run copied?
    e.instruction(&format!("jl {p}_plain_done{x}"));                            // yes
    e.instruction("movzx eax, BYTE PTR [r12 + rdx]");                           // load a run byte
    e.instruction("mov BYTE PTR [r13 + rsi], al");                              // writing right to left keeps its reading order
    e.instruction("sub rsi, 1");                                                // the workspace index moves left
    e.instruction("sub rdx, 1");                                                // so does the run index
    e.instruction(&format!("jmp {p}_plain_copy_loop{x}"));                      // keep copying
    e.label(&format!("{p}_plain_done{x}"));
    e.instruction("mov r11d, 1");                                               // a Hebrew run follows
    e.label(&format!("{p}_run_next{x}"));
    e.instruction("lea rdi, [rcx + 1]");                                        // the next run starts after this one
    e.instruction("cmp rcx, r10");                                              // was the last byte consumed?
    e.instruction(&format!("jl {p}_run{x}"));                                   // no: process the next run

    // -- second pass: emit the lines from the end of the workspace --
    e.instruction("lea rsi, [r14 - 1]");                                        // line begin
    e.instruction("mov rdi, rsi");                                              // line end
    e.instruction("mov r9, rbx");                                               // result cursor
    e.label(&format!("{p}_line{x}"));
    e.instruction("xor r11d, r11d");                                            // bytes stepped over for this line
    e.label(&format!("{p}_step{x}"));
    e.instruction("test r15, r15");                                             // is there a limit?
    e.instruction(&format!("jz {p}_step_allowed{x}"));                          // no: step to the line start
    e.instruction(&format!("js {p}_step_done{x}"));                             // a negative limit never steps
    e.instruction("cmp r11, r15");                                              // was the limit reached?
    e.instruction(&format!("jge {p}_step_done{x}"));                            // the line is full
    e.label(&format!("{p}_step_allowed{x}"));
    e.instruction("test rsi, rsi");                                             // is the workspace start reached?
    e.instruction(&format!("jle {p}_step_done{x}"));                            // nothing is left to step over
    e.instruction("add r11, 1");                                                // count the byte
    e.instruction("sub rsi, 1");                                                // step over it
    e.instruction("movzx eax, BYTE PTR [r13 + rsi]");                           // the byte now at the line begin
    e.instruction("movzx eax, BYTE PTR [r8 + rax]");                            // its class
    e.instruction(&format!("test eax, {LINE_END}"));                            // does a line end here?
    e.instruction(&format!("jz {p}_step{x}"));                                  // no: keep stepping
    e.label(&format!("{p}_line_ends{x}"));
    e.instruction("test rsi, rsi");                                             // is the workspace start reached?
    e.instruction(&format!("jle {p}_step_done{x}"));                            // no further line end
    e.instruction("movzx eax, BYTE PTR [r13 + rsi - 1]");                       // the byte before
    e.instruction("movzx eax, BYTE PTR [r8 + rax]");                            // its class
    e.instruction(&format!("test eax, {LINE_END}"));                            // another line end?
    e.instruction(&format!("jz {p}_step_done{x}"));                             // no: the line begins here
    e.instruction("sub rsi, 1");                                                // take the line end too
    e.instruction("add r11, 1");                                                // and count it
    e.instruction(&format!("jmp {p}_line_ends{x}"));                            // look further back
    e.label(&format!("{p}_step_done{x}"));
    e.instruction("test r15, r15");                                             // a negative limit never wraps
    e.instruction(&format!("js {p}_placed{x}"));                                // keep the line begin
    e.instruction("cmp r11, r15");                                              // did the line fill exactly?
    e.instruction(&format!("jne {p}_placed{x}"));                               // no: it ended at a line end or the start
    e.instruction("mov rdx, r11");                                              // bytes left to look at
    e.instruction("mov rcx, rsi");                                              // candidate line begin
    e.label(&format!("{p}_word{x}"));
    e.instruction("test rdx, rdx");                                             // was the whole line searched?
    e.instruction(&format!("jle {p}_word_done{x}"));                            // no blank in it
    e.instruction("movzx eax, BYTE PTR [r13 + rcx]");                           // byte at the candidate
    e.instruction("movzx eax, BYTE PTR [r8 + rax]");                            // its class
    e.instruction(&format!("test eax, {WHITESPACE}"));                          // can the line break here?
    e.instruction(&format!("jnz {p}_word_done{x}"));                            // yes
    e.instruction("add rcx, 1");                                                // move the candidate right
    e.instruction("sub rdx, 1");                                                // one byte fewer to look at
    e.instruction(&format!("jmp {p}_word{x}"));                                 // keep searching
    e.label(&format!("{p}_word_done{x}"));
    e.instruction("test rdx, rdx");                                             // was a break point found?
    e.instruction(&format!("jle {p}_placed{x}"));                               // no: break inside the word
    e.instruction("mov rsi, rcx");                                              // break at the blank instead
    e.label(&format!("{p}_placed{x}"));
    e.instruction("mov r10, rsi");                                              // remember where this line begins
    e.instruction("movzx eax, BYTE PTR [r13 + rsi]");                           // byte at the line begin
    e.instruction("movzx eax, BYTE PTR [r8 + rax]");                            // its class
    e.instruction(&format!("test eax, {BLANK}"));                               // does the line break at a blank?
    e.instruction(&format!("jz {p}_skip{x}"));                                  // no
    e.instruction("mov BYTE PTR [r13 + rsi], 10");                              // the blank becomes a line feed
    e.label(&format!("{p}_skip{x}"));
    e.instruction("cmp rsi, rdi");                                              // is the line exhausted?
    e.instruction(&format!("jg {p}_emit{x}"));                                  // nothing left to skip
    e.instruction("movzx eax, BYTE PTR [r13 + rsi]");                           // leading byte
    e.instruction("movzx eax, BYTE PTR [r8 + rax]");                            // its class
    e.instruction(&format!("test eax, {LINE_END}"));                            // a leading line end?
    e.instruction(&format!("jz {p}_emit{x}"));                                  // no: the text starts here
    e.instruction("add rsi, 1");                                                // it is written after the text
    e.instruction(&format!("jmp {p}_skip{x}"));                                 // test the next byte
    e.label(&format!("{p}_emit{x}"));
    e.instruction("mov rcx, rsi");                                              // emit from the first text byte
    e.label(&format!("{p}_emit_loop{x}"));
    e.instruction("cmp rcx, rdi");                                              // was the line emitted?
    e.instruction(&format!("jg {p}_tail{x}"));                                  // yes
    e.instruction("movzx eax, BYTE PTR [r13 + rcx]");                           // load a line byte
    e.instruction("mov BYTE PTR [r9], al");                                     // append it to the result
    e.instruction("add r9, 1");                                                 // advance the result cursor
    e.instruction("add rcx, 1");                                                // next byte
    e.instruction(&format!("jmp {p}_emit_loop{x}"));                            // keep emitting
    e.label(&format!("{p}_tail{x}"));
    e.instruction("mov rcx, r10");                                              // then the line ends that opened it
    e.label(&format!("{p}_tail_loop{x}"));
    e.instruction("cmp rcx, rdi");                                              // is the line exhausted?
    e.instruction(&format!("jg {p}_line_done{x}"));                             // yes
    e.instruction("movzx eax, BYTE PTR [r13 + rcx]");                           // load the byte
    e.instruction("movzx edx, BYTE PTR [r8 + rax]");                            // its class
    e.instruction(&format!("test edx, {LINE_END}"));                            // still a line end?
    e.instruction(&format!("jz {p}_line_done{x}"));                             // no: the text was emitted already
    e.instruction("mov BYTE PTR [r9], al");                                     // append the line end
    e.instruction("add r9, 1");                                                 // advance the result cursor
    e.instruction("add rcx, 1");                                                // next byte
    e.instruction(&format!("jmp {p}_tail_loop{x}"));                            // keep appending
    e.label(&format!("{p}_line_done{x}"));
    e.instruction("mov rsi, r10");                                              // back to where the line began
    e.instruction("test rsi, rsi");                                             // was that the workspace start?
    e.instruction(&format!("jz {p}_finish{x}"));                                // it ends the walk
    e.instruction("sub rsi, 1");                                                // the previous line ends just before it
    e.instruction("mov rdi, rsi");                                              // and that is its end
    e.instruction(&format!("jmp {p}_line{x}"));                                 // emit it

    e.label(&format!("{p}_finish{x}"));
    e.instruction("mov r12, r9");                                               // keep the result cursor across the release
    e.instruction("mov rax, r13");                                              // the workspace
    e.instruction("call __rt_heap_free");                                       // is released
    e.instruction("mov rax, rbx");                                              // result pointer
    e.instruction("mov rdx, r12");                                              // result end
    e.instruction("sub rdx, rbx");                                              // result length
    e.instruction("call __rt_concat_publish");                                  // publish the result
    e.instruction("add rsp, 8");                                                // release the alignment slot
    e.instruction("pop r15");                                                   // restore the limit register
    e.instruction("pop r14");                                                   // restore the string length register
    e.instruction("pop r13");                                                   // restore the workspace register
    e.instruction("pop r12");                                                   // restore the string pointer register
    e.instruction("pop rbx");                                                   // restore the result register
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.label(&format!("{p}_empty{x}"));
    e.instruction("ret");                                                       // return to the caller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies the class bits of representative bytes and the mirrored pairs.
    #[test]
    fn hebrev_tables_classify_and_mirror() {
        let class = hebrev_class_table();
        assert_eq!(class[224], HEBREW);
        assert_eq!(class[250], HEBREW);
        assert_eq!(class[251], 0);
        assert_eq!(class[b' ' as usize], BLANK | WHITESPACE);
        assert_eq!(class[b'\n' as usize], LINE_FEED | LINE_END | WHITESPACE);
        assert_eq!(class[b'\r' as usize], LINE_END | WHITESPACE);
        assert_eq!(class[b'/' as usize], PUNCT | SLASH_DASH);
        assert_eq!(class[b'a' as usize], 0);
        let mirror = hebrev_mirror_table();
        assert_eq!(mirror[b'(' as usize], b')');
        assert_eq!(mirror[b'/' as usize], b'\\');
        assert_eq!(mirror[b'x' as usize], b'x');
    }

    /// Verifies both targets read both tables and release the workspace.
    #[test]
    fn hebrev_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_hebrev(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("_hebrev_class"), "{name}");
            assert!(assembly.contains("_hebrev_mirror"), "{name}");
            assert!(assembly.contains("__rt_heap_free"), "{name}");
            assert!(assembly.contains("__rt_concat_publish"), "{name}");
        }
    }
}
