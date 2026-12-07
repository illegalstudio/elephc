//! Purpose:
//! Emits the `__rt_htmlspecialchars_decode` runtime helper for the PHP
//! `htmlspecialchars_decode` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - AArch64 ABI: `x1`/`x2` = source, `x3` = `$flags`; x86_64 ABI: `rax`/`rdx` = source,
//!   `rdi` = `$flags`. The decoded string leaves in the string result pair. It is never
//!   longer than the source, so the source length is reserved.
//! - An entity is `&`, a body, `;`, with at least four bytes of input left at the `&`.
//!   Named bodies are `amp`, `lt`, `gt`, `quot`, and `apos` for every doctype except
//!   HTML 4.01 (`$flags & 48` non-zero). Numeric bodies are `#` plus decimal digits or
//!   `#x`/`#X` plus hex digits (after an optional `0x`, which php-src's `strtol` accepts),
//!   and only when they name one of the five special characters; more than six digits
//!   after the leading zeros can never do that.
//! - The search for the closing `;` stops at the next `&`: no entity body contains one, and
//!   the stop keeps a run of bare ampersands linear.
//! - `&quot;` forms need `ENT_COMPAT` (bit 2) and apostrophe forms `ENT_HTML_QUOTE_SINGLE`
//!   (bit 1); a recognized entity the flags exclude is copied literally, as is anything
//!   unrecognized.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_htmlspecialchars_decode` for the active target.
pub fn emit_htmlspecialchars_decode(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_htmlspecialchars_decode_linux_x86_64(emitter);
        return;
    }
    emit_htmlspecialchars_decode_aarch64(emitter);
}

/// The named entities as `(body bytes, code point)`; `apos` is doctype-gated by the caller.
const NAMED: [(&[u8], u8); 4] = [(b"amp", 38), (b"lt", 60), (b"gt", 62), (b"quot", 34)];

/// Emits the AArch64 `__rt_htmlspecialchars_decode` helper.
///
/// Registers: `x1` = source cursor, `x11` = source end, `x9`/`x10` = destination cursor and
/// start, `x3` = flags, `x12` = address of the closing `;`, `x13` = body cursor, `x14` =
/// body length or significant digit count, `w5` = decoded code point, `w6` = numeric value,
/// `w7` = radix, `w15`/`w16` = byte scratch.
fn emit_htmlspecialchars_decode_aarch64(e: &mut Emitter) {
    let p = "__rt_hsd";
    e.blank();
    e.comment("--- runtime: htmlspecialchars_decode ---");
    e.label_global("__rt_htmlspecialchars_decode");

    // -- reserve one result byte per source byte --
    e.instruction("sub sp, sp, #48");                                           // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #32]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #32");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the source across the reservation
    e.instruction("str x3, [sp, #16]");                                         // save the flags across the reservation
    e.instruction("mov x0, x2");                                                // the result is never longer than the source
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("mov x9, x0");                                                // destination cursor
    e.instruction("mov x10, x0");                                               // result start
    e.instruction("ldp x1, x2, [sp]");                                          // reload the source
    e.instruction("ldr x3, [sp, #16]");                                         // reload the flags
    e.instruction("add x11, x1, x2");                                           // source end

    e.label(&format!("{p}_loop"));
    e.instruction("cmp x1, x11");                                               // was every source byte consumed?
    e.instruction(&format!("b.hs {p}_done"));                                   // publish the result
    e.instruction("ldrb w15, [x1]");                                            // load the current byte
    e.instruction("cmp w15, #38");                                              // is it an ampersand?
    e.instruction(&format!("b.ne {p}_copy"));                                   // ordinary bytes are copied
    e.instruction("add x12, x1, #3");                                           // an entity needs four bytes of input
    e.instruction("cmp x12, x11");                                              // are they available?
    e.instruction(&format!("b.hs {p}_copy"));                                   // no: the ampersand is literal

    // -- find the closing semicolon --
    e.instruction("add x12, x1, #1");                                           // start after the ampersand
    e.label(&format!("{p}_semi"));
    e.instruction("cmp x12, x11");                                              // did the search reach the end?
    e.instruction(&format!("b.hs {p}_copy"));                                   // no semicolon: the ampersand is literal
    e.instruction("ldrb w16, [x12]");                                           // load the candidate byte
    e.instruction("cmp w16, #59");                                              // is it the semicolon?
    e.instruction(&format!("b.eq {p}_body"));                                   // the body is delimited
    e.instruction("cmp w16, #38");                                              // does another ampersand come first?
    e.instruction(&format!("b.eq {p}_copy"));                                   // then this one is literal, and the search stays linear
    e.instruction("add x12, x12, #1");                                          // keep searching
    e.instruction(&format!("b {p}_semi"));                                      // inspect the next byte
    e.label(&format!("{p}_body"));
    e.instruction("add x13, x1, #1");                                           // body start
    e.instruction("sub x14, x12, x13");                                         // body length
    e.instruction(&format!("cbz x14, {p}_copy"));                               // an empty body is no entity
    e.instruction("ldrb w16, [x13]");                                           // first body byte
    e.instruction("cmp w16, #35");                                              // does a hash open a numeric entity?
    e.instruction(&format!("b.eq {p}_numeric"));                                // decode the number

    // -- named entities --
    for (index, (body, code)) in NAMED.iter().enumerate() {
        let next = format!("{p}_named_{index}");
        e.instruction(&format!("cmp x14, #{}", body.len()));                    // does the body length match?
        e.instruction(&format!("b.ne {next}"));                                 // try the next name
        for (offset, byte) in body.iter().enumerate() {
            e.instruction(&format!("ldrb w16, [x13, #{offset}]"));              // load one body byte
            e.instruction(&format!("cmp w16, #{byte}"));                        // does it match the name?
            e.instruction(&format!("b.ne {next}"));                             // try the next name
        }
        e.instruction(&format!("mov w5, #{code}"));                             // the entity's character
        e.instruction(&format!("b {p}_flags"));                                 // check it against the flags
        e.label(&next);
    }
    e.instruction("cmp x14, #4");                                               // only apos is left, and it has four bytes
    e.instruction(&format!("b.ne {p}_copy"));                                   // unknown name: the ampersand is literal
    for (offset, byte) in b"apos".iter().enumerate() {
        e.instruction(&format!("ldrb w16, [x13, #{offset}]"));                  // load one body byte
        e.instruction(&format!("cmp w16, #{byte}"));                            // does it match apos?
        e.instruction(&format!("b.ne {p}_copy"));                               // unknown name: the ampersand is literal
    }
    e.instruction("tst x3, #48");                                               // HTML 4.01 has no apos entity
    e.instruction(&format!("b.eq {p}_copy"));                                   // so it stays literal there
    e.instruction("mov w5, #39");                                               // the apostrophe
    e.instruction(&format!("b {p}_flags"));                                     // check it against the flags

    // -- numeric entities: decimal, or hex after x/X --
    e.label(&format!("{p}_numeric"));
    e.instruction("add x13, x13, #1");                                          // skip the hash
    e.instruction("mov w7, #10");                                               // decimal by default
    e.instruction("cmp x13, x12");                                              // is there anything after the hash?
    e.instruction(&format!("b.hs {p}_copy"));                                   // no digits: the ampersand is literal
    e.instruction("ldrb w16, [x13]");                                           // load the radix marker candidate
    e.instruction("orr w16, w16, #0x20");                                       // fold X to x
    e.instruction("cmp w16, #120");                                             // is it a hex marker?
    e.instruction(&format!("b.ne {p}_digits"));                                 // no: decimal digits follow
    e.instruction("mov w7, #16");                                               // hex digits follow
    e.instruction("add x13, x13, #1");                                          // skip the marker
    e.instruction("cmp x13, x12");                                              // is there anything after the marker?
    e.instruction(&format!("b.hs {p}_copy"));                                   // no digits: the ampersand is literal
    e.instruction("ldrb w16, [x13]");                                           // php-src parses with strtol, which accepts a 0x prefix
    e.instruction("cmp w16, #48");                                              // does the number open with a zero?
    e.instruction(&format!("b.ne {p}_digits"));                                 // no prefix
    e.instruction("add x15, x13, #1");                                          // the byte after the zero
    e.instruction("cmp x15, x12");                                              // is it still inside the body?
    e.instruction(&format!("b.hs {p}_digits"));                                 // a lone zero is a plain number
    e.instruction("ldrb w16, [x15]");                                           // load the prefix candidate
    e.instruction("orr w16, w16, #0x20");                                       // fold X to x
    e.instruction("cmp w16, #120");                                             // is it the prefix letter?
    e.instruction(&format!("b.ne {p}_digits"));                                 // no prefix
    e.instruction("add x13, x13, #2");                                          // skip the prefix
    e.instruction("cmp x13, x12");                                              // do digits follow it?
    e.instruction(&format!("b.hs {p}_copy"));                                   // no: strtol stops at the zero and the entity is invalid
    e.label(&format!("{p}_digits"));
    e.instruction("mov w6, #0");                                                // accumulated value
    e.instruction("mov x14, #0");                                               // significant digits seen
    e.label(&format!("{p}_digit"));
    e.instruction("cmp x13, x12");                                              // was every digit consumed?
    e.instruction(&format!("b.hs {p}_number"));                                 // classify the value
    e.instruction("ldrb w15, [x13], #1");                                       // load the next digit and consume it
    e.instruction("sub w16, w15, #48");                                         // distance from the digit zero
    e.instruction("cmp w16, #9");                                               // is it a decimal digit?
    e.instruction(&format!("b.ls {p}_digit_value"));                            // decimal digits are valid in both radixes
    e.instruction("cmp w7, #16");                                               // letters are only valid in hex
    e.instruction(&format!("b.ne {p}_copy"));                                   // not a number: the ampersand is literal
    e.instruction("orr w16, w15, #0x20");                                       // fold ASCII letters to lowercase
    e.instruction("sub w16, w16, #97");                                         // distance from the letter a
    e.instruction("cmp w16, #5");                                               // is it within a..f?
    e.instruction(&format!("b.hi {p}_copy"));                                   // not a number: the ampersand is literal
    e.instruction("add w16, w16, #10");                                         // letters a..f are worth 10..15
    e.label(&format!("{p}_digit_value"));
    e.instruction("orr w15, w6, w16");                                          // is this still a leading zero?
    e.instruction(&format!("cbz w15, {p}_digit"));                              // leading zeros do not count
    e.instruction("add x14, x14, #1");                                          // count the significant digit
    e.instruction("cmp x14, #6");                                               // php-src reads at most six significant digits
    e.instruction(&format!("b.hi {p}_copy"));                                   // longer numbers are not decoded
    e.instruction("madd w6, w6, w7, w16");                                      // shift the value by the radix and add the digit
    e.instruction(&format!("b {p}_digit"));                                     // read the next digit
    e.label(&format!("{p}_number"));
    e.instruction("mov w5, w6");                                                // candidate code point
    for code in [34, 38, 39, 60, 62] {
        e.instruction(&format!("cmp w5, #{code}"));                             // is it one of the five special characters?
        e.instruction(&format!("b.eq {p}_flags"));                              // yes: check it against the flags
    }
    e.instruction(&format!("b {p}_copy"));                                      // any other code point stays encoded

    // -- quotes are decoded only when the flags ask for them --
    e.label(&format!("{p}_flags"));
    e.instruction("cmp w5, #39");                                               // is it the apostrophe?
    e.instruction(&format!("b.ne {p}_flags_double"));                           // no: check the double quote
    e.instruction(&format!("tbz x3, #0, {p}_copy"));                            // single quotes need ENT_HTML_QUOTE_SINGLE
    e.instruction(&format!("b {p}_emit"));                                      // decode it
    e.label(&format!("{p}_flags_double"));
    e.instruction("cmp w5, #34");                                               // is it the double quote?
    e.instruction(&format!("b.ne {p}_emit"));                                   // the other three are always decoded
    e.instruction(&format!("tbz x3, #1, {p}_copy"));                            // double quotes need ENT_COMPAT
    e.label(&format!("{p}_emit"));
    e.instruction("strb w5, [x9], #1");                                         // write the decoded character
    e.instruction("add x1, x12, #1");                                           // continue after the semicolon
    e.instruction(&format!("b {p}_loop"));                                      // decode the rest

    e.label(&format!("{p}_copy"));
    e.instruction("ldrb w15, [x1], #1");                                        // reload the current byte and consume it
    e.instruction("strb w15, [x9], #1");                                        // copy it unchanged
    e.instruction(&format!("b {p}_loop"));                                      // continue with the next byte

    e.label(&format!("{p}_done"));
    e.instruction("mov x1, x10");                                               // result pointer
    e.instruction("sub x2, x9, x10");                                           // result length
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction("ldp x29, x30, [sp, #32]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #48");                                           // release the helper frame
    e.instruction("ret");                                                       // return the decoded string
}

/// Emits the x86_64 SysV `__rt_htmlspecialchars_decode` helper.
///
/// Registers: `rsi` = source cursor, `rdi` = source end, `r9` = destination cursor, `r8` =
/// address of the closing `;`, `r10` = body cursor, `r11` = body length or significant
/// digit count, `eax` = byte scratch, `ecx` = decoded code point or numeric value, `edx` =
/// digit value. The flags, the radix and the result start live in the frame.
fn emit_htmlspecialchars_decode_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_hsd";
    let x = "_linux_x86_64";
    e.blank();
    e.comment("--- runtime: htmlspecialchars_decode ---");
    e.label_global("__rt_htmlspecialchars_decode");

    // -- reserve one result byte per source byte --
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 32");                                               // reserve aligned spill slots
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // save the source pointer across the reservation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // save the source length across the reservation
    e.instruction("mov QWORD PTR [rbp - 24], rdi");                             // save the flags for the whole helper
    e.instruction("mov rax, rdx");                                              // the result is never longer than the source
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov r9, rax");                                               // destination cursor
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // source cursor
    e.instruction("mov rdi, QWORD PTR [rbp - 16]");                             // source length
    e.instruction("add rdi, rsi");                                              // source end
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // keep the result start in the freed slot

    e.label(&format!("{p}_loop{x}"));
    e.instruction("cmp rsi, rdi");                                              // was every source byte consumed?
    e.instruction(&format!("jae {p}_done{x}"));                                 // publish the result
    e.instruction("cmp BYTE PTR [rsi], 38");                                    // is the current byte an ampersand?
    e.instruction(&format!("jne {p}_copy{x}"));                                 // ordinary bytes are copied
    e.instruction("lea r8, [rsi + 3]");                                         // an entity needs four bytes of input
    e.instruction("cmp r8, rdi");                                               // are they available?
    e.instruction(&format!("jae {p}_copy{x}"));                                 // no: the ampersand is literal

    // -- find the closing semicolon --
    e.instruction("lea r8, [rsi + 1]");                                         // start after the ampersand
    e.label(&format!("{p}_semi{x}"));
    e.instruction("cmp r8, rdi");                                               // did the search reach the end?
    e.instruction(&format!("jae {p}_copy{x}"));                                 // no semicolon: the ampersand is literal
    e.instruction("cmp BYTE PTR [r8], 59");                                     // is it the semicolon?
    e.instruction(&format!("je {p}_body{x}"));                                  // the body is delimited
    e.instruction("cmp BYTE PTR [r8], 38");                                     // does another ampersand come first?
    e.instruction(&format!("je {p}_copy{x}"));                                  // then this one is literal, and the search stays linear
    e.instruction("add r8, 1");                                                 // keep searching
    e.instruction(&format!("jmp {p}_semi{x}"));                                 // inspect the next byte
    e.label(&format!("{p}_body{x}"));
    e.instruction("lea r10, [rsi + 1]");                                        // body start
    e.instruction("mov r11, r8");                                               // copy the semicolon address
    e.instruction("sub r11, r10");                                              // body length
    e.instruction(&format!("jz {p}_copy{x}"));                                  // an empty body is no entity
    e.instruction("cmp BYTE PTR [r10], 35");                                    // does a hash open a numeric entity?
    e.instruction(&format!("je {p}_numeric{x}"));                               // decode the number

    // -- named entities --
    for (index, (body, code)) in NAMED.iter().enumerate() {
        let next = format!("{p}_named_{index}{x}");
        e.instruction(&format!("cmp r11, {}", body.len()));                     // does the body length match?
        e.instruction(&format!("jne {next}"));                                  // try the next name
        for (offset, byte) in body.iter().enumerate() {
            e.instruction(&format!("cmp BYTE PTR [r10 + {offset}], {byte}"));   // does this byte match the name?
            e.instruction(&format!("jne {next}"));                              // try the next name
        }
        e.instruction(&format!("mov ecx, {code}"));                             // the entity's character
        e.instruction(&format!("jmp {p}_flags{x}"));                            // check it against the flags
        e.label(&next);
    }
    e.instruction("cmp r11, 4");                                                // only apos is left, and it has four bytes
    e.instruction(&format!("jne {p}_copy{x}"));                                 // unknown name: the ampersand is literal
    for (offset, byte) in b"apos".iter().enumerate() {
        e.instruction(&format!("cmp BYTE PTR [r10 + {offset}], {byte}"));       // does this byte match apos?
        e.instruction(&format!("jne {p}_copy{x}"));                             // unknown name: the ampersand is literal
    }
    e.instruction("test QWORD PTR [rbp - 24], 48");                             // HTML 4.01 has no apos entity
    e.instruction(&format!("jz {p}_copy{x}"));                                  // so it stays literal there
    e.instruction("mov ecx, 39");                                               // the apostrophe
    e.instruction(&format!("jmp {p}_flags{x}"));                                // check it against the flags

    // -- numeric entities: decimal, or hex after x/X --
    e.label(&format!("{p}_numeric{x}"));
    e.instruction("add r10, 1");                                                // skip the hash
    e.instruction("mov QWORD PTR [rbp - 32], 10");                              // decimal by default
    e.instruction("cmp r10, r8");                                               // is there anything after the hash?
    e.instruction(&format!("jae {p}_copy{x}"));                                 // no digits: the ampersand is literal
    e.instruction("movzx eax, BYTE PTR [r10]");                                 // load the radix marker candidate
    e.instruction("or eax, 0x20");                                              // fold X to x
    e.instruction("cmp eax, 120");                                              // is it a hex marker?
    e.instruction(&format!("jne {p}_digits{x}"));                               // no: decimal digits follow
    e.instruction("mov QWORD PTR [rbp - 32], 16");                              // hex digits follow
    e.instruction("add r10, 1");                                                // skip the marker
    e.instruction("cmp r10, r8");                                               // is there anything after the marker?
    e.instruction(&format!("jae {p}_copy{x}"));                                 // no digits: the ampersand is literal
    e.instruction("cmp BYTE PTR [r10], 48");                                    // php-src parses with strtol, which accepts a 0x prefix
    e.instruction(&format!("jne {p}_digits{x}"));                               // no prefix
    e.instruction("lea rax, [r10 + 1]");                                        // the byte after the zero
    e.instruction("cmp rax, r8");                                               // is it still inside the body?
    e.instruction(&format!("jae {p}_digits{x}"));                               // a lone zero is a plain number
    e.instruction("movzx eax, BYTE PTR [rax]");                                 // load the prefix candidate
    e.instruction("or eax, 0x20");                                              // fold X to x
    e.instruction("cmp eax, 120");                                              // is it the prefix letter?
    e.instruction(&format!("jne {p}_digits{x}"));                               // no prefix
    e.instruction("add r10, 2");                                                // skip the prefix
    e.instruction("cmp r10, r8");                                               // do digits follow it?
    e.instruction(&format!("jae {p}_copy{x}"));                                 // no: strtol stops at the zero and the entity is invalid
    e.label(&format!("{p}_digits{x}"));
    e.instruction("xor ecx, ecx");                                              // accumulated value
    e.instruction("xor r11d, r11d");                                            // significant digits seen
    e.label(&format!("{p}_digit{x}"));
    e.instruction("cmp r10, r8");                                               // was every digit consumed?
    e.instruction(&format!("jae {p}_number{x}"));                               // classify the value
    e.instruction("movzx eax, BYTE PTR [r10]");                                 // load the next digit
    e.instruction("add r10, 1");                                                // consume it
    e.instruction("lea edx, [rax - 48]");                                       // distance from the digit zero
    e.instruction("cmp edx, 9");                                                // is it a decimal digit?
    e.instruction(&format!("jbe {p}_digit_value{x}"));                          // decimal digits are valid in both radixes
    e.instruction("cmp QWORD PTR [rbp - 32], 16");                              // letters are only valid in hex
    e.instruction(&format!("jne {p}_copy{x}"));                                 // not a number: the ampersand is literal
    e.instruction("or eax, 0x20");                                              // fold ASCII letters to lowercase
    e.instruction("lea edx, [rax - 97]");                                       // distance from the letter a
    e.instruction("cmp edx, 5");                                                // is it within a..f?
    e.instruction(&format!("ja {p}_copy{x}"));                                  // not a number: the ampersand is literal
    e.instruction("add edx, 10");                                               // letters a..f are worth 10..15
    e.label(&format!("{p}_digit_value{x}"));
    e.instruction("mov eax, ecx");                                              // copy the value so far
    e.instruction("or eax, edx");                                               // is this still a leading zero?
    e.instruction(&format!("jz {p}_digit{x}"));                                 // leading zeros do not count
    e.instruction("add r11, 1");                                                // count the significant digit
    e.instruction("cmp r11, 6");                                                // php-src reads at most six significant digits
    e.instruction(&format!("ja {p}_copy{x}"));                                  // longer numbers are not decoded
    e.instruction("imul ecx, DWORD PTR [rbp - 32]");                            // shift the value by the radix
    e.instruction("add ecx, edx");                                              // add the digit
    e.instruction(&format!("jmp {p}_digit{x}"));                                // read the next digit
    e.label(&format!("{p}_number{x}"));
    for code in [34, 38, 39, 60, 62] {
        e.instruction(&format!("cmp ecx, {code}"));                             // is it one of the five special characters?
        e.instruction(&format!("je {p}_flags{x}"));                             // yes: check it against the flags
    }
    e.instruction(&format!("jmp {p}_copy{x}"));                                 // any other code point stays encoded

    // -- quotes are decoded only when the flags ask for them --
    e.label(&format!("{p}_flags{x}"));
    e.instruction("cmp ecx, 39");                                               // is it the apostrophe?
    e.instruction(&format!("jne {p}_flags_double{x}"));                         // no: check the double quote
    e.instruction("test QWORD PTR [rbp - 24], 1");                              // single quotes need ENT_HTML_QUOTE_SINGLE
    e.instruction(&format!("jz {p}_copy{x}"));                                  // otherwise the entity stays
    e.instruction(&format!("jmp {p}_emit{x}"));                                 // decode it
    e.label(&format!("{p}_flags_double{x}"));
    e.instruction("cmp ecx, 34");                                               // is it the double quote?
    e.instruction(&format!("jne {p}_emit{x}"));                                 // the other three are always decoded
    e.instruction("test QWORD PTR [rbp - 24], 2");                              // double quotes need ENT_COMPAT
    e.instruction(&format!("jz {p}_copy{x}"));                                  // otherwise the entity stays
    e.label(&format!("{p}_emit{x}"));
    e.instruction("mov BYTE PTR [r9], cl");                                     // write the decoded character
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("lea rsi, [r8 + 1]");                                         // continue after the semicolon
    e.instruction(&format!("jmp {p}_loop{x}"));                                 // decode the rest

    e.label(&format!("{p}_copy{x}"));
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // reload the current byte
    e.instruction("add rsi, 1");                                                // consume it
    e.instruction("mov BYTE PTR [r9], al");                                     // copy it unchanged
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction(&format!("jmp {p}_loop{x}"));                                 // continue with the next byte

    e.label(&format!("{p}_done{x}"));
    e.instruction("mov rax, QWORD PTR [rbp - 8]");                              // result pointer
    e.instruction("mov rdx, r9");                                               // copy the destination cursor
    e.instruction("sub rdx, rax");                                              // result length
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction("add rsp, 32");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return the decoded string
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit every named entity branch and the numeric decoder.
    #[test]
    fn htmlspecialchars_decode_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_htmlspecialchars_decode(&mut emitter);
            let assembly = emitter.output();
            for label in ["__rt_hsd_named_3", "__rt_hsd_numeric", "__rt_hsd_flags_double"] {
                assert!(assembly.contains(label), "{name}: missing {label}");
            }
        }
    }
}
