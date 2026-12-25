//! Purpose:
//! Emits the `__rt_preg_replace`, `__rt_preg_strip` runtime helper assembly for preg replace.
//! Keeps PHP builtin semantics, libc/syscall boundaries, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - Regex helpers preserve PHP PCRE-flavored inputs for PCRE2 and must preserve match array construction.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const PREG_REPLACE_NMATCH: usize = 100;

/// __rt_preg_replace: replace all regex matches in subject string.
/// Input:  x1=pattern ptr, x2=pattern len, x3=replacement ptr, x4=replacement len,
///         x5=subject ptr, x6=subject len
/// Output: x1=result ptr, x2=result len
pub(crate) fn emit_preg_replace(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_replace_linux_x86_64(emitter);
        return;
    }

    let regex_t_size = emitter.platform.regex_t_size();
    let regmatch_rm_eo_off = emitter.platform.regmatch_rm_eo_offset();
    let regmatch_off = regex_t_size;
    let regmatches_size = emitter.platform.regmatch_t_size() * PREG_REPLACE_NMATCH;
    let pattern_ptr_off = regmatch_off + regmatches_size;
    let pattern_len_off = pattern_ptr_off + 8;
    let replacement_ptr_off = pattern_len_off + 8;
    let replacement_len_off = replacement_ptr_off + 8;
    let subject_ptr_off = replacement_len_off + 8;
    let subject_len_off = subject_ptr_off + 8;
    let flags_off = subject_len_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_cstr_off = pattern_cstr_off + 8;
    let stripped_ptr_off = pattern_cstr_off;
    let stripped_len_off = subject_cstr_off;
    let output_start_off = subject_cstr_off + 8;
    let output_write_off = output_start_off + 8;
    let current_pos_off = output_write_off + 8;
    let backref_consume_off = current_pos_off + 8;
    let remaining_off = backref_consume_off + 8;
    let limit_off = remaining_off + 8;
    let last_end_off = limit_off + 8;
    let stack_size = (last_end_off + 8 + 96 + 15) & !15;
    let save_off = stack_size - 16;

    emitter.blank();
    emitter.comment("--- runtime: preg_replace ---");
    emitter.label_global("__rt_preg_replace");

    // -- set up stack frame --
    emitter.instruction(&format!("sub sp, sp, #{}", stack_size));               // allocate preg_replace stack frame
    emitter.instruction(&format!("add x9, sp, #{}", save_off));                 // compute save-slot address beyond ARM64 pair-store range
    emitter.instruction("stp x29, x30, [x9]");                                  // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_off));                // set new frame pointer

    // -- save all inputs --
    emitter.instruction(&format!("str x1, [sp, #{}]", pattern_ptr_off));        // pattern ptr
    emitter.instruction(&format!("str x2, [sp, #{}]", pattern_len_off));        // pattern len
    emitter.instruction(&format!("str x3, [sp, #{}]", replacement_ptr_off));    // replacement ptr
    emitter.instruction(&format!("str x4, [sp, #{}]", replacement_len_off));    // replacement len
    emitter.instruction(&format!("str x5, [sp, #{}]", subject_ptr_off));        // subject ptr
    emitter.instruction(&format!("str x6, [sp, #{}]", subject_len_off));        // subject len
    emitter.instruction(&format!("str x7, [sp, #{}]", limit_off));              // replacement limit (-1 = unlimited)

    // -- strip delimiters from pattern --
    emitter.instruction("bl __rt_preg_strip");                                  // → x1=stripped ptr, x2=len, x3=flags
    emitter.instruction(&format!("str x1, [sp, #{}]", stripped_ptr_off));        // save stripped pattern ptr
    emitter.instruction(&format!("str x2, [sp, #{}]", stripped_len_off));        // save stripped pattern len
    emitter.instruction(&format!("str x3, [sp, #{}]", flags_off));              // save flags

    // -- prepare locale state for regex helpers --
    super::emit_prepare_regex_locale(emitter);

    // -- compile regex --
    emitter.instruction("mov x0, sp");                                          // regex_t at sp
    emitter.instruction(&format!("ldr x1, [sp, #{}]", stripped_ptr_off));        // stripped pattern ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", stripped_len_off));        // stripped pattern len
    emitter.instruction(&format!("ldr x3, [sp, #{}]", flags_off));              // pass PCRE2 POSIX compile flags from delimiter parsing
    emitter.bl_c("pcre2_regcomp_len");                                          // compile regex through PCRE2
    emitter.instruction("cbnz x0, __rt_preg_replace_fail");                     // fail → return original

    // -- set up output buffer in concat_buf --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // load current offset
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_concat_buf");
    emitter.instruction("add x11, x11, x10");                                   // output position
    emitter.instruction(&format!("str x11, [sp, #{}]", output_start_off));      // save output start
    emitter.instruction(&format!("str x11, [sp, #{}]", output_write_off));      // save output write pos

    // -- initialize current position and remaining length --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_ptr_off));        // subject start
    emitter.instruction(&format!("str x9, [sp, #{}]", current_pos_off));        // save current pos
    emitter.instruction(&format!("str x9, [sp, #{}]", last_end_off));           // last match end starts at the subject start
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_len_off));        // remaining = full subject length
    emitter.instruction(&format!("str x9, [sp, #{}]", remaining_off));          // save remaining length

    // -- replacement loop over the length-explicit subject --
    emitter.label("__rt_preg_replace_loop");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // reload the cursor before every match attempt
    emitter.instruction(&format!("ldr x7, [sp, #{}]", subject_ptr_off));        // load the subject base
    emitter.instruction("sub x9, x10, x7");                                     // compute the absolute cursor offset
    emitter.instruction(&format!("ldr x10, [sp, #{}]", subject_len_off));       // load the full subject length
    emitter.instruction("cmp x9, x10");                                         // reject cursors beyond the subject end
    emitter.instruction("b.gt __rt_preg_replace_tail");                         // copy the tail without an out-of-bounds regexec
    emitter.instruction("sub x2, x10, x9");                                     // recompute the exact remaining byte count
    emitter.instruction(&format!("str x2, [sp, #{}]", remaining_off));          // replace any stale remaining length
    emit_preg_replace_init_regmatches_arm64(emitter, regmatch_off, emitter.platform.regmatch_t_size());
    emitter.instruction("mov x0, sp");                                          // regex_t
    emitter.instruction(&format!("ldr x1, [sp, #{}]", current_pos_off));        // current subject cursor
    emitter.instruction(&format!("ldr x2, [sp, #{}]", remaining_off));          // remaining subject length
    emitter.instruction(&format!("mov x3, #{}", PREG_REPLACE_NMATCH));          // capture full match plus replacement backreference groups
    emitter.instruction(&format!("add x4, sp, #{}", regmatch_off));             // regmatch_t buffer
    emitter.instruction("mov x5, #0");                                          // eflags
    emitter.bl_c("pcre2_regexec_len");                                          // execute
    emitter.instruction("cbnz x0, __rt_preg_replace_tail");                     // no more matches, copy rest
    emitter.instruction(&format!("ldr x10, [sp, #{}]", limit_off));             // remaining replacement budget
    emitter.instruction("cmp x10, #0");
    emitter.instruction("b.lt __rt_preg_replace_limit_ok");                     // negative limit = unlimited
    emitter.instruction("cbz x10, __rt_preg_replace_tail");                     // budget exhausted: copy remaining tail unchanged
    emitter.instruction("sub x10, x10, #1");
    emitter.instruction(&format!("str x10, [sp, #{}]", limit_off));
    emitter.label("__rt_preg_replace_limit_ok");
    emitter.label("__rt_preg_replace_match");                                   // empty-match retry re-enters match processing here

    // -- copy text before match (rm_so bytes) --
    emitter.instruction(&emitter.platform.regoff_load_instr("x9", "sp", regmatch_off)); // load rm_so with the native regoff_t width
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // current cursor
    emitter.instruction(&format!("ldr x8, [sp, #{}]", last_end_off));           // last match end
    emitter.instruction("sub x10, x10, x8");                                    // cursor - last_end
    emitter.instruction("add x9, x9, x10");                                     // prefix length = rm_so + (cursor - last_end)
    emitter.instruction(&format!("ldr x10, [sp, #{}]", last_end_off));          // prefix source = last match end
    emitter.instruction(&format!("ldr x11, [sp, #{}]", output_write_off));      // output write pos
    emitter.instruction("mov x12, #0");                                         // copy index
    emitter.label("__rt_preg_replace_pre");
    emitter.instruction("cmp x12, x9");                                         // check if done
    emitter.instruction("b.ge __rt_preg_replace_repl");                         // done copying prefix
    emitter.instruction("ldrb w13, [x10, x12]");                                // load byte
    emitter.instruction("strb w13, [x11]");                                     // write byte
    emitter.instruction("add x11, x11, #1");                                    // advance output
    emitter.instruction("add x12, x12, #1");                                    // increment
    emitter.instruction("b __rt_preg_replace_pre");                             // continue

    // -- copy replacement string, expanding $1 and \1 style backreferences --
    emitter.label("__rt_preg_replace_repl");
    emitter.instruction(&format!("ldr x1, [sp, #{}]", replacement_ptr_off));    // replacement ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", replacement_len_off));    // replacement len
    emitter.instruction("mov x12, #0");                                         // copy index
    emitter.label("__rt_preg_replace_repl_copy");
    emitter.instruction("cmp x12, x2");                                         // check if done
    emitter.instruction("b.ge __rt_preg_replace_advance");                      // done
    emitter.instruction("ldrb w13, [x1, x12]");                                 // load replacement byte
    emitter.instruction("cmp w13, #36");                                        // '$' may introduce a replacement backreference
    emitter.instruction("b.eq __rt_preg_replace_backref_probe");                // inspect the next byte for a group number
    emitter.instruction("cmp w13, #92");                                        // '\\' may introduce a replacement backreference
    emitter.instruction("b.eq __rt_preg_replace_backref_probe");                // inspect the next byte for a group number
    emitter.label("__rt_preg_replace_repl_literal");
    emitter.instruction("strb w13, [x11]");                                     // write literal replacement byte
    emitter.instruction("add x11, x11, #1");                                    // advance output
    emitter.instruction("add x12, x12, #1");                                    // consume one replacement byte
    emitter.instruction("b __rt_preg_replace_repl_copy");                       // continue

    emitter.label("__rt_preg_replace_backref_probe");
    emitter.instruction("add x14, x12, #1");                                    // index of potential group digit
    emitter.instruction("cmp x14, x2");                                         // replacement ended after marker ?
    emitter.instruction("b.ge __rt_preg_replace_repl_literal");                 // yes → keep marker literal
    emitter.instruction("ldrb w15, [x1, x14]");                                 // load potential group digit
    emitter.instruction("sub w15, w15, #48");                                   // convert ASCII digit to group index
    emitter.instruction("cmp w15, #9");                                         // is it 0..9 ?
    emitter.instruction("b.hi __rt_preg_replace_repl_literal");                 // no → keep marker literal
    emitter.instruction("mov x8, #2");                                          // default backreference token consumes marker plus one digit
    emitter.instruction("mov x14, x15");                                        // x14 = provisional group index
    emitter.instruction("add x17, x12, #2");                                    // index of optional second group digit
    emitter.instruction("cmp x17, x2");                                         // did replacement end before a second digit?
    emitter.instruction("b.ge __rt_preg_replace_backref_parsed");               // one-digit backreference at end of replacement
    emitter.instruction("ldrb w16, [x1, x17]");                                 // load optional second group digit
    emitter.instruction("sub w16, w16, #48");                                   // convert ASCII digit to numeric value
    emitter.instruction("cmp w16, #9");                                         // is the optional second byte a digit?
    emitter.instruction("b.hi __rt_preg_replace_backref_parsed");               // keep a one-digit backreference when it is not
    emitter.instruction("mov x8, #3");                                          // two-digit backreference consumes marker plus two digits
    emitter.instruction("mov x17, #10");                                        // prepare decimal multiplier for two-digit group ids
    emitter.instruction("madd x14, x14, x17, x16");                             // group index = first_digit * 10 + second_digit
    emitter.label("__rt_preg_replace_backref_parsed");
    emitter.instruction(&format!("str x8, [sp, #{}]", backref_consume_off));    // save how many replacement bytes this backreference consumed
    if emitter.platform.regmatch_t_size() == 16 {
        emitter.instruction("lsl x14, x14, #4");                                // group index * sizeof(regmatch_t)
        emitter.instruction(&format!("add x14, x14, #{}", regmatch_off));       // offset to selected regmatch_t
        emitter.instruction("ldr x15, [sp, x14]");                              // load rm_so for selected capture
        emitter.instruction(&format!("add x14, x14, #{}", regmatch_rm_eo_off)); // offset to rm_eo
        emitter.instruction("ldr x16, [sp, x14]");                              // load rm_eo for selected capture
    } else {
        emitter.instruction("lsl x14, x14, #3");                                // group index * sizeof(regmatch_t)
        emitter.instruction(&format!("add x14, x14, #{}", regmatch_off));       // offset to selected regmatch_t
        emitter.instruction("ldrsw x15, [sp, x14]");                            // load rm_so for selected capture
        emitter.instruction(&format!("add x14, x14, #{}", regmatch_rm_eo_off)); // offset to rm_eo
        emitter.instruction("ldrsw x16, [sp, x14]");                            // load rm_eo for selected capture
    }
    emitter.instruction("cmp x15, #0");                                         // capture was matched ?
    emitter.instruction("b.lt __rt_preg_replace_backref_consume");              // unmatched captures expand to an empty string
    emitter.instruction("sub x16, x16, x15");                                   // capture length = rm_eo - rm_so
    emitter.instruction(&format!("ldr x17, [sp, #{}]", current_pos_off));       // reload current subject cursor
    emitter.instruction("add x17, x17, x15");                                   // capture source pointer = current + rm_so
    emitter.instruction("mov x9, #0");                                          // capture copy index
    emitter.label("__rt_preg_replace_backref_copy");
    emitter.instruction("cmp x9, x16");                                         // copied entire capture ?
    emitter.instruction("b.ge __rt_preg_replace_backref_consume");              // yes → consume marker and group digit
    emitter.instruction("ldrb w10, [x17, x9]");                                 // load capture byte
    emitter.instruction("strb w10, [x11]");                                     // append capture byte
    emitter.instruction("add x11, x11, #1");                                    // advance output
    emitter.instruction("add x9, x9, #1");                                      // advance capture index
    emitter.instruction("b __rt_preg_replace_backref_copy");                    // continue copying capture bytes
    emitter.label("__rt_preg_replace_backref_consume");
    emitter.instruction(&format!("ldr x8, [sp, #{}]", backref_consume_off));    // reload marker-plus-digits byte count
    emitter.instruction("add x12, x12, x8");                                    // consume the complete backreference token
    emitter.instruction("b __rt_preg_replace_repl_copy");                       // continue scanning replacement

    // -- advance past match with php-src's empty-match /g protocol --
    emitter.label("__rt_preg_replace_advance");
    emitter.instruction(&format!("str x11, [sp, #{}]", output_write_off));      // save output write pos
    emitter.instruction(&emitter.platform.regoff_load_instr("x14", "sp", regmatch_off)); // load rm_so with the native regoff_t width
    emitter.instruction(&emitter.platform.regoff_load_instr("x9", "sp", regmatch_off + emitter.platform.regmatch_rm_eo_offset())); // load rm_eo with the native regoff_t width
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // current cursor
    emitter.instruction("add x10, x10, x9");                                    // match end = cursor + rm_eo
    emitter.instruction(&format!("str x10, [sp, #{}]", last_end_off));          // last match end = match end
    emitter.instruction("cmp x9, x14");                                         // empty match (rm_eo == rm_so)?
    emitter.instruction("b.ne __rt_preg_replace_advance_nonempty");             // non-empty match advances by rm_eo
    // -- empty match: move to the match end and retry there with NOTEMPTY_ATSTART|ANCHORED --
    emitter.instruction(&format!("str x10, [sp, #{}]", current_pos_off));       // cursor moves to the match end
    emitter.instruction(&format!("ldr x7, [sp, #{}]", subject_ptr_off));        // subject base
    emitter.instruction("sub x9, x10, x7");                                     // retry offset relative to the subject
    emitter.instruction(&format!("ldr x2, [sp, #{}]", subject_len_off));        // subject length
    emitter.instruction("sub x2, x2, x9");                                      // remaining bytes from the retry position
    emitter.instruction("mov x0, sp");                                          // regex_t
    emitter.instruction("mov x1, x10");                                         // retry at the match end position
    emitter.instruction(&format!("mov x3, #{}", PREG_REPLACE_NMATCH));          // capture full match plus replacement backreference groups
    emitter.instruction(&format!("add x4, sp, #{}", regmatch_off));             // regmatch_t buffer
    emitter.instruction("mov x5, #0x80000008");                                 // eflags = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART
    emitter.bl_c("pcre2_regexec_len");                                          // retry anchored non-empty at the match end
    emitter.instruction("cbnz x0, __rt_preg_replace_retry_nomatch");            // no retry match: advance one byte or finish
    emitter.instruction(&format!("ldr x10, [sp, #{}]", limit_off));             // remaining replacement budget
    emitter.instruction("cmp x10, #0");
    emitter.instruction("b.lt __rt_preg_replace_match");                        // unlimited: process the retry match
    emitter.instruction("cbz x10, __rt_preg_replace_retry_nomatch");            // budget exhausted: behave as no match
    emitter.instruction("sub x10, x10, #1");
    emitter.instruction(&format!("str x10, [sp, #{}]", limit_off));
    emitter.instruction("b __rt_preg_replace_match");                           // process the retry match like a normal match
    emitter.label("__rt_preg_replace_retry_nomatch");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", current_pos_off));        // cursor is at the match end
    emitter.instruction(&format!("ldr x7, [sp, #{}]", subject_ptr_off));        // reload the subject base (the retry call clobbered x7)
    emitter.instruction("sub x9, x9, x7");                                      // cursor offset relative to the subject
    emitter.instruction(&format!("ldr x10, [sp, #{}]", subject_len_off));       // subject length
    emitter.instruction("cmp x9, x10");                                         // already at the subject end?
    emitter.instruction("b.ge __rt_preg_replace_tail");                         // empty match at the end: copy the remaining tail and finish
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // reload cursor
    emitter.instruction("add x10, x10, #1");                                    // advance one byte past the empty match
    emitter.instruction(&format!("str x10, [sp, #{}]", current_pos_off));       // save new pos
    emitter.instruction(&format!("ldr x10, [sp, #{}]", remaining_off));          // reload remaining length
    emitter.instruction("sub x10, x10, #1");                                    // consume the advanced byte
    emitter.instruction(&format!("str x10, [sp, #{}]", remaining_off));          // save new remaining length
    emitter.instruction("b __rt_preg_replace_loop");                            // continue
    emitter.label("__rt_preg_replace_advance_nonempty");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // current pos
    emitter.instruction("add x10, x10, x9");                                    // advance past match by rm_eo
    emitter.instruction(&format!("str x10, [sp, #{}]", current_pos_off));       // save new pos
    emitter.instruction(&format!("ldr x10, [sp, #{}]", remaining_off));          // reload remaining length
    emitter.instruction("sub x10, x10, x9");                                    // consume advanced bytes
    emitter.instruction(&format!("str x10, [sp, #{}]", remaining_off));          // save new remaining length
    emitter.instruction("b __rt_preg_replace_loop");                            // continue

    // -- copy remaining text after last match --
    emitter.label("__rt_preg_replace_tail");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", last_end_off));          // unmatched tail starts at the end of the last match
    emitter.instruction(&format!("ldr x11, [sp, #{}]", output_write_off));      // output write pos
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_len_off));        // subject length
    emitter.instruction(&format!("ldr x8, [sp, #{}]", last_end_off));           // last match end
    emitter.instruction(&format!("ldr x7, [sp, #{}]", subject_ptr_off));        // subject base
    emitter.instruction("sub x8, x8, x7");                                      // last match end offset relative to the subject
    emitter.instruction("sub x9, x9, x8");                                      // remaining tail byte count
    emitter.label("__rt_preg_replace_tail_loop");
    emitter.instruction("cbz x9, __rt_preg_replace_done");                      // no bytes left = done
    emitter.instruction("ldrb w12, [x10]");                                     // load byte
    emitter.instruction("strb w12, [x11]");                                     // write byte
    emitter.instruction("add x10, x10, #1");                                    // advance source
    emitter.instruction("add x11, x11, #1");                                    // advance output
    emitter.instruction("sub x9, x9, #1");                                      // consume one tail byte
    emitter.instruction("b __rt_preg_replace_tail_loop");                       // continue

    emitter.label("__rt_preg_replace_done");
    emitter.instruction(&format!("str x11, [sp, #{}]", output_write_off));      // save final write pos
    // -- free regex --
    emitter.instruction("mov x0, sp");                                          // regex_t
    emitter.bl_c("pcre2_regfree");                                                    // free

    // -- compute result --
    emitter.instruction(&format!("ldr x1, [sp, #{}]", output_start_off));       // output start
    emitter.instruction(&format!("ldr x11, [sp, #{}]", output_write_off));      // output end
    emitter.instruction("sub x2, x11, x1");                                     // result length

    // -- update concat_off --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // load current offset
    emitter.instruction("add x10, x10, x2");                                    // add result length
    emitter.instruction("str x10, [x9]");                                       // store updated offset
    emitter.instruction("b __rt_preg_replace_ret");                             // return

    // -- failure: return original subject --
    emitter.label("__rt_preg_replace_fail");
    emitter.instruction(&format!("ldr x1, [sp, #{}]", subject_ptr_off));        // original subject ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", subject_len_off));        // original subject len

    emitter.label("__rt_preg_replace_ret");
    emitter.instruction(&format!("add x9, sp, #{}", save_off));                 // compute save-slot address beyond ARM64 pair-load range
    emitter.instruction("ldp x29, x30, [x9]");                                  // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits ARM64 code that initializes fixed preg_replace capture slots.
fn emit_preg_replace_init_regmatches_arm64(
    emitter: &mut Emitter,
    regmatch_off: usize,
    regmatch_size: usize,
) {
    emitter.instruction("mov x9, #-1");                                         // prepare unmatched sentinel for capture slots
    for idx in 0..PREG_REPLACE_NMATCH {
        let off = regmatch_off + idx * regmatch_size;
        emitter.instruction(&format!("str x9, [sp, #{}]", off));                // prefill regmatch slot so missing backreferences expand empty
    }
}

/// x86_64 Linux-specific implementation of `__rt_preg_replace`.
///
/// Inputs (System V AMD64 ABI): rdi=pattern ptr, rsi=pattern len,
///   rdx=replacement ptr, rcx=replacement len, r8=subject ptr, r9=subject len
/// Outputs: rax=result ptr, rdx=result len
///
/// On regex compilation failure, returns the original subject unchanged.
/// Handles backreference expansion (`$0`..`$99`, `\0`..`\99`) in replacement strings.
/// Uses the concat scratch buffer for output and updates `_concat_off` accordingly.
fn emit_preg_replace_linux_x86_64(emitter: &mut Emitter) {
    let regex_t_size = emitter.platform.regex_t_size();
    let regmatch_rm_eo_off = emitter.platform.regmatch_rm_eo_offset();
    let regmatch_off = regex_t_size;
    let regmatches_size = emitter.platform.regmatch_t_size() * PREG_REPLACE_NMATCH;
    let pattern_ptr_off = regmatch_off + regmatches_size;
    let pattern_len_off = pattern_ptr_off + 8;
    let replacement_ptr_off = pattern_len_off + 8;
    let replacement_len_off = replacement_ptr_off + 8;
    let subject_ptr_off = replacement_len_off + 8;
    let subject_len_off = subject_ptr_off + 8;
    let flags_off = subject_len_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_cstr_off = pattern_cstr_off + 8;
    let stripped_ptr_off = pattern_cstr_off;
    let stripped_len_off = subject_cstr_off;
    let output_start_off = subject_cstr_off + 8;
    let output_write_off = output_start_off + 8;
    let current_pos_off = output_write_off + 8;
    let backref_consume_off = current_pos_off + 8;
    let remaining_off = backref_consume_off + 8;
    let limit_off = remaining_off + 8;
    let last_end_off = limit_off + 8;
    let stack_size = (last_end_off + 8 + 15) & !15;
    let load_rm_so = if emitter.platform.regmatch_t_size() == 16 {
        format!("mov r9, QWORD PTR [rsp + {}]", regmatch_off)
    } else {
        format!("movsxd r9, DWORD PTR [rsp + {}]", regmatch_off)
    };
    let load_rm_eo = if emitter.platform.regmatch_t_size() == 16 {
        format!(
            "mov r9, QWORD PTR [rsp + {}]",
            regmatch_off + emitter.platform.regmatch_rm_eo_offset()
        )
    } else {
        format!(
            "movsxd r9, DWORD PTR [rsp + {}]",
            regmatch_off + emitter.platform.regmatch_rm_eo_offset()
        )
    };
    let load_rm_so_r14 = if emitter.platform.regmatch_t_size() == 16 {
        format!("mov r14, QWORD PTR [rsp + {}]", regmatch_off)
    } else {
        format!("movsxd r14, DWORD PTR [rsp + {}]", regmatch_off)
    };

    emitter.blank();
    emitter.comment("--- runtime: preg_replace ---");
    emitter.label_global("__rt_preg_replace");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving regex-replace scratch storage
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the regex object, regmatch buffer, and replace spill slots
    emitter.instruction(&format!("sub rsp, {}", stack_size));                   // reserve aligned local storage for regex_t, regmatch_t, and replacement bookkeeping
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdi", pattern_ptr_off)); // preserve the elephc pattern pointer across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rsi", pattern_len_off)); // preserve the elephc pattern length across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", replacement_ptr_off)); // preserve the elephc replacement pointer across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", replacement_len_off)); // preserve the elephc replacement length across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r8", subject_ptr_off)); // preserve the elephc subject pointer across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", subject_len_off)); // preserve the elephc subject length across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", limit_off)); // preserve the replacement limit (-1 = unlimited) across regex helper calls
    emitter.instruction("mov rax, rdi");                                        // move the elephc pattern pointer into the delimiter-strip helper input register
    emitter.instruction("mov rdx, rsi");                                        // move the elephc pattern length into the delimiter-strip helper input register
    emitter.instruction("call __rt_preg_strip");                                // strip slash delimiters and gather supported regex flags from the pattern literal
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", stripped_ptr_off)); // preserve the stripped pattern pointer for the regcomp_len() call
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", stripped_len_off)); // preserve the stripped pattern length for the regcomp_len() call
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", flags_off));  // preserve the delimiter-strip helper flags for the later regcomp_len() call
    super::emit_prepare_regex_locale(emitter);
    emitter.instruction("lea rdi, [rsp]");                                      // pass the local regex_t storage as the first regcomp_len() argument
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", stripped_ptr_off)); // pass the stripped pattern pointer as the second regcomp_len() argument
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", stripped_len_off)); // pass the stripped pattern length as the third regcomp_len() argument
    emitter.instruction(&format!("mov ecx, DWORD PTR [rsp + {}]", flags_off));  // pass PCRE2 POSIX compile flags from delimiter parsing
    emitter.bl_c("pcre2_regcomp_len");                                          // compile the length-explicit PCRE pattern into the local regex_t storage
    emitter.instruction("test eax, eax");                                       // did regcomp() succeed and produce a compiled regex object?
    emitter.instruction("jnz __rt_preg_replace_fail_linux_x86_64");             // failed regex compilation maps to returning the original subject unchanged
    abi::emit_symbol_address(emitter, "r10", "_concat_off");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load the current concat scratch-buffer offset before appending the replacement output
    abi::emit_symbol_address(emitter, "rax", "_concat_buf");
    emitter.instruction("add rax, r11");                                        // compute the first free byte inside the concat scratch buffer for the replacement output
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", output_start_off)); // preserve the start of the replacement output string inside the concat scratch buffer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", output_write_off)); // initialize the replacement output write cursor from the output start pointer
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", subject_ptr_off)); // load the elephc subject pointer as the initial regex execution cursor
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", current_pos_off)); // initialize the current subject cursor from the start of the subject payload
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", last_end_off)); // initialize the last-match end (php-src last_end_offset) to the subject start
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", subject_len_off)); // remaining bytes = full subject length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", remaining_off)); // initialize the remaining length

    emitter.label("__rt_preg_replace_loop_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload the cursor before every match attempt
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", subject_ptr_off)); // load the subject base
    emitter.instruction("sub r10, r9");                                         // compute the absolute cursor offset
    emitter.instruction(&format!("cmp r10, QWORD PTR [rsp + {}]", subject_len_off)); // reject cursors beyond the subject end
    emitter.instruction("jg __rt_preg_replace_tail_linux_x86_64");              // copy the tail without an out-of-bounds regexec
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // load the full subject length
    emitter.instruction("sub rdx, r10");                                        // recompute the exact remaining byte count
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", remaining_off)); // replace any stale remaining length
    emit_preg_replace_init_regmatches_x86_64(emitter, regmatch_off, emitter.platform.regmatch_t_size());
    emitter.instruction("lea rdi, [rsp]");                                      // pass the compiled regex_t storage as the first regexec_len() argument
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", current_pos_off)); // pass the current subject cursor as the second regexec_len() argument
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", remaining_off)); // pass the remaining subject length as the third regexec_len() argument
    emitter.instruction(&format!("mov ecx, {}", PREG_REPLACE_NMATCH));          // capture full match plus replacement backreference groups
    emitter.instruction(&format!("lea r8, [rsp + {}]", regmatch_off));          // pass the local regmatch_t buffer as the match extent output slot
    emitter.instruction("xor r9d, r9d");                                        // pass eflags = 0 so regexec_len() matches from the current subject cursor
    emitter.bl_c("pcre2_regexec_len");                                          // execute the compiled PCRE2 regex at the current subject cursor
    emitter.instruction("test eax, eax");                                       // did regexec() find another match at or after the current cursor?
    emitter.instruction("jnz __rt_preg_replace_tail_linux_x86_64");             // copy the remaining subject tail once regexec() reports no further matches
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", limit_off));  // reload the remaining replacement budget
    emitter.instruction("test r10, r10");                                       // negative limit means unlimited replacements
    emitter.instruction("js __rt_preg_replace_limit_ok_linux_x86_64");
    emitter.instruction("jz __rt_preg_replace_tail_linux_x86_64");              // budget exhausted: copy the remaining tail unchanged
    emitter.instruction("dec r10");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", limit_off));
    emitter.label("__rt_preg_replace_limit_ok_linux_x86_64");
    emitter.label("__rt_preg_replace_match_linux_x86_64");                      // empty-match retry re-enters match processing here
    emitter.instruction(&load_rm_so);                                           // load rm_so from the native Linux regmatch_t layout using the correct regoff_t width
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload the current subject cursor
    emitter.instruction(&format!("sub r10, QWORD PTR [rsp + {}]", last_end_off)); // bytes between the last match end and the current cursor
    emitter.instruction("add r9, r10");                                         // unmatched prefix length = rm_so + (cursor - last_end)
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", last_end_off)); // unmatched prefix starts at the last match end
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", output_write_off)); // reload the current replacement output write cursor before appending bytes
    emitter.instruction("xor ecx, ecx");                                        // start copying the unmatched subject prefix from offset zero

    emitter.label("__rt_preg_replace_pre_linux_x86_64");
    emitter.instruction("cmp rcx, r9");                                         // stop copying the unmatched prefix once every byte before rm_so has been emitted
    emitter.instruction("jge __rt_preg_replace_repl_linux_x86_64");             // move on to appending the replacement literal once the unmatched prefix is copied
    emitter.instruction("mov r8b, BYTE PTR [r10 + rcx]");                       // load one unmatched subject byte that precedes the current regex match
    emitter.instruction("mov BYTE PTR [r11], r8b");                             // append the unmatched subject byte into the replacement output buffer
    emitter.instruction("add r11, 1");                                          // advance the replacement output write cursor after appending one prefix byte
    emitter.instruction("add rcx, 1");                                          // advance the unmatched-prefix byte index
    emitter.instruction("jmp __rt_preg_replace_pre_linux_x86_64");              // continue copying the remaining unmatched prefix bytes

    emitter.label("__rt_preg_replace_repl_linux_x86_64");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", replacement_ptr_off)); // reload the elephc replacement pointer before scanning replacement bytes
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", replacement_len_off)); // reload the elephc replacement length before scanning replacement bytes
    emitter.instruction("xor ecx, ecx");                                        // start scanning the replacement string from offset zero

    emitter.label("__rt_preg_replace_repl_copy_linux_x86_64");
    emitter.instruction("cmp rcx, rdx");                                        // stop once the full replacement string has been scanned
    emitter.instruction("jge __rt_preg_replace_advance_linux_x86_64");          // move on to advancing the current subject cursor past the regex match
    emitter.instruction("mov r8b, BYTE PTR [rax + rcx]");                       // load one replacement byte from the elephc replacement string payload
    emitter.instruction("cmp r8b, 36");                                         // '$' may introduce a replacement backreference
    emitter.instruction("je __rt_preg_replace_backref_probe_linux_x86_64");     // inspect the next byte for a group number
    emitter.instruction("cmp r8b, 92");                                         // '\\' may introduce a replacement backreference
    emitter.instruction("je __rt_preg_replace_backref_probe_linux_x86_64");     // inspect the next byte for a group number
    emitter.label("__rt_preg_replace_repl_literal_linux_x86_64");
    emitter.instruction("mov BYTE PTR [r11], r8b");                             // append a literal replacement byte into the output buffer
    emitter.instruction("add r11, 1");                                          // advance the replacement output write cursor after appending one byte
    emitter.instruction("add rcx, 1");                                          // consume one replacement byte
    emitter.instruction("jmp __rt_preg_replace_repl_copy_linux_x86_64");        // continue scanning the replacement string

    emitter.label("__rt_preg_replace_backref_probe_linux_x86_64");
    emitter.instruction("lea r10, [rcx + 1]");                                  // index of potential group digit after the marker
    emitter.instruction("cmp r10, rdx");                                        // replacement ended after marker ?
    emitter.instruction("jge __rt_preg_replace_repl_literal_linux_x86_64");     // yes → keep marker literal
    emitter.instruction("movzx r9d, BYTE PTR [rax + r10]");                     // load potential group digit
    emitter.instruction("sub r9d, 48");                                         // convert ASCII digit to group index
    emitter.instruction("cmp r9d, 9");                                          // is it 0..9 ?
    emitter.instruction("ja __rt_preg_replace_repl_literal_linux_x86_64");      // no → keep marker literal
    emitter.instruction("mov r12, 2");                                          // default backreference token consumes marker plus one digit
    emitter.instruction("mov r10, r9");                                         // r10 = provisional group index
    emitter.instruction("lea r13, [rcx + 2]");                                  // index of optional second group digit
    emitter.instruction("cmp r13, rdx");                                        // did replacement end before a second digit?
    emitter.instruction("jge __rt_preg_replace_backref_parsed_linux_x86_64");   // one-digit backreference at end of replacement
    emitter.instruction("movzx r8d, BYTE PTR [rax + r13]");                     // load optional second group digit
    emitter.instruction("sub r8d, 48");                                         // convert ASCII digit to numeric value
    emitter.instruction("cmp r8d, 9");                                          // is the optional second byte a digit?
    emitter.instruction("ja __rt_preg_replace_backref_parsed_linux_x86_64");    // keep a one-digit backreference when it is not
    emitter.instruction("imul r10, r10, 10");                                   // shift first digit into the tens place
    emitter.instruction("add r10, r8");                                         // group index = first_digit * 10 + second_digit
    emitter.instruction("mov r12, 3");                                          // two-digit backreference consumes marker plus two digits
    emitter.label("__rt_preg_replace_backref_parsed_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r12", backref_consume_off)); // save how many replacement bytes this backreference consumed
    if emitter.platform.regmatch_t_size() == 16 {
        emitter.instruction("shl r10, 4");                                      // group index * sizeof(regmatch_t)
        emitter.instruction(&format!("add r10, {}", regmatch_off));             // offset to selected regmatch_t
        emitter.instruction("mov rsi, QWORD PTR [rsp + r10]");                  // load rm_so for selected capture
        emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + r10 + {}]", regmatch_rm_eo_off)); // load rm_eo for selected capture
    } else {
        emitter.instruction("shl r10, 3");                                      // group index * sizeof(regmatch_t)
        emitter.instruction(&format!("add r10, {}", regmatch_off));             // offset to selected regmatch_t
        emitter.instruction("movsxd rsi, DWORD PTR [rsp + r10]");               // load rm_so for selected capture
        emitter.instruction(&format!("movsxd rdi, DWORD PTR [rsp + r10 + {}]", regmatch_rm_eo_off)); // load rm_eo for selected capture
    }
    emitter.instruction("cmp rsi, 0");                                          // capture was matched ?
    emitter.instruction("jl __rt_preg_replace_backref_consume_linux_x86_64");   // unmatched captures expand to an empty string
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload current subject cursor
    emitter.instruction("add r10, rsi");                                        // capture source pointer = current + rm_so
    emitter.instruction("sub rdi, rsi");                                        // capture length = rm_eo - rm_so
    emitter.instruction("xor esi, esi");                                        // capture copy index = 0
    emitter.label("__rt_preg_replace_backref_copy_linux_x86_64");
    emitter.instruction("cmp rsi, rdi");                                        // copied entire capture ?
    emitter.instruction("jge __rt_preg_replace_backref_consume_linux_x86_64");  // yes → consume marker and group digit
    emitter.instruction("mov r8b, BYTE PTR [r10 + rsi]");                       // load capture byte
    emitter.instruction("mov BYTE PTR [r11], r8b");                             // append capture byte into the output buffer
    emitter.instruction("add r11, 1");                                          // advance output after appending capture byte
    emitter.instruction("add rsi, 1");                                          // advance capture index
    emitter.instruction("jmp __rt_preg_replace_backref_copy_linux_x86_64");     // continue copying capture bytes
    emitter.label("__rt_preg_replace_backref_consume_linux_x86_64");
    emitter.instruction(&format!("add rcx, QWORD PTR [rsp + {}]", backref_consume_off)); // consume the complete backreference token
    emitter.instruction("jmp __rt_preg_replace_repl_copy_linux_x86_64");        // continue scanning the replacement string

    emitter.label("__rt_preg_replace_advance_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r11", output_write_off)); // preserve the updated replacement output write cursor before advancing the subject cursor
    emitter.instruction(&load_rm_so_r14);                                       // load rm_so of the full match (empty matches have rm_eo == rm_so)
    emitter.instruction(&load_rm_eo);                                           // load rm_eo from the native Linux regmatch_t layout using the correct regoff_t width
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // current cursor
    emitter.instruction("add r10, r9");                                         // match end = cursor + rm_eo (php-src last_end_offset = offsets[1])
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", last_end_off)); // last match end = match end
    emitter.instruction("cmp r9, r14");                                         // empty match (rm_eo == rm_so)?
    emitter.instruction("jne __rt_preg_replace_advance_nonempty_linux_x86_64");  // non-empty match advances to rm_eo
    // -- empty match: move to the match end and retry there with NOTEMPTY_ATSTART|ANCHORED (php-src Perl /g protocol) --
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", current_pos_off)); // cursor moves to the match end
    emitter.instruction("mov r9, r10");                                         // retry position
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {}]", subject_ptr_off)); // retry offset relative to the subject
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // subject length
    emitter.instruction("sub rdx, r9");                                         // remaining bytes from the retry position
    emitter.instruction("lea rdi, [rsp]");                                      // regex_t storage
    emitter.instruction("mov rsi, r10");                                        // retry at the match end position
    emitter.instruction(&format!("mov ecx, {}", PREG_REPLACE_NMATCH));          // capture full match plus replacement backreference groups
    emitter.instruction(&format!("lea r8, [rsp + {}]", regmatch_off));          // regmatch buffer
    emitter.instruction("mov r9, 0x80000008");                                  // eflags = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART
    emitter.bl_c("pcre2_regexec_len");                                          // retry anchored non-empty at the match end
    emitter.instruction("test eax, eax");                                       // non-empty match at the match end?
    emitter.instruction("jnz __rt_preg_replace_retry_nomatch_linux_x86_64");    // no retry match: advance one byte or finish
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", limit_off));  // reload the remaining replacement budget
    emitter.instruction("test r10, r10");                                       // negative limit means unlimited
    emitter.instruction("js __rt_preg_replace_match_linux_x86_64");             // unlimited: process the retry match
    emitter.instruction("jz __rt_preg_replace_retry_nomatch_linux_x86_64");    // budget exhausted: behave as no match
    emitter.instruction("dec r10");                                             // consume one unit of budget for the retry match
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", limit_off));  // save the updated budget
    emitter.instruction("jmp __rt_preg_replace_match_linux_x86_64");            // process the retry match like a normal match
    emitter.label("__rt_preg_replace_retry_nomatch_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", current_pos_off)); // cursor is at the match end
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {}]", subject_ptr_off)); // cursor offset relative to the subject
    emitter.instruction(&format!("cmp r9, QWORD PTR [rsp + {}]", subject_len_off)); // already at the subject end?
    emitter.instruction("jge __rt_preg_replace_tail_linux_x86_64");             // empty match at the end: copy the remaining tail and finish
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload the cursor
    emitter.instruction("add r10, 1");                                          // advance one byte past the empty match
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", current_pos_off)); // save the advanced cursor
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", remaining_off)); // reload the remaining length
    emitter.instruction("sub r10, 1");                                         // consume the advanced byte
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", remaining_off)); // save the updated remaining length
    emitter.instruction("jmp __rt_preg_replace_loop_linux_x86_64");             // continue replacing
    emitter.label("__rt_preg_replace_advance_nonempty_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload the current subject cursor before advancing it past the latest regex match
    emitter.instruction("add r10, r9");                                         // advance the current subject cursor by rm_eo bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", current_pos_off)); // preserve the advanced subject cursor for the next replacement-loop iteration
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", remaining_off)); // reload the remaining subject length
    emitter.instruction("sub r10, r9");                                         // consume the advanced bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", remaining_off)); // preserve the updated remaining length for the next iteration
    emitter.instruction("jmp __rt_preg_replace_loop_linux_x86_64");             // continue replacing the remaining regex matches in the subject payload

    emitter.label("__rt_preg_replace_tail_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", last_end_off)); // unmatched tail starts at the end of the last match
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", output_write_off)); // reload the replacement output write cursor before appending the unmatched tail
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", subject_len_off)); // subject length
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", last_end_off)); // last match end
    emitter.instruction(&format!("sub r8, QWORD PTR [rsp + {}]", subject_ptr_off)); // last match end offset relative to the subject
    emitter.instruction("sub r9, r8");                                           // remaining tail byte count

    emitter.label("__rt_preg_replace_tail_loop_linux_x86_64");
    emitter.instruction("test r9, r9");                                         // stop once every remaining tail byte has been copied
    emitter.instruction("jz __rt_preg_replace_done_linux_x86_64");              // finish replacement after copying the final unmatched tail byte
    emitter.instruction("mov r8b, BYTE PTR [r10]");                             // load the next unmatched tail byte from the current subject cursor
    emitter.instruction("mov BYTE PTR [r11], r8b");                             // append the unmatched tail byte into the replacement output buffer
    emitter.instruction("add r10, 1");                                          // advance the current subject cursor to the next tail byte
    emitter.instruction("add r11, 1");                                          // advance the replacement output write cursor after appending one tail byte
    emitter.instruction("sub r9, 1");                                           // consume one tail byte
    emitter.instruction("jmp __rt_preg_replace_tail_loop_linux_x86_64");        // continue copying the unmatched tail bytes after the final regex match

    emitter.label("__rt_preg_replace_done_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r11", output_write_off)); // preserve the final replacement output write cursor before finalizing the string result
    emitter.instruction("lea rdi, [rsp]");                                      // reload the compiled regex_t storage before freeing it with regfree()
    emitter.bl_c("pcre2_regfree");                                                    // release the compiled PCRE2 regex resources before returning the replacement result
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", output_start_off)); // reload the replacement output start pointer from the concat scratch buffer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", output_write_off)); // reload the final replacement output write cursor before computing the string length
    emitter.instruction("sub rdx, rax");                                        // compute the replacement output length from the output start and final write cursor
    abi::emit_symbol_address(emitter, "r9", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // reload the concat scratch-buffer offset before reserving the emitted replacement bytes
    emitter.instruction("add r10, rdx");                                        // extend the concat scratch-buffer offset by the length of the replacement result
    emitter.instruction("mov QWORD PTR [r9], r10");                             // publish the updated concat scratch-buffer offset for later string-producing helpers
    emitter.instruction("jmp __rt_preg_replace_ret_linux_x86_64");              // share the common epilogue after materializing the replacement string result

    emitter.label("__rt_preg_replace_fail_linux_x86_64");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", subject_ptr_off)); // return the original elephc subject pointer when regex compilation fails
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // return the original elephc subject length when regex compilation fails

    emitter.label("__rt_preg_replace_ret_linux_x86_64");
    emitter.instruction(&format!("add rsp, {}", stack_size));                   // release the local regex_t, regmatch_t, and replacement spill storage before returning
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the regex-replace helper completes
    emitter.instruction("ret");                                                 // return the preg_replace() string result in rax/rdx
}

/// Emits x86_64 code that initializes fixed preg_replace capture slots.
fn emit_preg_replace_init_regmatches_x86_64(
    emitter: &mut Emitter,
    regmatch_off: usize,
    regmatch_size: usize,
) {
    emitter.instruction("mov r9, -1");                                          // prepare unmatched sentinel for capture slots
    for idx in 0..PREG_REPLACE_NMATCH {
        let off = regmatch_off + idx * regmatch_size;
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", off));     // prefill regmatch slot so missing backreferences expand empty
    }
}
