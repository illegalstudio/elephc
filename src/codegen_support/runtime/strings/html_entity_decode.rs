//! Purpose:
//! Emits the `__rt_html_entity_decode`, `__rt_hed_entity_lookup` runtime helpers for PHP's
//! `html_entity_decode()`, on every supported target.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - Named entities are looked up in the shared `_html_entity_data` table emitted by
//!   `runtime::data::html_entities`; the table is the HTML5 set and marks the five XML 1.0
//!   entities so `ENT_XML1` cannot decode HTML-only names.
//! - `ENT_HTML401`/`ENT_XHTML` decode the table as-is (the common HTML 4.01 names are a subset),
//!   `ENT_HTML5` decodes every entry, and `ENT_XML1` restricts the lookup to the five core names.
//! - The quote bits keep gating `&quot;` and `&apos;`/`&#039;`; unknown entities and numeric
//!   spellings other than `&#039;` stay verbatim, and every malformed candidate copies its `&`.
//! - Two entities (`&nGt;`, `&nLt;`) expand to six UTF-8 bytes from five source bytes, so the
//!   result reserves `source_len + 8`; `__rt_concat_publish` reports the written length.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Longest entity name including its terminating `;` (`CounterClockwiseContourIntegral;`).
const MAX_ENTITY_NAME: usize = 32;

/// Emits `__rt_html_entity_decode` and `__rt_hed_entity_lookup` for the host target.
pub fn emit_html_entity_decode(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_html_entity_decode_linux_x86_64(emitter);
        return;
    }
    emit_html_entity_decode_aarch64(emitter);
    emit_html_entity_lookup_aarch64(emitter);
}

/// Emits the AArch64 decoder.
///
/// Input: `x1` = string pointer, `x2` = length, `x3` = flags. Output: `x1` = result pointer,
/// `x2` = result length. The frame at `[sp,#0..64]` holds the source/remaining, flags, mode,
/// destination/start cursors and the candidate name length across the lookup call.
fn emit_html_entity_decode_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: html_entity_decode ---");
    emitter.label_global("__rt_html_entity_decode");
    emitter.instruction("sub sp, sp, #112");                                    // reserve the decode loop state and the lookup spill slots
    emitter.instruction("stp x29, x30, [sp, #96]");                             // save frame pointer and return address across helper calls
    emitter.instruction("add x29, sp, #96");                                    // establish the decoder frame pointer
    emitter.instruction("str x1, [sp, #0]");                                    // save the borrowed source pointer
    emitter.instruction("str x2, [sp, #8]");                                    // save the remaining source length
    emitter.instruction("str x3, [sp, #16]");                                   // keep the caller's quote/doctype flags for the loop
    // -- doctype mode: 0 = HTML 4.01, 1 = HTML5, 2 = XML 1.0, 3 = XHTML --
    emitter.instruction("and x4, x3, #48");                                     // isolate the doctype bits
    emitter.instruction("mov x5, #0");                                          // default to the HTML 4.01 table
    emitter.instruction("cmp x4, #48");                                         // is the doctype ENT_HTML5?
    emitter.instruction("b.eq __rt_hed_mode_html5");                            // HTML5 decodes every named entry
    emitter.instruction("cmp x4, #16");                                         // is the doctype ENT_XML1?
    emitter.instruction("b.eq __rt_hed_mode_xml1");                             // XML 1.0 decodes only the five core names
    emitter.instruction("cmp x4, #32");                                         // is the doctype ENT_XHTML?
    emitter.instruction("b.eq __rt_hed_mode_xhtml");                            // XHTML decodes HTML 4.01 plus apos
    emitter.instruction("b __rt_hed_mode_done");                                // HTML 4.01 keeps the legacy table
    emitter.label("__rt_hed_mode_html5");
    emitter.instruction("mov x5, #1");                                          // HTML5 mode
    emitter.instruction("b __rt_hed_mode_done");                                // save the mode
    emitter.label("__rt_hed_mode_xml1");
    emitter.instruction("mov x5, #2");                                          // XML 1.0 mode
    emitter.instruction("b __rt_hed_mode_done");                                // save the mode
    emitter.label("__rt_hed_mode_xhtml");
    emitter.instruction("mov x5, #3");                                          // XHTML mode
    emitter.label("__rt_hed_mode_done");
    emitter.instruction("str x5, [sp, #24]");                                   // save the mode across reservation and lookup calls
    emitter.instruction("add x0, x2, #8");                                      // reserve the source length plus the two-byte worst-case growth
    emitter.instruction("bl __rt_concat_reserve");                              // reserve scratch or heap storage for the decoded result
    emitter.instruction("str x0, [sp, #32]");                                   // destination cursor
    emitter.instruction("str x0, [sp, #40]");                                   // result start
    emitter.label("__rt_hed_loop");
    emitter.instruction("ldr x9, [sp, #8]");                                    // remaining source bytes
    emitter.instruction("cbz x9, __rt_hed_done");                               // stop once the input is consumed
    emitter.instruction("ldr x10, [sp, #0]");                                   // current source pointer
    emitter.instruction("ldrb w11, [x10]");                                     // peek at the current byte
    emitter.instruction("cmp w11, #38");                                        // does an entity candidate start here?
    emitter.instruction("b.ne __rt_hed_copy");                                  // no: copy the byte literally
    // -- find the terminating semicolon within the longest supported name --
    emitter.instruction("mov x12, #1");                                         // start after the ampersand
    emitter.label("__rt_hed_find");
    emitter.instruction("cmp x12, x9");                                         // is there a byte left to inspect?
    emitter.instruction("b.hs __rt_hed_copy_amp");                              // no semicolon before the end: leave the ampersand verbatim
    emitter.instruction(&format!("cmp x12, #{}", MAX_ENTITY_NAME));             // is the candidate longer than the longest entity name?
    emitter.instruction("b.hi __rt_hed_copy_amp");                              // yes: no supported entity can match
    emitter.instruction("ldrb w13, [x10, x12]");                                // load the candidate byte
    emitter.instruction("cmp w13, #59");                                        // is it the terminating semicolon?
    emitter.instruction("b.eq __rt_hed_semi");                                  // yes: look the name up
    emitter.instruction("add x12, x12, #1");                                    // advance inside the candidate
    emitter.instruction("b __rt_hed_find");                                     // keep scanning for the semicolon
    emitter.label("__rt_hed_semi");
    emitter.instruction("str x12, [sp, #48]");                                  // spill the candidate name length across the lookup call
    emitter.instruction("cmp x12, #5");                                         // is this the numeric `&#039;` candidate?
    emitter.instruction("b.ne __rt_hed_lookup");                                // other names go through the table
    emitter.instruction("ldrb w13, [x10, #1]");                                 // second byte
    emitter.instruction("cmp w13, #35");                                        // '#'?
    emitter.instruction("b.ne __rt_hed_lookup");                                // no: a named entity
    emitter.instruction("ldrb w13, [x10, #2]");                                 // third byte
    emitter.instruction("cmp w13, #48");                                        // '0'?
    emitter.instruction("b.ne __rt_hed_lookup");                                // no
    emitter.instruction("ldrb w13, [x10, #3]");                                 // fourth byte
    emitter.instruction("cmp w13, #51");                                        // '3'?
    emitter.instruction("b.ne __rt_hed_lookup");                                // no
    emitter.instruction("ldrb w13, [x10, #4]");                                 // fifth byte
    emitter.instruction("cmp w13, #57");                                        // '9'?
    emitter.instruction("b.ne __rt_hed_lookup");                                // no
    emitter.instruction("ldr x13, [sp, #16]");                                  // reload the caller's flags
    emitter.instruction("tst x13, #1");                                         // does the policy decode single quotes?
    emitter.instruction("b.eq __rt_hed_copy_amp");                              // no: leave the entity spelling untouched
    emitter.instruction("ldr x9, [sp, #32]");                                   // destination cursor
    emitter.instruction("mov w13, #39");                                        // the numeric single-quote entity decodes to '\''
    emitter.instruction("strb w13, [x9]");                                      // write the gated quote byte
    emitter.instruction("add x9, x9, #1");                                      // advance the destination
    emitter.instruction("str x9, [sp, #32]");                                   // publish the destination
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the source pointer
    emitter.instruction("add x10, x10, #6");                                    // consume `&#039;`
    emitter.instruction("str x10, [sp, #0]");                                   // publish the source
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the remaining length
    emitter.instruction("sub x9, x9, #6");                                      // consume `&#039;`
    emitter.instruction("str x9, [sp, #8]");                                    // publish the remaining length
    emitter.instruction("b __rt_hed_loop");                                     // continue scanning
    emitter.label("__rt_hed_lookup");
    emitter.instruction("add x0, x10, #1");                                     // name pointer: first byte after the ampersand
    emitter.instruction("mov x1, x12");                                         // name length including the semicolon
    emitter.instruction("ldr x2, [sp, #24]");                                   // lookup mode
    emitter.instruction("bl __rt_hed_entity_lookup");                           // x0 = value pointer (0 when unknown), x1 = value length
    emitter.instruction("cbz x0, __rt_hed_copy_amp");                           // unknown named entity: copy the ampersand only
    emitter.instruction("cmp x1, #1");                                          // is the decoded value a single byte?
    emitter.instruction("b.ne __rt_hed_copy_value");                            // no: copy the whole UTF-8 value
    emitter.instruction("ldrb w13, [x0]");                                      // load the single-byte value
    emitter.instruction("cmp w13, #34");                                        // is it a double quote?
    emitter.instruction("b.ne __rt_hed_quote_apos");                            // no: probe the single quote
    emitter.instruction("ldr x13, [sp, #16]");                                  // reload the caller's flags
    emitter.instruction("tst x13, #2");                                         // does the policy decode double quotes?
    emitter.instruction("b.eq __rt_hed_copy_amp");                              // no: leave the entity spelling untouched
    emitter.instruction("b __rt_hed_copy_value");                               // copy the gated quote
    emitter.label("__rt_hed_quote_apos");
    emitter.instruction("cmp w13, #39");                                        // is it a single quote?
    emitter.instruction("b.ne __rt_hed_copy_value");                            // no: copy the value
    emitter.instruction("ldr x13, [sp, #16]");                                  // reload the caller's flags
    emitter.instruction("tst x13, #1");                                         // does the policy decode single quotes?
    emitter.instruction("b.eq __rt_hed_copy_amp");                              // no: leave the entity spelling untouched
    // -- copy the decoded UTF-8 value into the result --
    emitter.label("__rt_hed_copy_value");
    emitter.instruction("ldr x9, [sp, #32]");                                   // destination cursor
    emitter.instruction("mov x12, #0");                                         // value byte index
    emitter.label("__rt_hed_value_loop");
    emitter.instruction("cmp x12, x1");                                         // has the whole value been copied?
    emitter.instruction("b.hs __rt_hed_value_done");                            // yes
    emitter.instruction("ldrb w13, [x0, x12]");                                 // load one value byte
    emitter.instruction("strb w13, [x9, x12]");                                 // store it at the destination
    emitter.instruction("add x12, x12, #1");                                    // advance the value index
    emitter.instruction("b __rt_hed_value_loop");                               // next value byte
    emitter.label("__rt_hed_value_done");
    emitter.instruction("add x9, x9, x1");                                      // advance the destination cursor by the value length
    emitter.instruction("str x9, [sp, #32]");                                   // publish the advanced destination
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the source pointer
    emitter.instruction("ldr x12, [sp, #48]");                                  // reload the candidate name length
    emitter.instruction("add x10, x10, x12");                                   // skip the name bytes
    emitter.instruction("add x10, x10, #1");                                    // skip the ampersand too
    emitter.instruction("str x10, [sp, #0]");                                   // publish the advanced source pointer
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the remaining length
    emitter.instruction("sub x9, x9, x12");                                     // consume the name bytes
    emitter.instruction("sub x9, x9, #1");                                      // consume the ampersand
    emitter.instruction("str x9, [sp, #8]");                                    // publish the remaining length
    emitter.instruction("b __rt_hed_loop");                                     // continue scanning
    // -- write one byte literally --
    emitter.label("__rt_hed_copy_amp");
    emitter.label("__rt_hed_copy");
    emitter.instruction("ldr x10, [sp, #0]");                                   // current source pointer
    emitter.instruction("ldrb w11, [x10]");                                     // the byte to copy
    emitter.instruction("ldr x9, [sp, #32]");                                   // destination cursor
    emitter.instruction("strb w11, [x9]");                                      // store the literal byte
    emitter.instruction("add x9, x9, #1");                                      // advance the destination
    emitter.instruction("str x9, [sp, #32]");                                   // publish the destination
    emitter.instruction("add x10, x10, #1");                                    // advance the source
    emitter.instruction("str x10, [sp, #0]");                                   // publish the source
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the remaining length
    emitter.instruction("sub x9, x9, #1");                                      // consume one byte
    emitter.instruction("str x9, [sp, #8]");                                    // publish the remaining length
    emitter.instruction("b __rt_hed_loop");                                     // continue scanning
    emitter.label("__rt_hed_done");
    emitter.instruction("ldr x1, [sp, #40]");                                   // result start pointer
    emitter.instruction("ldr x9, [sp, #32]");                                   // destination cursor
    emitter.instruction("sub x2, x9, x1");                                      // result length
    emitter.instruction("bl __rt_concat_publish");                              // publish scratch-backed results only
    emitter.instruction("ldp x29, x30, [sp, #96]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #112");                                    // release the decoder frame
    emitter.instruction("ret");                                                 // return the decoded string
}

/// Emits the AArch64 named-entity lookup.
///
/// Input: `x0` = name pointer (after `&`), `x1` = name length including `;`, `x2` = mode
/// (0 = HTML 4.01, 1 = HTML5, 2 = XML 1.0, 3 = XHTML). Output: `x0` = value pointer or 0,
/// `x1` = value length. Every table entry is a 48-byte record at `_html_entity_data + 8`.
fn emit_html_entity_lookup_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: html_entity_lookup ---");
    emitter.label_global("__rt_hed_entity_lookup");
    emitter.instruction("sub sp, sp, #128");                                    // reserve the saved registers
    emitter.instruction("stp x29, x30, [sp, #112]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #112");                                   // establish the lookup frame pointer
    emitter.instruction("stp x19, x20, [sp, #64]");                             // save name pointer and length
    emitter.instruction("stp x21, x22, [sp, #80]");                             // save mode and table base
    emitter.instruction("stp x23, x24, [sp, #96]");                             // save count and record base
    emitter.instruction("str x25, [sp, #104]");                                 // save the record index
    emitter.instruction("mov x19, x0");                                         // name pointer
    emitter.instruction("mov x20, x1");                                         // name length
    emitter.instruction("mov x21, x2");                                         // mode
    crate::codegen_support::abi::emit_symbol_address(emitter, "x22", "_html_entity_data");
    emitter.instruction("ldr x23, [x22]");                                      // entity count
    emitter.instruction("add x24, x22, #8");                                    // first record
    emitter.instruction("mov x25, #0");                                         // index
    emitter.label("__rt_hed_lookup_loop");
    emitter.instruction("cmp x25, x23");                                        // have all entries been inspected?
    emitter.instruction("b.hs __rt_hed_lookup_missing");                        // yes: unknown entity
    emitter.instruction("lsl x9, x25, #4");                                     // index * 16
    emitter.instruction("add x9, x9, x25, lsl #5");                             // index * 48
    emitter.instruction("add x9, x24, x9");                                     // current record
    emitter.instruction("cmp x21, #1");                                         // does HTML5 decode every entry?
    emitter.instruction("b.eq __rt_hed_lookup_core_done");                      // yes: no table filter
    emitter.instruction("cmp x21, #2");                                         // is the lookup XML 1.0?
    emitter.instruction("b.eq __rt_hed_lookup_xml_core");                       // XML only accepts the five core names
    emitter.instruction("ldr x10, [x9, #40]");                                  // HTML 4.01 name flag
    emitter.instruction("cbnz x10, __rt_hed_lookup_core_done");                 // HTML 4.01 and XHTML accept it
    emitter.instruction("cmp x21, #3");                                         // is this the XHTML mode?
    emitter.instruction("b.ne __rt_hed_lookup_next");                           // no: HTML 4.01 rejects HTML5 names
    emitter.label("__rt_hed_lookup_xml_core");
    emitter.instruction("ldr x10, [x9, #32]");                                  // XML core name flag
    emitter.instruction("cbz x10, __rt_hed_lookup_next");                       // XML 1.0 and XHTML reject non-core names
    emitter.label("__rt_hed_lookup_core_done");
    emitter.instruction("ldr x10, [x9, #8]");                                   // candidate name length
    emitter.instruction("cmp x10, x20");                                        // same length as the source candidate?
    emitter.instruction("b.ne __rt_hed_lookup_next");                           // no: next record
    emitter.instruction("ldr x11, [x9]");                                       // name offset
    emitter.instruction("add x11, x22, x11");                                   // candidate name pointer
    emitter.instruction("mov x12, #0");                                         // byte index
    emitter.label("__rt_hed_lookup_cmp");
    emitter.instruction("cmp x12, x20");                                        // all name bytes compared?
    emitter.instruction("b.hs __rt_hed_lookup_match");                          // yes: the entry matches
    emitter.instruction("ldrb w13, [x19, x12]");                                // source candidate byte
    emitter.instruction("ldrb w14, [x11, x12]");                                // table name byte
    emitter.instruction("cmp w13, w14");                                        // do they differ?
    emitter.instruction("b.ne __rt_hed_lookup_next");                           // yes: next record
    emitter.instruction("add x12, x12, #1");                                    // advance the comparison
    emitter.instruction("b __rt_hed_lookup_cmp");                               // compare the next byte
    emitter.label("__rt_hed_lookup_next");
    emitter.instruction("add x25, x25, #1");                                    // advance the record index
    emitter.instruction("b __rt_hed_lookup_loop");                              // inspect the next record
    emitter.label("__rt_hed_lookup_match");
    emitter.instruction("ldr x0, [x9, #16]");                                   // value offset
    emitter.instruction("add x0, x22, x0");                                     // value pointer
    emitter.instruction("ldr x1, [x9, #24]");                                   // value length
    emitter.instruction("b __rt_hed_lookup_done");                              // return the matched value
    emitter.label("__rt_hed_lookup_missing");
    emitter.instruction("mov x0, #0");                                          // no value
    emitter.instruction("mov x1, #0");                                          // no length
    emitter.label("__rt_hed_lookup_done");
    emitter.instruction("ldp x19, x20, [sp, #64]");                             // restore name pointer and length
    emitter.instruction("ldp x21, x22, [sp, #80]");                             // restore mode and table base
    emitter.instruction("ldp x23, x24, [sp, #96]");                             // restore count and record base
    emitter.instruction("ldr x25, [sp, #104]");                                 // restore the record index
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the lookup frame
    emitter.instruction("ret");                                                 // return the value pointer/length
}

/// Emits the x86_64 decoder.
///
/// Input: `rax` = string pointer, `rdx` = length, `rdi` = flags. Output: `rax` = result pointer,
/// `rdx` = result length. The frame at `[rbp-8..-72]` holds the decode state across the lookup.
fn emit_html_entity_decode_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: html_entity_decode ---");
    emitter.label_global("__rt_html_entity_decode");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 80");                                         // reserve the decode state and lookup spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the borrowed source pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the remaining source length
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // keep the caller's quote/doctype flags
    // -- doctype mode: 0 = HTML 4.01, 1 = HTML5, 2 = XML 1.0, 3 = XHTML --
    emitter.instruction("mov r10, rdi");                                        // copy the flags for the doctype test
    emitter.instruction("and r10, 48");                                         // isolate the doctype bits
    emitter.instruction("xor r11d, r11d");                                      // default mode: HTML 4.01
    emitter.instruction("cmp r10, 48");                                         // is the doctype ENT_HTML5?
    emitter.instruction("je __rt_hed_mode_html5_linux_x86_64");                 // HTML5 decodes every named entry
    emitter.instruction("cmp r10, 16");                                         // is the doctype ENT_XML1?
    emitter.instruction("je __rt_hed_mode_xml1_linux_x86_64");                  // XML 1.0 decodes only the five core names
    emitter.instruction("cmp r10, 32");                                         // is the doctype ENT_XHTML?
    emitter.instruction("je __rt_hed_mode_xhtml_linux_x86_64");                 // XHTML decodes HTML 4.01 plus apos
    emitter.instruction("jmp __rt_hed_mode_done_linux_x86_64");                 // HTML 4.01 keeps the legacy table
    emitter.label("__rt_hed_mode_html5_linux_x86_64");
    emitter.instruction("mov r11, 1");                                          // HTML5 mode
    emitter.instruction("jmp __rt_hed_mode_done_linux_x86_64");                 // save the mode
    emitter.label("__rt_hed_mode_xml1_linux_x86_64");
    emitter.instruction("mov r11, 2");                                          // XML 1.0 mode
    emitter.instruction("jmp __rt_hed_mode_done_linux_x86_64");                 // save the mode
    emitter.label("__rt_hed_mode_xhtml_linux_x86_64");
    emitter.instruction("mov r11, 3");                                          // XHTML mode
    emitter.label("__rt_hed_mode_done_linux_x86_64");
    emitter.instruction("mov QWORD PTR [rbp - 48], r11");                       // save the mode across calls
    emitter.instruction("mov rax, rdx");                                        // reserve the source length plus growth slack
    emitter.instruction("add rax, 8");                                          // two entities expand by one byte; reserve margin
    emitter.instruction("call __rt_concat_reserve");                            // reserve scratch or heap storage
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // destination cursor
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // result start
    emitter.label("__rt_hed_loop_linux_x86_64");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // remaining source bytes
    emitter.instruction("test rcx, rcx");                                       // is the input consumed?
    emitter.instruction("jz __rt_hed_done_linux_x86_64");                       // yes: finish
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // current source pointer
    emitter.instruction("movzx eax, BYTE PTR [rsi]");                           // peek at the current byte
    emitter.instruction("cmp al, 38");                                          // does an entity candidate start here?
    emitter.instruction("jne __rt_hed_copy_linux_x86_64");                      // no: copy it literally
    // -- find the terminating semicolon within the longest supported name --
    emitter.instruction("mov r10, 1");                                          // start after the ampersand
    emitter.label("__rt_hed_find_linux_x86_64");
    emitter.instruction("cmp r10, rcx");                                        // is there a byte left?
    emitter.instruction("jae __rt_hed_copy_amp_linux_x86_64");                  // no: leave the ampersand verbatim
    emitter.instruction(&format!("cmp r10, {}", MAX_ENTITY_NAME));              // longer than the longest entity name?
    emitter.instruction("ja __rt_hed_copy_amp_linux_x86_64");                   // yes: no entity can match
    emitter.instruction("movzx eax, BYTE PTR [rsi + r10]");                     // load the candidate byte
    emitter.instruction("cmp al, 59");                                          // is it the semicolon?
    emitter.instruction("je __rt_hed_semi_linux_x86_64");                       // yes: look the name up
    emitter.instruction("add r10, 1");                                          // advance inside the candidate
    emitter.instruction("jmp __rt_hed_find_linux_x86_64");                      // keep scanning
    emitter.label("__rt_hed_semi_linux_x86_64");
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // spill the name length across the lookup
    emitter.instruction("cmp r10, 5");                                          // is this the numeric `&#039;` candidate?
    emitter.instruction("jne __rt_hed_lookup_linux_x86_64");                    // other names go through the table
    emitter.instruction("movzx eax, BYTE PTR [rsi + 1]");                       // second byte
    emitter.instruction("cmp al, 35");                                          // '#'?
    emitter.instruction("jne __rt_hed_lookup_linux_x86_64");                    // no: a named entity
    emitter.instruction("movzx eax, BYTE PTR [rsi + 2]");                       // third byte
    emitter.instruction("cmp al, 48");                                          // '0'?
    emitter.instruction("jne __rt_hed_lookup_linux_x86_64");                    // no
    emitter.instruction("movzx eax, BYTE PTR [rsi + 3]");                       // fourth byte
    emitter.instruction("cmp al, 51");                                          // '3'?
    emitter.instruction("jne __rt_hed_lookup_linux_x86_64");                    // no
    emitter.instruction("movzx eax, BYTE PTR [rsi + 4]");                       // fifth byte
    emitter.instruction("cmp al, 57");                                          // '9'?
    emitter.instruction("jne __rt_hed_lookup_linux_x86_64");                    // no
    emitter.instruction("test BYTE PTR [rbp - 24], 1");                         // does the policy decode single quotes?
    emitter.instruction("jz __rt_hed_copy_amp_linux_x86_64");                   // no: leave the entity untouched
    emitter.instruction("lea rax, [rip + __rt_hed_single_quote]");              // the numeric single-quote value
    emitter.instruction("mov rdx, 1");                                          // one-byte value
    emitter.instruction("jmp __rt_hed_copy_value_linux_x86_64");                // write the gated quote
    emitter.label("__rt_hed_lookup_linux_x86_64");
    emitter.instruction("lea rdi, [rsi + 1]");                                  // name pointer after the ampersand
    emitter.instruction("mov rsi, r10");                                        // name length including the semicolon
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // lookup mode
    emitter.instruction("call __rt_hed_entity_lookup_linux_x86_64");            // rax = value pointer, rdx = value length
    emitter.instruction("test rax, rax");                                       // unknown named entity?
    emitter.instruction("jz __rt_hed_copy_amp_linux_x86_64");                   // yes: copy the ampersand only
    emitter.instruction("cmp rdx, 1");                                          // is the value a single byte?
    emitter.instruction("jne __rt_hed_copy_value_linux_x86_64");                // no: copy the whole value
    emitter.instruction("movzx ecx, BYTE PTR [rax]");                           // load the single-byte value
    emitter.instruction("cmp cl, 34");                                          // is it a double quote?
    emitter.instruction("jne __rt_hed_quote_apos_linux_x86_64");                // no: probe the single quote
    emitter.instruction("test BYTE PTR [rbp - 24], 2");                         // does the policy decode double quotes?
    emitter.instruction("jz __rt_hed_copy_amp_linux_x86_64");                   // no: leave the entity untouched
    emitter.instruction("jmp __rt_hed_copy_value_linux_x86_64");                // copy the gated quote
    emitter.label("__rt_hed_quote_apos_linux_x86_64");
    emitter.instruction("cmp cl, 39");                                          // is it a single quote?
    emitter.instruction("jne __rt_hed_copy_value_linux_x86_64");                // no: copy the value
    emitter.instruction("test BYTE PTR [rbp - 24], 1");                         // does the policy decode single quotes?
    emitter.instruction("jz __rt_hed_copy_amp_linux_x86_64");                   // no: leave the entity untouched
    // -- copy the decoded UTF-8 value into the result --
    emitter.label("__rt_hed_copy_value_linux_x86_64");
    emitter.instruction("mov r11, QWORD PTR [rbp - 32]");                       // destination cursor
    emitter.instruction("xor rcx, rcx");                                        // value byte index
    emitter.label("__rt_hed_value_loop_linux_x86_64");
    emitter.instruction("cmp rcx, rdx");                                        // has the whole value been copied?
    emitter.instruction("jae __rt_hed_value_done_linux_x86_64");                // yes
    emitter.instruction("movzx r10d, BYTE PTR [rax + rcx]");                    // load one value byte
    emitter.instruction("mov BYTE PTR [r11 + rcx], r10b");                      // store it at the destination
    emitter.instruction("add rcx, 1");                                          // advance the value index
    emitter.instruction("jmp __rt_hed_value_loop_linux_x86_64");                // next value byte
    emitter.label("__rt_hed_value_done_linux_x86_64");
    emitter.instruction("add r11, rdx");                                        // advance the destination by the value length
    emitter.instruction("mov QWORD PTR [rbp - 32], r11");                       // publish the destination
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // reload the source pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the name length
    emitter.instruction("add rsi, r10");                                        // skip the name bytes
    emitter.instruction("add rsi, 1");                                          // skip the ampersand too
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // publish the source pointer
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // reload the remaining length
    emitter.instruction("sub rcx, r10");                                        // consume the name bytes
    emitter.instruction("sub rcx, 1");                                          // consume the ampersand
    emitter.instruction("mov QWORD PTR [rbp - 16], rcx");                       // publish the remaining length
    emitter.instruction("jmp __rt_hed_loop_linux_x86_64");                      // continue scanning
    // -- write one byte literally --
    emitter.label("__rt_hed_copy_amp_linux_x86_64");
    emitter.label("__rt_hed_copy_linux_x86_64");
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // current source pointer
    emitter.instruction("movzx eax, BYTE PTR [rsi]");                           // the byte to copy
    emitter.instruction("mov r11, QWORD PTR [rbp - 32]");                       // destination cursor
    emitter.instruction("mov BYTE PTR [r11], al");                              // store the literal byte
    emitter.instruction("add r11, 1");                                          // advance the destination
    emitter.instruction("mov QWORD PTR [rbp - 32], r11");                       // publish the destination
    emitter.instruction("add rsi, 1");                                          // advance the source
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // publish the source
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // reload the remaining length
    emitter.instruction("sub rcx, 1");                                          // consume one byte
    emitter.instruction("mov QWORD PTR [rbp - 16], rcx");                       // publish the remaining length
    emitter.instruction("jmp __rt_hed_loop_linux_x86_64");                      // continue scanning
    emitter.label("__rt_hed_done_linux_x86_64");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // result start pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // destination cursor
    emitter.instruction("sub rdx, rax");                                        // result length
    emitter.instruction("call __rt_concat_publish");                            // publish scratch-backed results only
    emitter.instruction("add rsp, 80");                                         // release the decoder frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the decoded string
    emitter.blank();
    emitter.comment("--- runtime: html_entity_decode single quote ---");
    emitter.label("__rt_hed_single_quote");
    emitter.instruction(".byte 39");                                            // the apostrophe decoded from &#039;
    emitter.blank();
    emitter.comment("--- runtime: html_entity_lookup ---");
    emitter.label_global("__rt_hed_entity_lookup_linux_x86_64");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("push rbx");                                            // preserve the callee-saved table base
    emitter.instruction("push r12");                                            // preserve the callee-saved count
    emitter.instruction("push r13");                                            // preserve the callee-saved record base
    emitter.instruction("push r14");                                            // preserve the callee-saved record index
    emitter.instruction("push r15");                                            // preserve the callee-saved name pointer
    emitter.instruction("sub rsp, 16");                                         // reserve the name length and mode slots
    emitter.instruction("mov QWORD PTR [rbp - 48], rsi");                       // save the name length
    emitter.instruction("mov QWORD PTR [rbp - 56], rdx");                       // save the lookup mode
    emitter.instruction("mov r15, rdi");                                        // name pointer
    emitter.instruction("lea rbx, [rip + _html_entity_data]");                  // table base
    emitter.instruction("mov r12, QWORD PTR [rbx]");                            // entity count
    emitter.instruction("lea r13, [rbx + 8]");                                  // first record
    emitter.instruction("xor r14d, r14d");                                      // record index
    emitter.label("__rt_hed_lookup_loop_linux_x86_64");
    emitter.instruction("cmp r14, r12");                                        // have all entries been inspected?
    emitter.instruction("jae __rt_hed_lookup_missing_linux_x86_64");            // yes: unknown entity
    emitter.instruction("imul rax, r14, 48");                                   // record byte offset
    emitter.instruction("add rax, r13");                                        // current record
    emitter.instruction("cmp QWORD PTR [rbp - 56], 1");                         // does HTML5 decode every entry?
    emitter.instruction("je __rt_hed_lookup_core_done_linux_x86_64");           // yes: no table filter
    emitter.instruction("cmp QWORD PTR [rbp - 56], 2");                         // is the lookup XML 1.0?
    emitter.instruction("je __rt_hed_lookup_xml_core_linux_x86_64");            // XML only accepts the five core names
    emitter.instruction("cmp QWORD PTR [rax + 40], 0");                         // HTML 4.01 name flag
    emitter.instruction("jne __rt_hed_lookup_core_done_linux_x86_64");          // HTML 4.01 and XHTML accept it
    emitter.instruction("cmp QWORD PTR [rbp - 56], 3");                         // is this the XHTML mode?
    emitter.instruction("jne __rt_hed_lookup_next_linux_x86_64");               // no: HTML 4.01 rejects HTML5 names
    emitter.label("__rt_hed_lookup_xml_core_linux_x86_64");
    emitter.instruction("cmp QWORD PTR [rax + 32], 0");                         // XML core name flag
    emitter.instruction("je __rt_hed_lookup_next_linux_x86_64");                // XML 1.0 and XHTML reject non-core names
    emitter.label("__rt_hed_lookup_core_done_linux_x86_64");
    emitter.instruction("mov rcx, QWORD PTR [rax + 8]");                        // candidate name length
    emitter.instruction("cmp rcx, QWORD PTR [rbp - 48]");                       // same length as the source candidate?
    emitter.instruction("jne __rt_hed_lookup_next_linux_x86_64");               // no: next record
    emitter.instruction("mov r11, QWORD PTR [rax]");                            // name offset
    emitter.instruction("add r11, rbx");                                        // candidate name pointer
    emitter.instruction("xor r10d, r10d");                                      // byte index
    emitter.label("__rt_hed_lookup_cmp_linux_x86_64");
    emitter.instruction("cmp r10, QWORD PTR [rbp - 48]");                       // all name bytes compared?
    emitter.instruction("jae __rt_hed_lookup_match_linux_x86_64");              // yes: the entry matches
    emitter.instruction("movzx ecx, BYTE PTR [r15 + r10]");                     // source candidate byte
    emitter.instruction("movzx edx, BYTE PTR [r11 + r10]");                     // table name byte
    emitter.instruction("cmp cl, dl");                                          // do they differ?
    emitter.instruction("jne __rt_hed_lookup_next_linux_x86_64");               // yes: next record
    emitter.instruction("add r10, 1");                                          // advance the comparison
    emitter.instruction("jmp __rt_hed_lookup_cmp_linux_x86_64");                // compare the next byte
    emitter.label("__rt_hed_lookup_next_linux_x86_64");
    emitter.instruction("add r14, 1");                                          // advance the record index
    emitter.instruction("jmp __rt_hed_lookup_loop_linux_x86_64");               // inspect the next record
    emitter.label("__rt_hed_lookup_match_linux_x86_64");
    emitter.instruction("mov r11, QWORD PTR [rax + 16]");                       // value offset
    emitter.instruction("mov rdx, QWORD PTR [rax + 24]");                       // value length
    emitter.instruction("add r11, rbx");                                        // value pointer
    emitter.instruction("mov rax, r11");                                        // return the value pointer
    emitter.instruction("jmp __rt_hed_lookup_done_linux_x86_64");               // restore and return the match
    emitter.label("__rt_hed_lookup_missing_linux_x86_64");
    emitter.instruction("xor eax, eax");                                        // no value
    emitter.instruction("xor edx, edx");                                        // no length
    emitter.label("__rt_hed_lookup_done_linux_x86_64");
    emitter.instruction("add rsp, 16");                                         // release the lookup slots
    emitter.instruction("pop r15");                                             // restore the name pointer
    emitter.instruction("pop r14");                                             // restore the record index
    emitter.instruction("pop r13");                                             // restore the record base
    emitter.instruction("pop r12");                                             // restore the count
    emitter.instruction("pop rbx");                                             // restore the table base
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the value pointer/length
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Arch, Platform, Target};

    /// Both supported architectures emit the table-driven decoder and its lookup helper, and the
    /// lookup references the shared named-entity data symbol.
    #[test]
    fn emits_the_table_driven_decoder_on_both_architectures() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_html_entity_decode(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_html_entity_decode"), "{target:?}: missing decoder");
            assert!(
                asm.contains("__rt_hed_entity_lookup"),
                "{target:?}: missing lookup helper"
            );
            assert!(asm.contains("_html_entity_data"), "{target:?}: missing entity table");
            assert!(
                asm.contains("__rt_concat_reserve") && asm.contains("__rt_concat_publish"),
                "{target:?}: result storage must be reserved and published"
            );
        }
    }
}
