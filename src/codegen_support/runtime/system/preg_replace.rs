//! Purpose:
//! Emits the `__rt_preg_replace`, `__rt_preg_strip` runtime helper assembly for preg replace.
//! Keeps PHP builtin semantics, libc/syscall boundaries, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - Regex helpers preserve PHP PCRE-flavored inputs for PCRE2 and must preserve match array construction.
//! - Every exec searches the whole subject with `REG_STARTEND`, and each one after the
//!   first asks the shim for PCRE2's global continuation, like php-src's replace loop: an
//!   empty match retries at the same offset without an empty match there, the subject end
//!   is probed too, and no subject byte is skipped. Offsets are absolute, so `^`, `\b`
//!   and lookbehind see the original subject.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const PREG_REPLACE_NMATCH: usize = 100;

/// __rt_preg_replace: replace all regex matches in subject string.
/// Input:  x1=pattern ptr, x2=pattern len, x3=replacement ptr, x4=replacement len,
///         x5=subject ptr, x6=subject len, x7=replacement limit
/// Output: x1=result ptr, x2=result len, x3=replacement count
pub(crate) fn emit_preg_replace(emitter: &mut Emitter) {
    let cap = emitter.concat_capacity;
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_replace_linux_x86_64(emitter);
        return;
    }

    let handle_off = 0;
    let match_slot_count_off = handle_off + 8;
    let match_pairs_off = match_slot_count_off + 8;
    let match_pairs_size = 16 * PREG_REPLACE_NMATCH;
    let pattern_ptr_off = match_pairs_off + match_pairs_size;
    let pattern_len_off = pattern_ptr_off + 8;
    let replacement_ptr_off = pattern_len_off + 8;
    let replacement_len_off = replacement_ptr_off + 8;
    let subject_ptr_off = replacement_len_off + 8;
    let subject_len_off = subject_ptr_off + 8;
    let limit_off = subject_len_off + 8;
    let count_off = limit_off + 8;
    let flags_off = count_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_cstr_off = pattern_cstr_off + 8;
    let output_start_off = subject_cstr_off + 8;
    let output_write_off = output_start_off + 8;
    let current_pos_off = output_write_off + 8;
    let backref_consume_off = current_pos_off + 8;
    let output_end_off = backref_consume_off + 8;
    let subject_end_off = output_end_off + 8;
    let match_count_off = subject_end_off + 8;
    let stack_size = (match_count_off + 96 + 15) & !15;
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
    emitter.instruction(&format!("str x7, [sp, #{}]", limit_off));              // replacement limit
    emitter.instruction(&format!("str xzr, [sp, #{}]", count_off));             // initialize replacement count

    // -- strip delimiters from pattern --
    emitter.instruction("bl __rt_preg_strip");                                  // → x1, x2, x3=flags
    emitter.instruction("tbnz x3, #30, __rt_preg_replace_bad_pattern");         // PHP rejects this pattern before compiling it
    emitter.instruction(&format!("str x3, [sp, #{}]", flags_off));              // save flags

    // -- materialize the PCRE pattern as a C string --
    emitter.instruction("bl __rt_pcre_to_posix");                               // materialize PCRE pattern as a C string
    emitter.instruction(&format!("str x0, [sp, #{}]", pattern_cstr_off));       // save pattern C string

    // -- prepare locale state for regex helpers --
    super::emit_prepare_regex_locale(emitter);

    // -- compile regex --
    emitter.instruction(&format!("add x0, sp, #{}", handle_off));               // pass opaque-handle output storage
    emitter.instruction(&format!("ldr x1, [sp, #{}]", pattern_cstr_off));       // pass null-terminated pattern
    emitter.instruction(&format!("ldr x2, [sp, #{}]", flags_off));              // pass PCRE2 POSIX compile flags from delimiter parsing
    emitter.instruction(&format!("add x3, sp, #{}", match_slot_count_off));     // receive the compiled match-slot count
    emitter.bl_c("elephc_pcre2_v1_compile");                                    // compile without exposing PCRE2-owned layouts
    emitter.instruction("cbnz x0, __rt_preg_replace_fail");                     // fail → return original

    // -- null-terminate subject --
    emitter.instruction(&format!("ldr x1, [sp, #{}]", subject_ptr_off));        // subject ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", subject_len_off));        // subject len
    emitter.instruction("bl __rt_cstr2");                                       // → x0=subject C string
    emitter.instruction(&format!("str x0, [sp, #{}]", subject_cstr_off));       // save subject C string
    emitter.bl_c("strlen");                                                     // retain the established C-string subject boundary
    emitter.instruction(&format!("str x0, [sp, #{}]", subject_end_off));        // save the subject end offset for every exec range

    // -- set up output buffer in concat_buf --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // load current offset
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_concat_buf");
    emitter.instruction("add x11, x11, x10");                                   // output position
    emitter.instruction(&format!("str x11, [sp, #{}]", output_start_off));      // save output start
    emitter.instruction(&format!("str x11, [sp, #{}]", output_write_off));      // save output write pos
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_concat_buf"); // load the arena base
    crate::codegen_support::abi::emit_load_int_immediate(emitter, "x13", cap as i64); // load the shared scratch capacity
    emitter.instruction("add x12, x12, x13");                                   // compute the one-past-end arena address
    emitter.instruction(&format!("str x12, [sp, #{}]", output_end_off));        // save the output guard for every copy loop

    // -- the first unreplaced subject byte is the start of the subject --
    emitter.instruction(&format!("str xzr, [sp, #{}]", current_pos_off));       // previous match end offset = 0
    emitter.instruction(&format!("str xzr, [sp, #{}]", match_count_off));       // no exec has matched yet

    // -- replacement loop --
    emitter.label("__rt_preg_replace_loop");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", limit_off));              // reload replacement limit
    emitter.instruction("cbz x9, __rt_preg_replace_tail");                      // limit zero copies the remaining subject unchanged
    emitter.instruction(&format!("ldr x1, [sp, #{}]", current_pos_off));        // current pos

    emitter.instruction(&format!("ldr x0, [sp, #{}]", handle_off));             // pass compiled opaque handle
    emitter.instruction(&format!("ldr x1, [sp, #{}]", subject_cstr_off));       // pass the whole subject so offsets stay absolute
    emitter.instruction(&format!("mov x2, #{}", PREG_REPLACE_NMATCH));          // capture full match plus replacement backreference groups
    emitter.instruction(&format!("add x3, sp, #{}", match_pairs_off));          // receive fixed signed-64-bit offset pairs
    emitter.instruction(&format!("ldr x9, [sp, #{}]", current_pos_off));        // the search starts at the previous match end
    emitter.instruction("str x9, [x3]");                                        // publish the input range start
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_end_off));        // load the subject end offset
    emitter.instruction("str x9, [x3, #8]");                                    // publish the input range end
    super::preg_match_all::emit_global_iteration_flags(emitter, match_count_off);
    super::preg_error_state::emit_exec_call(emitter);                           // execute and initialize all requested pairs
    emitter.instruction("cbnz x0, __rt_preg_replace_tail");                     // no more matches, copy rest
    emitter.instruction(&format!("ldr x9, [sp, #{}]", match_count_off));        // load the match count
    emitter.instruction("add x9, x9, #1");                                      // later execs continue after this match
    emitter.instruction(&format!("str x9, [sp, #{}]", match_count_off));        // save the match count

    // -- copy the unmatched text between the previous match and this one --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", match_pairs_off));        // load full-match signed-64-bit start
    emitter.instruction(&format!("ldr x12, [sp, #{}]", current_pos_off));       // load the previous match end offset
    emitter.instruction("sub x9, x9, x12");                                     // unmatched prefix length = match start - previous end
    emitter.instruction(&format!("ldr x10, [sp, #{}]", subject_cstr_off));      // load the subject start
    emitter.instruction("add x10, x10, x12");                                   // the unmatched prefix starts at the previous match end
    emitter.instruction(&format!("ldr x11, [sp, #{}]", output_write_off));      // output write pos
    emitter.instruction(&format!("ldr x13, [sp, #{}]", output_end_off));        // reload the output guard
    emitter.instruction("cmp x11, x13");                                        // is the write cursor already outside the arena?
    emitter.instruction("b.hs __rt_preg_replace_overflow");                     // fail closed instead of writing past the arena
    emitter.instruction("sub x12, x13, x11");                                   // remaining bytes before the arena end
    emitter.instruction("cmp x9, x12");                                         // does the unmatched prefix still fit?
    emitter.instruction("b.hi __rt_preg_replace_overflow");                     // fail closed instead of copying past the arena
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
    emitter.instruction(&format!("ldr x14, [sp, #{}]", output_end_off));        // reload the output guard
    emitter.instruction("cmp x11, x14");                                        // is there room for one replacement byte?
    emitter.instruction("b.hs __rt_preg_replace_overflow");                     // fail closed instead of writing past the arena
    emitter.instruction("strb w13, [x11]");                                     // write literal replacement byte
    emitter.instruction("add x11, x11, #1");                                    // advance output
    emitter.instruction("add x12, x12, #1");                                    // consume one replacement byte
    emitter.instruction("b __rt_preg_replace_repl_copy");                       // continue

    emitter.label("__rt_preg_replace_backref_probe");
    emitter.instruction("add x14, x12, #1");                                    // index of potential group digit
    emitter.instruction("cmp x14, x2");                                         // replacement ended after marker ?
    emitter.instruction("b.ge __rt_preg_replace_repl_literal");                 // yes → keep marker literal
    emitter.instruction("ldrb w15, [x1, x14]");                                 // load potential group digit
    // -- `\\` and `\$` are escapes: php replaces the backslash with the byte after it, so a
    //    replacement written `'\\\\'` in PHP source produces ONE backslash (php_pcre_replace_impl).
    //    Symfony's OutputFormatter::escape() relies on it; without it every escaped `<` gained a
    //    second backslash and the console printed its style tags literally. --
    emitter.instruction("cmp w13, #92");                                        // is the marker a backslash?
    emitter.instruction("b.ne __rt_preg_replace_not_escape");                   // `$` never escapes
    emitter.instruction("cmp w15, #92");                                        // `\\` escapes a backslash
    emitter.instruction("b.eq __rt_preg_replace_escape");
    emitter.instruction("cmp w15, #36");                                        // `\$` escapes a dollar
    emitter.instruction("b.ne __rt_preg_replace_not_escape");
    emitter.label("__rt_preg_replace_escape");
    emitter.instruction(&format!("ldr x14, [sp, #{}]", output_end_off));        // reload the output guard
    emitter.instruction("cmp x11, x14");                                        // is there room for the escaped byte?
    emitter.instruction("b.hs __rt_preg_replace_overflow");                     // fail closed instead of writing past the arena
    emitter.instruction("strb w15, [x11]");                                     // write the escaped byte alone
    emitter.instruction("add x11, x11, #1");                                    // advance output
    emitter.instruction("add x12, x12, #2");                                    // consume the backslash and the escaped byte
    emitter.instruction("b __rt_preg_replace_repl_copy");                       // continue scanning
    emitter.label("__rt_preg_replace_not_escape");
    emitter.instruction("cmp w13, #36");                                        // only '$' takes the braced ${n} form
    emitter.instruction("b.ne __rt_preg_replace_backref_digit");                // a '\' marker needs a digit next
    emitter.instruction("cmp w15, #123");                                       // does '{' open a braced group number?
    emitter.instruction("b.eq __rt_preg_replace_backref_brace");                // parse ${n} or ${nn}
    emitter.label("__rt_preg_replace_backref_digit");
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
    emitter.instruction("b __rt_preg_replace_backref_parsed");                  // the group index and token length are settled

    // -- ${n} and ${nn}: '$', '{', one or two digits, '}' --
    emitter.label("__rt_preg_replace_backref_brace");
    emitter.instruction("add x17, x12, #2");                                    // index of the first braced digit
    emitter.instruction("cmp x17, x2");                                         // did the replacement end after '${'?
    emitter.instruction("b.ge __rt_preg_replace_repl_literal");                 // yes → keep the marker literal
    emitter.instruction("ldrb w15, [x1, x17]");                                 // load the first braced digit
    emitter.instruction("sub w15, w15, #48");                                   // convert ASCII digit to group index
    emitter.instruction("cmp w15, #9");                                         // is it 0..9 ?
    emitter.instruction("b.hi __rt_preg_replace_repl_literal");                 // no → keep the marker literal
    emitter.instruction("mov x14, x15");                                        // x14 = provisional group index
    emitter.instruction("mov x8, #4");                                          // ${n} consumes marker, brace, digit and closing brace
    emitter.instruction("add x17, x12, #3");                                    // index of '}' or a second digit
    emitter.instruction("cmp x17, x2");                                         // did the replacement end before it?
    emitter.instruction("b.ge __rt_preg_replace_repl_literal");                 // an unclosed brace stays literal
    emitter.instruction("ldrb w16, [x1, x17]");                                 // load the byte after the first digit
    emitter.instruction("cmp w16, #125");                                       // does '}' close a one-digit group?
    emitter.instruction("b.eq __rt_preg_replace_backref_parsed");               // ${n} is complete
    emitter.instruction("sub w16, w16, #48");                                   // convert the second ASCII digit
    emitter.instruction("cmp w16, #9");                                         // is it 0..9 ?
    emitter.instruction("b.hi __rt_preg_replace_repl_literal");                 // anything else stays literal
    emitter.instruction("mov x17, #10");                                        // prepare decimal multiplier for two-digit group ids
    emitter.instruction("madd x14, x14, x17, x16");                             // group index = first_digit * 10 + second_digit
    emitter.instruction("add x17, x12, #4");                                    // index of the closing brace after two digits
    emitter.instruction("cmp x17, x2");                                         // did the replacement end before it?
    emitter.instruction("b.ge __rt_preg_replace_repl_literal");                 // an unclosed brace stays literal
    emitter.instruction("ldrb w16, [x1, x17]");                                 // load the byte after the second digit
    emitter.instruction("cmp w16, #125");                                       // does '}' close the two-digit group?
    emitter.instruction("b.ne __rt_preg_replace_repl_literal");                 // a third digit or other byte stays literal
    emitter.instruction("mov x8, #5");                                          // ${nn} consumes marker, brace, two digits and closing brace
    emitter.label("__rt_preg_replace_backref_parsed");
    emitter.instruction(&format!("str x8, [sp, #{}]", backref_consume_off));    // save how many replacement bytes this backreference consumed
    emitter.instruction("lsl x14, x14, #4");                                    // scale group index by the fixed 16-byte pair stride
    emitter.instruction(&format!("add x14, x14, #{}", match_pairs_off));        // address the selected offset pair in the frame
    emitter.instruction("ldr x15, [sp, x14]");                                  // load signed-64-bit capture start
    emitter.instruction("add x14, x14, #8");                                    // address the capture end field
    emitter.instruction("ldr x16, [sp, x14]");                                  // load signed-64-bit capture end
    emitter.instruction("cmp x15, #0");                                         // capture was matched ?
    emitter.instruction("b.lt __rt_preg_replace_backref_consume");              // unmatched captures expand to an empty string
    emitter.instruction("sub x16, x16, x15");                                   // capture length = rm_eo - rm_so
    emitter.instruction(&format!("ldr x17, [sp, #{}]", subject_cstr_off));      // reload the subject start
    emitter.instruction("add x17, x17, x15");                                   // capture source pointer = subject + absolute capture start
    emitter.instruction("mov x9, #0");                                          // capture copy index
    emitter.instruction(&format!("ldr x14, [sp, #{}]", output_end_off));        // reload the output guard
    emitter.instruction("sub x14, x14, x11");                                   // remaining bytes before the arena end
    emitter.instruction("cmp x16, x14");                                        // does the capture still fit?
    emitter.instruction("b.hi __rt_preg_replace_overflow");                     // fail closed instead of copying past the arena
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

    // -- advance past match --
    emitter.label("__rt_preg_replace_advance");
    emitter.instruction(&format!("str x11, [sp, #{}]", output_write_off));      // save output write pos
    emitter.instruction(&format!("ldr x9, [sp, #{}]", count_off));              // reload completed replacement count
    emitter.instruction("add x9, x9, #1");                                      // count this completed replacement
    emitter.instruction(&format!("str x9, [sp, #{}]", count_off));              // publish updated replacement count
    emitter.instruction(&format!("ldr x9, [sp, #{}]", limit_off));              // reload replacement limit
    emitter.instruction("cmp x9, #0");                                          // negative limits remain unlimited
    emitter.instruction("b.le __rt_preg_replace_limit_ready");                  // keep unlimited limit unchanged
    emitter.instruction("sub x9, x9, #1");                                      // consume one allowed replacement
    emitter.instruction(&format!("str x9, [sp, #{}]", limit_off));              // save remaining replacement limit
    emitter.label("__rt_preg_replace_limit_ready");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", match_pairs_off + 8));    // load full-match signed-64-bit end
    emitter.instruction(&format!("str x9, [sp, #{}]", current_pos_off));        // unreplaced text resumes at the match end
    emitter.instruction("b __rt_preg_replace_loop");                            // PCRE2 picks the next offset, retrying after an empty match

    // -- copy remaining text after last match --
    emitter.label("__rt_preg_replace_tail");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", subject_cstr_off));      // load the subject start
    emitter.instruction(&format!("ldr x9, [sp, #{}]", current_pos_off));        // load the previous match end offset
    emitter.instruction("add x10, x10, x9");                                    // the tail starts at the previous match end
    emitter.instruction(&format!("ldr x11, [sp, #{}]", output_write_off));      // output write pos
    emitter.label("__rt_preg_replace_tail_loop");
    emitter.instruction(&format!("ldr x13, [sp, #{}]", output_end_off));        // reload the output guard
    emitter.instruction("cmp x11, x13");                                        // is there room for one tail byte?
    emitter.instruction("b.hs __rt_preg_replace_overflow");                     // fail closed instead of writing past the arena
    emitter.instruction("ldrb w9, [x10]");                                      // load byte
    emitter.instruction("cbz w9, __rt_preg_replace_done");                      // null terminator = done
    emitter.instruction("strb w9, [x11]");                                      // write byte
    emitter.instruction("add x10, x10, #1");                                    // advance source
    emitter.instruction("add x11, x11, #1");                                    // advance output
    emitter.instruction("b __rt_preg_replace_tail_loop");                       // continue

    emitter.label("__rt_preg_replace_done");
    emitter.instruction(&format!("str x11, [sp, #{}]", output_write_off));      // save final write pos
    // -- free regex --
    emitter.instruction(&format!("ldr x0, [sp, #{}]", handle_off));             // reload compiled opaque handle
    emitter.bl_c("elephc_pcre2_v1_free");                                       // release compiled regex resources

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

    // -- oversized result: fail closed instead of overwriting adjacent BSS --
    emitter.label("__rt_preg_replace_overflow");
    emitter.instruction("b __rt_concat_overflow");                              // report the oversized result and terminate

    // -- the removed /e modifier is rejected like a failed compile --
    emitter.label("__rt_preg_replace_bad_pattern");
    emitter.instruction("b __rt_preg_replace_fail");                            // same failure path as a pattern PCRE2 cannot compile

    // -- failure: the subject, unchanged, but as a COPY in concat scratch like every other --
    // -- result: returning the subject itself made the result alias an argument, so the --
    // -- caller could never release a subject it owned for the call --
    emitter.label("__rt_preg_replace_fail");
    abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // current concat-buffer offset
    abi::emit_symbol_address(emitter, "x11", "_concat_buf");
    emitter.instruction("add x11, x11, x10");                                   // x11 = where the copy starts
    emitter.instruction(&format!("ldr x13, [sp, #{}]", subject_ptr_off));       // subject bytes
    emitter.instruction(&format!("ldr x14, [sp, #{}]", subject_len_off));       // subject length
    abi::emit_load_int_immediate(emitter, "x12", cap as i64);                   // load the shared scratch capacity
    emitter.instruction("cmp x10, x12");                                        // is the concat offset already outside the arena?
    emitter.instruction("b.hi __rt_preg_replace_overflow");                     // fail closed instead of copying past the arena
    emitter.instruction("sub x12, x12, x10");                                   // remaining bytes before the arena end
    emitter.instruction("cmp x14, x12");                                        // does the subject copy still fit?
    emitter.instruction("b.hi __rt_preg_replace_overflow");                     // fail closed instead of copying past the arena
    emitter.instruction("mov x12, #0");                                         // copy index
    emitter.label("__rt_preg_replace_fail_copy");
    emitter.instruction("cmp x12, x14");                                        // every subject byte copied?
    emitter.instruction("b.hs __rt_preg_replace_fail_copied");
    emitter.instruction("ldrb w15, [x13, x12]");                                // load one subject byte
    emitter.instruction("strb w15, [x11, x12]");                                // append it to the scratch result
    emitter.instruction("add x12, x12, #1");
    emitter.instruction("b __rt_preg_replace_fail_copy");
    emitter.label("__rt_preg_replace_fail_copied");
    emitter.instruction("add x10, x10, x14");                                   // the copy now belongs to the concat buffer
    emitter.instruction("str x10, [x9]");                                       // publish the advanced concat offset
    emitter.instruction("mov x1, x11");                                         // result pointer
    emitter.instruction("mov x2, x14");                                         // result length

    emitter.label("__rt_preg_replace_ret");
    emitter.instruction(&format!("ldr x3, [sp, #{}]", count_off));              // return completed replacement count beside string result
    emitter.instruction(&format!("add x9, sp, #{}", save_off));                 // compute save-slot address beyond ARM64 pair-load range
    emitter.instruction("ldp x29, x30, [x9]");                                  // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller
}

/// x86_64 Linux-specific implementation of `__rt_preg_replace`.
///
/// Inputs (System V AMD64 ABI): rdi=pattern ptr, rsi=pattern len,
///   rdx=replacement ptr, rcx=replacement len, r8=subject ptr, r9=subject len;
///   the internal helper convention carries the replacement limit in r10.
/// Outputs: rax=result ptr, rdx=result len, rcx=replacement count
///
/// An invalid pattern or a compile failure returns PHP null.
/// Handles backreference expansion (`$0`..`$99`, `${0}`..`${99}`, `\0`..`\99`) in replacement strings.
/// Uses the concat scratch buffer for output and updates `_concat_off` accordingly.
fn emit_preg_replace_linux_x86_64(emitter: &mut Emitter) {
    let cap = emitter.concat_capacity;
    let handle_off = 0;
    let match_slot_count_off = handle_off + 8;
    let match_pairs_off = match_slot_count_off + 8;
    let match_pairs_size = 16 * PREG_REPLACE_NMATCH;
    let pattern_ptr_off = match_pairs_off + match_pairs_size;
    let pattern_len_off = pattern_ptr_off + 8;
    let replacement_ptr_off = pattern_len_off + 8;
    let replacement_len_off = replacement_ptr_off + 8;
    let subject_ptr_off = replacement_len_off + 8;
    let subject_len_off = subject_ptr_off + 8;
    let limit_off = subject_len_off + 8;
    let count_off = limit_off + 8;
    let flags_off = count_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_cstr_off = pattern_cstr_off + 8;
    let output_start_off = subject_cstr_off + 8;
    let output_write_off = output_start_off + 8;
    let current_pos_off = output_write_off + 8;
    let backref_consume_off = current_pos_off + 8;
    let output_end_off = backref_consume_off + 8;
    let subject_end_off = output_end_off + 8;
    let match_count_off = subject_end_off + 8;
    let stack_size = (match_count_off + 16 + 15) & !15;
    emitter.blank();
    emitter.comment("--- runtime: preg_replace ---");
    emitter.label_global("__rt_preg_replace");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving regex-replace scratch storage
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the regex object, regmatch buffer, and replace spill slots
    emitter.instruction(&format!("sub rsp, {}", stack_size));                   // reserve aligned local storage for the handle, fixed pairs, and replacement state
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdi", pattern_ptr_off)); // preserve the elephc pattern pointer across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rsi", pattern_len_off)); // preserve the elephc pattern length across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", replacement_ptr_off)); // preserve the elephc replacement pointer across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", replacement_len_off)); // preserve the elephc replacement length across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r8", subject_ptr_off)); // preserve the elephc subject pointer across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", subject_len_off)); // preserve the elephc subject length across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", limit_off));  // preserve the caller-provided replacement limit
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", count_off));    // initialize completed replacement count
    emitter.instruction("mov rax, rdi");                                        // move the elephc pattern pointer into the delimiter-strip helper input register
    emitter.instruction("mov rdx, rsi");                                        // move the elephc pattern length into the delimiter-strip helper input register
    emitter.instruction("call __rt_preg_strip");                                // strip delimiters and gather supported regex flags from the pattern literal
    emitter.instruction("bt rcx, 30");                                          // did delimiter parsing reject the pattern?
    emitter.instruction("jc __rt_preg_replace_bad_pattern_linux_x86_64");       // PHP rejects this pattern before compiling it
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", flags_off));  // preserve the delimiter-strip helper flags for the later regcomp() call
    emitter.instruction("call __rt_pcre_to_posix");                             // materialize PCRE pattern as a null-terminated C string
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", pattern_cstr_off)); // preserve the null-terminated PCRE pattern C string across compilation and replacement
    super::emit_prepare_regex_locale(emitter);
    emitter.instruction(&format!("lea rdi, [rsp + {}]", handle_off));           // pass opaque-handle output storage
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", pattern_cstr_off)); // pass the null-terminated PCRE pattern C string as the second regcomp() argument
    emitter.instruction(&format!("mov edx, DWORD PTR [rsp + {}]", flags_off));  // pass PCRE2 POSIX compile flags from delimiter parsing
    emitter.instruction(&format!("lea rcx, [rsp + {}]", match_slot_count_off)); // receive the compiled match-slot count
    emitter.bl_c("elephc_pcre2_v1_compile");                                    // compile without exposing PCRE2-owned layouts
    emitter.instruction("test eax, eax");                                       // did regcomp() succeed and produce a compiled regex object?
    emitter.instruction("jnz __rt_preg_replace_fail_linux_x86_64");             // failed regex compilation maps to returning the original subject unchanged
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", subject_ptr_off)); // reload the elephc subject pointer before null-terminating it in the secondary scratch buffer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // reload the elephc subject length before null-terminating it in the secondary scratch buffer
    emitter.instruction("call __rt_cstr2");                                     // materialize a null-terminated subject C string for repeated PCRE2 regex execution probes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subject_cstr_off)); // preserve the subject C string pointer across the full replacement loop
    emitter.instruction("mov rdi, rax");                                        // pass the subject C string to strlen
    emitter.bl_c("strlen");                                                     // retain the established C-string subject boundary
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subject_end_off)); // save the subject end offset for every exec range
    abi::emit_symbol_address(emitter, "r10", "_concat_off");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load the current concat scratch-buffer offset before appending the replacement output
    abi::emit_symbol_address(emitter, "rax", "_concat_buf");
    emitter.instruction("add rax, r11");                                        // compute the first free byte inside the concat scratch buffer for the replacement output
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", output_start_off)); // preserve the start of the replacement output string inside the concat scratch buffer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", output_write_off)); // initialize the replacement output write cursor from the output start pointer
    abi::emit_symbol_address(emitter, "rax", "_concat_buf");                    // load the arena base instead of the already-offset output cursor
    abi::emit_load_int_immediate(emitter, "r10", cap as i64);                   // load the shared scratch capacity
    emitter.instruction("add rax, r10");                                        // compute the one-past-end arena address
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", output_end_off)); // save the output guard for every copy loop
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", current_pos_off)); // previous match end offset = 0
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", match_count_off)); // no exec has matched yet

    emitter.label("__rt_preg_replace_loop_linux_x86_64");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {}], 0", limit_off));    // check whether the caller allowed another replacement
    emitter.instruction("je __rt_preg_replace_tail_linux_x86_64");              // limit zero copies the remaining subject unchanged
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", current_pos_off)); // reload the current subject C-string cursor before the next regexec() probe
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", handle_off)); // pass compiled opaque handle
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", subject_cstr_off)); // pass the whole subject so offsets stay absolute
    emitter.instruction(&format!("mov edx, {}", PREG_REPLACE_NMATCH));          // capture full match plus replacement backreference groups
    emitter.instruction(&format!("lea rcx, [rsp + {}]", match_pairs_off));      // receive fixed signed-64-bit offset pairs
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", current_pos_off)); // the search starts at the previous match end
    emitter.instruction("mov QWORD PTR [rcx], r9");                             // publish the input range start
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", subject_end_off)); // load the subject end offset
    emitter.instruction("mov QWORD PTR [rcx + 8], r9");                         // publish the input range end
    super::preg_match_all::emit_global_iteration_flags(emitter, match_count_off);
    super::preg_error_state::emit_exec_call(emitter);                           // execute and initialize all requested pairs
    emitter.instruction("test eax, eax");                                       // did the exec find another match?
    emitter.instruction("jnz __rt_preg_replace_tail_linux_x86_64");             // copy the remaining subject tail once no further match exists
    emitter.instruction(&format!("add QWORD PTR [rsp + {}], 1", match_count_off)); // later execs continue after this match
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", match_pairs_off)); // load full-match signed-64-bit start
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", current_pos_off)); // load the previous match end offset
    emitter.instruction("sub r9, rax");                                         // unmatched prefix length = match start - previous end
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", subject_cstr_off)); // load the subject start
    emitter.instruction("add r10, rax");                                        // the unmatched prefix starts at the previous match end
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", output_write_off)); // reload the current replacement output write cursor before appending bytes
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", output_end_off)); // reload the output guard
    emitter.instruction("cmp r11, rax");                                        // is the write cursor already outside the arena?
    emitter.instruction("jae __rt_preg_replace_overflow_linux_x86_64");         // fail closed instead of writing past the arena
    emitter.instruction("mov rcx, rax");                                        // remaining bytes before the arena end
    emitter.instruction("sub rcx, r11");                                        // remaining = end - write cursor
    emitter.instruction("cmp r9, rcx");                                         // does the unmatched prefix still fit?
    emitter.instruction("ja __rt_preg_replace_overflow_linux_x86_64");          // fail closed instead of copying past the arena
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
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", output_end_off)); // reload the output guard
    emitter.instruction("cmp r11, r9");                                         // is there room for one replacement byte?
    emitter.instruction("jae __rt_preg_replace_overflow_linux_x86_64");         // fail closed instead of writing past the arena
    emitter.instruction("mov BYTE PTR [r11], r8b");                             // append a literal replacement byte into the output buffer
    emitter.instruction("add r11, 1");                                          // advance the replacement output write cursor after appending one byte
    emitter.instruction("add rcx, 1");                                          // consume one replacement byte
    emitter.instruction("jmp __rt_preg_replace_repl_copy_linux_x86_64");        // continue scanning the replacement string

    emitter.label("__rt_preg_replace_backref_probe_linux_x86_64");
    emitter.instruction("lea r10, [rcx + 1]");                                  // index of potential group digit after the marker
    emitter.instruction("cmp r10, rdx");                                        // replacement ended after marker ?
    emitter.instruction("jge __rt_preg_replace_repl_literal_linux_x86_64");     // yes → keep marker literal
    emitter.instruction("movzx r9d, BYTE PTR [rax + r10]");                     // load potential group digit
    // -- `\\` and `\$` are escapes; see the AArch64 variant --
    emitter.instruction("cmp r8b, 92");                                         // is the marker a backslash?
    emitter.instruction("jne __rt_preg_replace_not_escape_linux_x86_64");       // `$` never escapes
    emitter.instruction("cmp r9d, 92");                                         // `\\` escapes a backslash
    emitter.instruction("je __rt_preg_replace_escape_linux_x86_64");
    emitter.instruction("cmp r9d, 36");                                         // `\$` escapes a dollar
    emitter.instruction("jne __rt_preg_replace_not_escape_linux_x86_64");
    emitter.label("__rt_preg_replace_escape_linux_x86_64");
    emitter.instruction(&format!("cmp r11, QWORD PTR [rsp + {}]", output_end_off)); // is there room for the escaped byte?
    emitter.instruction("jae __rt_preg_replace_overflow_linux_x86_64");         // fail closed instead of writing past the arena
    emitter.instruction("mov BYTE PTR [r11], r9b");                             // write the escaped byte alone
    emitter.instruction("add r11, 1");                                          // advance output
    emitter.instruction("add rcx, 2");                                          // consume the backslash and the escaped byte
    emitter.instruction("jmp __rt_preg_replace_repl_copy_linux_x86_64");        // continue scanning
    emitter.label("__rt_preg_replace_not_escape_linux_x86_64");
    emitter.instruction("cmp r8b, 36");                                         // only '$' takes the braced ${n} form
    emitter.instruction("jne __rt_preg_replace_backref_digit_linux_x86_64");    // a '\' marker needs a digit next
    emitter.instruction("cmp r9d, 123");                                        // does '{' open a braced group number?
    emitter.instruction("je __rt_preg_replace_backref_brace_linux_x86_64");     // parse ${n} or ${nn}
    emitter.label("__rt_preg_replace_backref_digit_linux_x86_64");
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
    emitter.instruction("jmp __rt_preg_replace_backref_parsed_linux_x86_64");   // the group index and token length are settled

    // -- ${n} and ${nn}: '$', '{', one or two digits, '}' --
    emitter.label("__rt_preg_replace_backref_brace_linux_x86_64");
    emitter.instruction("lea r13, [rcx + 2]");                                  // index of the first braced digit
    emitter.instruction("cmp r13, rdx");                                        // did the replacement end after '${'?
    emitter.instruction("jge __rt_preg_replace_repl_literal_linux_x86_64");     // yes → keep the marker literal
    emitter.instruction("movzx r9d, BYTE PTR [rax + r13]");                     // load the first braced digit
    emitter.instruction("sub r9d, 48");                                         // convert ASCII digit to group index
    emitter.instruction("cmp r9d, 9");                                          // is it 0..9 ?
    emitter.instruction("ja __rt_preg_replace_repl_literal_linux_x86_64");      // no → keep the marker literal
    emitter.instruction("mov r10, r9");                                         // r10 = provisional group index
    emitter.instruction("lea r13, [rcx + 3]");                                  // index of '}' or a second digit
    emitter.instruction("cmp r13, rdx");                                        // did the replacement end before it?
    emitter.instruction("jge __rt_preg_replace_repl_literal_linux_x86_64");     // an unclosed brace stays literal
    emitter.instruction("movzx r12d, BYTE PTR [rax + r13]");                    // load the byte after the first digit
    emitter.instruction("cmp r12d, 125");                                       // does '}' close a one-digit group?
    emitter.instruction("je __rt_preg_replace_backref_brace_one_linux_x86_64"); // ${n} is complete
    emitter.instruction("sub r12d, 48");                                        // convert the second ASCII digit
    emitter.instruction("cmp r12d, 9");                                         // is it 0..9 ?
    emitter.instruction("ja __rt_preg_replace_repl_literal_linux_x86_64");      // anything else stays literal
    emitter.instruction("imul r10, r10, 10");                                   // shift first digit into the tens place
    emitter.instruction("add r10, r12");                                        // group index = first_digit * 10 + second_digit
    emitter.instruction("lea r13, [rcx + 4]");                                  // index of the closing brace after two digits
    emitter.instruction("cmp r13, rdx");                                        // did the replacement end before it?
    emitter.instruction("jge __rt_preg_replace_repl_literal_linux_x86_64");     // an unclosed brace stays literal
    emitter.instruction("movzx r12d, BYTE PTR [rax + r13]");                    // load the byte after the second digit
    emitter.instruction("cmp r12d, 125");                                       // does '}' close the two-digit group?
    emitter.instruction("jne __rt_preg_replace_repl_literal_linux_x86_64");     // a third digit or other byte stays literal
    emitter.instruction("mov r12, 5");                                          // ${nn} consumes marker, brace, two digits and closing brace
    emitter.instruction("jmp __rt_preg_replace_backref_parsed_linux_x86_64");   // the two-digit braced group is settled
    emitter.label("__rt_preg_replace_backref_brace_one_linux_x86_64");
    emitter.instruction("mov r12, 4");                                          // ${n} consumes marker, brace, digit and closing brace
    emitter.label("__rt_preg_replace_backref_parsed_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r12", backref_consume_off)); // save how many replacement bytes this backreference consumed
    emitter.instruction("shl r10, 4");                                          // scale group index by the fixed 16-byte pair stride
    emitter.instruction(&format!("add r10, {}", match_pairs_off));              // address the selected offset pair in the frame
    emitter.instruction("mov rsi, QWORD PTR [rsp + r10]");                      // load signed-64-bit capture start
    emitter.instruction("mov rdi, QWORD PTR [rsp + r10 + 8]");                  // load signed-64-bit capture end
    emitter.instruction("cmp rsi, 0");                                          // capture was matched ?
    emitter.instruction("jl __rt_preg_replace_backref_consume_linux_x86_64");   // unmatched captures expand to an empty string
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", subject_cstr_off)); // reload the subject start
    emitter.instruction("add r10, rsi");                                        // capture source pointer = subject + absolute capture start
    emitter.instruction("sub rdi, rsi");                                        // capture length = rm_eo - rm_so
    emitter.instruction("xor esi, esi");                                        // capture copy index = 0
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", output_end_off)); // reload the output guard
    emitter.instruction("sub r9, r11");                                         // remaining bytes before the arena end
    emitter.instruction("cmp rdi, r9");                                         // does the capture still fit?
    emitter.instruction("ja __rt_preg_replace_overflow_linux_x86_64");          // fail closed instead of copying past the arena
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
    emitter.instruction(&format!("add QWORD PTR [rsp + {}], 1", count_off));    // count the completed replacement
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {}], 0", limit_off));    // negative replacement limits remain unlimited
    emitter.instruction("jle __rt_preg_replace_limit_ready_linux_x86_64");      // keep an unlimited limit unchanged
    emitter.instruction(&format!("sub QWORD PTR [rsp + {}], 1", limit_off));    // consume one allowed replacement
    emitter.label("__rt_preg_replace_limit_ready_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", match_pairs_off + 8)); // load full-match signed-64-bit end
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", current_pos_off)); // unreplaced text resumes at the match end
    emitter.instruction("jmp __rt_preg_replace_loop_linux_x86_64");             // PCRE2 picks the next offset, retrying after an empty match

    emitter.label("__rt_preg_replace_tail_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", subject_cstr_off)); // load the subject start
    emitter.instruction(&format!("add r10, QWORD PTR [rsp + {}]", current_pos_off)); // the tail starts at the previous match end
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", output_write_off)); // reload the replacement output write cursor before appending the unmatched tail

    emitter.label("__rt_preg_replace_tail_loop_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", output_end_off)); // reload the output guard
    emitter.instruction("cmp r11, r9");                                         // is there room for one tail byte?
    emitter.instruction("jae __rt_preg_replace_overflow_linux_x86_64");         // fail closed instead of writing past the arena
    emitter.instruction("mov r8b, BYTE PTR [r10]");                             // load the next unmatched tail byte from the current subject cursor
    emitter.instruction("test r8b, r8b");                                       // stop once the tail copy reaches the subject's trailing null terminator
    emitter.instruction("jz __rt_preg_replace_done_linux_x86_64");              // finish replacement after copying the final unmatched tail byte
    emitter.instruction("mov BYTE PTR [r11], r8b");                             // append the unmatched tail byte into the replacement output buffer
    emitter.instruction("add r10, 1");                                          // advance the current subject cursor to the next tail byte
    emitter.instruction("add r11, 1");                                          // advance the replacement output write cursor after appending one tail byte
    emitter.instruction("jmp __rt_preg_replace_tail_loop_linux_x86_64");        // continue copying the unmatched tail bytes after the final regex match

    emitter.label("__rt_preg_replace_done_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r11", output_write_off)); // preserve the final replacement output write cursor before finalizing the string result
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", handle_off)); // reload compiled opaque handle
    emitter.bl_c("elephc_pcre2_v1_free");                                       // release compiled regex resources before returning the replacement result
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", output_start_off)); // reload the replacement output start pointer from the concat scratch buffer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", output_write_off)); // reload the final replacement output write cursor before computing the string length
    emitter.instruction("sub rdx, rax");                                        // compute the replacement output length from the output start and final write cursor
    abi::emit_symbol_address(emitter, "r9", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // reload the concat scratch-buffer offset before reserving the emitted replacement bytes
    emitter.instruction("add r10, rdx");                                        // extend the concat scratch-buffer offset by the length of the replacement result
    emitter.instruction("mov QWORD PTR [r9], r10");                             // publish the updated concat scratch-buffer offset for later string-producing helpers
    emitter.instruction("jmp __rt_preg_replace_ret_linux_x86_64");              // share the common epilogue after materializing the replacement string result

    emitter.label("__rt_preg_replace_overflow_linux_x86_64");
    emitter.instruction("jmp __rt_concat_overflow");                            // report the oversized result and terminate

    // -- the removed /e modifier is rejected like a failed compile --
    emitter.label("__rt_preg_replace_bad_pattern_linux_x86_64");
    emitter.instruction("jmp __rt_preg_replace_fail_linux_x86_64");             // same failure path as a pattern PCRE2 cannot compile

    // A failed call returns the subject unchanged, as a COPY in concat scratch: returning the
    // subject itself made the result alias an argument the caller then could not release.
    emitter.label("__rt_preg_replace_fail_linux_x86_64");
    abi::emit_symbol_address(emitter, "r9", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // current concat-buffer offset
    abi::emit_symbol_address(emitter, "r11", "_concat_buf");
    emitter.instruction("add r11, r10");                                        // r11 = where the copy starts
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", subject_ptr_off)); // subject bytes
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // subject length, also the result length
    abi::emit_load_int_immediate(emitter, "rax", cap as i64);                   // load the shared scratch capacity
    emitter.instruction("cmp r10, rax");                                        // is the concat offset already outside the arena?
    emitter.instruction("ja __rt_preg_replace_overflow_linux_x86_64");          // fail closed instead of copying past the arena
    emitter.instruction("sub rax, r10");                                        // remaining bytes before the arena end
    emitter.instruction("cmp rdx, rax");                                        // does the subject copy still fit?
    emitter.instruction("ja __rt_preg_replace_overflow_linux_x86_64");          // fail closed instead of copying past the arena
    emitter.instruction("xor r8d, r8d");                                        // copy index
    emitter.label("__rt_preg_replace_fail_copy_linux_x86_64");
    emitter.instruction("cmp r8, rdx");                                         // every subject byte copied?
    emitter.instruction("jae __rt_preg_replace_fail_copied_linux_x86_64");
    emitter.instruction("movzx eax, BYTE PTR [rsi + r8]");                      // load one subject byte
    emitter.instruction("mov BYTE PTR [r11 + r8], al");                         // append it to the scratch result
    emitter.instruction("add r8, 1");
    emitter.instruction("jmp __rt_preg_replace_fail_copy_linux_x86_64");
    emitter.label("__rt_preg_replace_fail_copied_linux_x86_64");
    emitter.instruction("add r10, rdx");                                        // the copy now belongs to the concat buffer
    emitter.instruction("mov QWORD PTR [r9], r10");                             // publish the advanced concat offset
    emitter.instruction("mov rax, r11");                                        // result pointer

    emitter.label("__rt_preg_replace_ret_linux_x86_64");
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", count_off));  // return completed replacement count beside string result
    emitter.instruction(&format!("add rsp, {}", stack_size));                   // release the opaque-handle, fixed-pair, and replacement spill storage
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the regex-replace helper completes
    emitter.instruction("ret");                                                 // return the preg_replace() string result in rax/rdx
}
