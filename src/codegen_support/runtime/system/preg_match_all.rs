//! Purpose:
//! Emits the `__rt_preg_match_all`, `__rt_preg_strip` runtime helper assembly for preg match all.
//! Keeps PHP builtin semantics, libc/syscall boundaries, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - Regex helpers preserve PHP PCRE-flavored inputs for PCRE2 and must preserve match array construction.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// __rt_preg_match_all: count all non-overlapping matches of regex in subject.
/// Input:  x1=pattern ptr, x2=pattern len, x3=subject ptr, x4=subject len
/// Output: x0=match count
pub(crate) fn emit_preg_match_all(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_match_all_linux_x86_64(emitter);
        return;
    }

    let regex_t_size = emitter.platform.regex_t_size();
    let regmatch_off = regex_t_size;
    let pattern_ptr_off = regmatch_off + emitter.platform.regmatch_t_size();
    let pattern_len_off = pattern_ptr_off + 8;
    let subject_ptr_off = pattern_len_off + 8;
    let subject_len_off = subject_ptr_off + 8;
    let flags_off = subject_len_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_cstr_off = pattern_cstr_off + 8;
    let stripped_ptr_off = pattern_cstr_off;
    let stripped_len_off = subject_cstr_off;
    let match_count_off = subject_cstr_off + 8;
    let current_pos_off = match_count_off + 8;
    let remaining_off = current_pos_off + 8;
    let stack_size = (current_pos_off + 48 + 15) & !15;
    let save_off = stack_size - 16;

    emitter.blank();
    emitter.comment("--- runtime: preg_match_all ---");
    emitter.label_global("__rt_preg_match_all");

    // -- set up stack frame --
    emitter.instruction(&format!("sub sp, sp, #{}", stack_size));               // allocate preg_match_all stack frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", save_off));         // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_off));                // set new frame pointer

    // -- save inputs --
    emitter.instruction(&format!("str x1, [sp, #{}]", pattern_ptr_off));        // save pattern ptr
    emitter.instruction(&format!("str x2, [sp, #{}]", pattern_len_off));        // save pattern len
    emitter.instruction(&format!("str x3, [sp, #{}]", subject_ptr_off));        // save subject ptr
    emitter.instruction(&format!("str x4, [sp, #{}]", subject_len_off));        // save subject len

    // -- strip delimiters --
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
    emitter.instruction("cbnz x0, __rt_preg_match_all_fail");                   // fail

    // -- count matches loop over the length-explicit subject --
    emitter.instruction(&format!("str xzr, [sp, #{}]", match_count_off));       // match count = 0
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_ptr_off));        // current position = subject start
    emitter.instruction(&format!("str x9, [sp, #{}]", current_pos_off));        // save current pos
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_len_off));        // remaining = full subject length
    emitter.instruction(&format!("str x9, [sp, #{}]", remaining_off));          // save remaining length

    emitter.label("__rt_preg_match_all_loop");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // reload the cursor before every match attempt
    emitter.instruction(&format!("ldr x7, [sp, #{}]", subject_ptr_off));        // load the subject base
    emitter.instruction("sub x9, x10, x7");                                     // compute the absolute cursor offset
    emitter.instruction(&format!("ldr x10, [sp, #{}]", subject_len_off));       // load the full subject length
    emitter.instruction("cmp x9, x10");                                         // reject cursors beyond the subject end
    emitter.instruction("b.gt __rt_preg_match_all_done");                       // stop before an out-of-bounds regexec call
    emitter.instruction("sub x2, x10, x9");                                     // recompute the exact remaining byte count
    emitter.instruction(&format!("str x2, [sp, #{}]", remaining_off));          // replace any stale remaining length
    emitter.instruction("mov x0, sp");                                          // regex_t
    emitter.instruction(&format!("ldr x1, [sp, #{}]", current_pos_off));        // current subject cursor
    emitter.instruction(&format!("ldr x2, [sp, #{}]", remaining_off));          // remaining subject length
    emitter.instruction("mov x3, #1");                                          // nmatch = 1
    emitter.instruction(&format!("add x4, sp, #{}", regmatch_off));             // regmatch_t buffer
    emitter.instruction("mov x5, #0");                                          // eflags = 0
    emitter.bl_c("pcre2_regexec_len");                                          // execute
    emitter.instruction("cbnz x0, __rt_preg_match_all_done");                   // no more matches

    // -- found a match, increment count --
    emitter.label("__rt_preg_match_all_record");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", match_count_off));        // load count
    emitter.instruction("add x9, x9, #1");                                      // increment
    emitter.instruction(&format!("str x9, [sp, #{}]", match_count_off));        // save count

    // -- advance past this match with php-src's empty-match /g protocol --
    emitter.instruction(&emitter.platform.regoff_load_instr("x14", "sp", regmatch_off)); // load rm_so
    emitter.instruction(&emitter.platform.regoff_load_instr("x11", "sp", regmatch_off + emitter.platform.regmatch_rm_eo_offset())); // load rm_eo with the native regoff_t width
    emitter.instruction("cmp x11, x14");                                        // empty match (rm_eo == rm_so)?
    emitter.instruction("b.ne __rt_preg_match_all_nonempty");                   // non-empty match advances to rm_eo
    // -- empty match: move to the match end and retry there with NOTEMPTY_ATSTART|ANCHORED --
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // current cursor
    emitter.instruction("add x10, x10, x11");                                   // empty-match end position = cursor + rm_eo
    emitter.instruction(&format!("str x10, [sp, #{}]", current_pos_off));       // cursor moves to the match end
    emitter.instruction(&format!("ldr x7, [sp, #{}]", subject_ptr_off));        // subject base
    emitter.instruction("sub x9, x10, x7");                                     // retry offset relative to the subject
    emitter.instruction(&format!("ldr x2, [sp, #{}]", subject_len_off));        // subject length
    emitter.instruction("sub x2, x2, x9");                                      // remaining bytes from the retry position
    emitter.instruction("mov x0, sp");                                          // regex_t
    emitter.instruction("mov x1, x10");                                         // retry at the match end position
    emitter.instruction("mov x3, #1");                                          // nmatch = 1
    emitter.instruction(&format!("add x4, sp, #{}", regmatch_off));             // regmatch buffer
    emitter.instruction("mov x5, #0x80000008");                                 // eflags = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART
    emitter.bl_c("pcre2_regexec_len");                                          // retry anchored non-empty at the match end
    emitter.instruction("cbz x0, __rt_preg_match_all_record");                  // record the retry match and advance past it
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // reload the cursor (the retry call clobbered x10)
    emitter.instruction(&format!("ldr x7, [sp, #{}]", subject_ptr_off));        // reload the subject base (the retry call clobbered x7)
    emitter.instruction("sub x9, x10, x7");                                     // retry offset relative to the subject
    emitter.instruction(&format!("ldr x10, [sp, #{}]", subject_len_off));       // subject length
    emitter.instruction("cmp x9, x10");                                         // already at the subject end?
    emitter.instruction("b.ge __rt_preg_match_all_done");                       // empty match at the end terminates the loop
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // reload cursor
    emitter.instruction("add x10, x10, #1");                                    // advance one byte past the empty match
    emitter.instruction(&format!("str x10, [sp, #{}]", current_pos_off));       // save new position
    emitter.instruction(&format!("ldr x9, [sp, #{}]", remaining_off));          // reload remaining length
    emitter.instruction("sub x9, x9, #1");                                      // consume the advanced byte
    emitter.instruction(&format!("str x9, [sp, #{}]", remaining_off));          // save new remaining length
    emitter.instruction("b __rt_preg_match_all_loop");                          // continue
    emitter.label("__rt_preg_match_all_nonempty");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // current pos
    emitter.instruction("add x10, x10, x11");                                   // advance position by rm_eo
    emitter.instruction(&format!("str x10, [sp, #{}]", current_pos_off));       // save new position
    emitter.instruction(&format!("ldr x9, [sp, #{}]", remaining_off));          // reload remaining length
    emitter.instruction("sub x9, x9, x11");                                     // consume the advanced bytes
    emitter.instruction(&format!("str x9, [sp, #{}]", remaining_off));          // save new remaining length
    emitter.instruction("b __rt_preg_match_all_loop");                          // continue

    emitter.label("__rt_preg_match_all_done");
    emitter.instruction("mov x0, sp");                                          // regex_t
    emitter.bl_c("pcre2_regfree");                                                    // free
    emitter.instruction(&format!("ldr x0, [sp, #{}]", match_count_off));        // return count
    emitter.instruction("b __rt_preg_match_all_ret");                           // return

    emitter.label("__rt_preg_match_all_fail");
    emitter.instruction("mov x0, #0");                                          // return 0 on compile failure

    emitter.label("__rt_preg_match_all_ret");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));         // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Target-specific implementation of `__rt_preg_match_all` for Linux x86_64.
/// Uses the System V AMD64 ABI: pattern ptr in rdi, pattern len in rsi, subject ptr in rdx, subject len in rcx.
/// Returns the non-overlapping match count in rax.
/// Handles zero-length matches by advancing at least one byte to avoid infinite loops.
fn emit_preg_match_all_linux_x86_64(emitter: &mut Emitter) {
    let regex_t_size = emitter.platform.regex_t_size();
    let regmatch_off = regex_t_size;
    let subject_ptr_off = regmatch_off + emitter.platform.regmatch_t_size();
    let subject_len_off = subject_ptr_off + 8;
    let flags_off = subject_len_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_cstr_off = pattern_cstr_off + 8;
    let stripped_ptr_off = pattern_cstr_off;
    let stripped_len_off = subject_cstr_off;
    let match_count_off = subject_cstr_off + 8;
    let current_pos_off = match_count_off + 8;
    let remaining_off = current_pos_off + 8;
    let stack_size = (current_pos_off + 16 + 15) & !15;
    let rm_eo_off = regmatch_off + emitter.platform.regmatch_rm_eo_offset();
    let load_rm_eo = if emitter.platform.regmatch_t_size() == 16 {
        format!("mov r11, QWORD PTR [rsp + {}]", rm_eo_off)
    } else {
        format!("movsxd r11, DWORD PTR [rsp + {}]", rm_eo_off)
    };
    let load_rm_so = if emitter.platform.regmatch_t_size() == 16 {
        format!("mov r14, QWORD PTR [rsp + {}]", regmatch_off)
    } else {
        format!("movsxd r14, DWORD PTR [rsp + {}]", regmatch_off)
    };

    emitter.blank();
    emitter.comment("--- runtime: preg_match_all ---");
    emitter.label_global("__rt_preg_match_all");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving regex-counting scratch storage
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the regex object, regmatch buffer, and loop spill slots
    emitter.instruction(&format!("sub rsp, {}", stack_size));                   // reserve aligned local storage for regex_t, regmatch_t, and match-count bookkeeping
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", subject_ptr_off)); // preserve the elephc subject pointer across delimiter stripping and regex compilation helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", subject_len_off)); // preserve the elephc subject length across delimiter stripping and regex compilation helper calls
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
    emitter.instruction("jnz __rt_preg_match_all_fail_linux_x86_64");           // failed regex compilation maps to a zero-count result
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", match_count_off)); // initialize the running non-overlapping match count at zero
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", subject_ptr_off)); // start the current subject cursor at the beginning of the subject payload
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", current_pos_off)); // save the initial subject cursor
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", subject_len_off)); // remaining bytes = full subject length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", remaining_off)); // save the initial remaining length

    emitter.label("__rt_preg_match_all_loop_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload the cursor before every match attempt
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", subject_ptr_off)); // load the subject base
    emitter.instruction("sub r10, r9");                                         // compute the absolute cursor offset
    emitter.instruction(&format!("cmp r10, QWORD PTR [rsp + {}]", subject_len_off)); // reject cursors beyond the subject end
    emitter.instruction("jg __rt_preg_match_all_done_linux_x86_64");            // stop before an out-of-bounds regexec call
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // load the full subject length
    emitter.instruction("sub rdx, r10");                                        // recompute the exact remaining byte count
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", remaining_off)); // replace any stale remaining length
    emitter.instruction("lea rdi, [rsp]");                                      // pass the compiled regex_t storage as the first regexec_len() argument
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", current_pos_off)); // pass the current subject cursor as the second regexec_len() argument
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", remaining_off)); // pass the remaining subject length as the third regexec_len() argument
    emitter.instruction("mov ecx, 1");                                          // request exactly one regmatch_t capture because the loop only needs the overall match extent
    emitter.instruction(&format!("lea r8, [rsp + {}]", regmatch_off));          // pass the local regmatch_t buffer as the match extent output slot
    emitter.instruction("xor r9d, r9d");                                        // pass eflags = 0 so regexec_len() matches from the current subject cursor
    emitter.bl_c("pcre2_regexec_len");                                          // execute the compiled PCRE2 regex at the current subject cursor
    emitter.instruction("test eax, eax");                                       // did regexec() find another match at or after the current cursor?
    emitter.instruction("jnz __rt_preg_match_all_done_linux_x86_64");           // stop counting when regexec() reports no further matches
    emitter.label("__rt_preg_match_all_record_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", match_count_off)); // reload the running non-overlapping match count before incrementing it
    emitter.instruction("add r9, 1");                                           // count the newly discovered regex match
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", match_count_off)); // preserve the updated match count for the next loop iteration
    emitter.instruction(&load_rm_so);                                           // load rm_so of the full match (empty matches have rm_eo == rm_so)
    emitter.instruction(&load_rm_eo);                                           // load rm_eo from the native Linux regmatch_t layout using the correct regoff_t width
    emitter.instruction("cmp r11, r14");                                        // empty match (rm_eo == rm_so)?
    emitter.instruction("jne __rt_preg_match_all_nonempty_linux_x86_64");        // non-empty match advances to rm_eo
    // -- empty match: move to the match end and retry there with NOTEMPTY_ATSTART|ANCHORED (php-src Perl /g protocol) --
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // current cursor
    emitter.instruction("add r10, r11");                                        // empty-match end position = cursor + rm_eo
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", current_pos_off)); // cursor moves to the match end
    emitter.instruction("mov r9, r10");                                         // retry position
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {}]", subject_ptr_off)); // retry offset relative to the subject
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // subject length
    emitter.instruction("sub rdx, r9");                                         // remaining bytes from the retry position
    emitter.instruction("lea rdi, [rsp]");                                      // regex_t storage
    emitter.instruction("mov rsi, r10");                                        // retry at the match end position
    emitter.instruction("mov ecx, 1");                                          // nmatch = 1
    emitter.instruction(&format!("lea r8, [rsp + {}]", regmatch_off));          // regmatch buffer
    emitter.instruction("mov r9, 0x80000008");                                  // eflags = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART
    emitter.bl_c("pcre2_regexec_len");                                          // retry anchored non-empty at the match end
    emitter.instruction("test eax, eax");                                       // non-empty match at the same offset?
    emitter.instruction("jz __rt_preg_match_all_record_linux_x86_64");         // record the retry match and advance past it
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload the cursor (the retry call clobbered r10)
    emitter.instruction("mov r9, r10");                                         // retry position
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {}]", subject_ptr_off)); // retry offset relative to the subject
    emitter.instruction(&format!("cmp r9, QWORD PTR [rsp + {}]", subject_len_off)); // already at the subject end?
    emitter.instruction("jge __rt_preg_match_all_done_linux_x86_64");           // empty match at the end terminates the loop
    emitter.instruction("add r10, 1");                                          // advance one byte past the empty match
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", current_pos_off)); // save the advanced cursor
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", remaining_off)); // reload the remaining length
    emitter.instruction("sub r9, 1");                                           // consume the advanced byte
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", remaining_off)); // save the updated remaining length
    emitter.instruction("jmp __rt_preg_match_all_loop_linux_x86_64");           // continue counting
    emitter.label("__rt_preg_match_all_nonempty_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload the current subject cursor before advancing it past the latest regex match
    emitter.instruction("add r10, r11");                                        // advance the current subject cursor by rm_eo bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", current_pos_off)); // preserve the advanced subject cursor for the next loop iteration
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", remaining_off)); // reload the remaining subject length
    emitter.instruction("sub r9, r11");                                         // consume the advanced bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", remaining_off)); // preserve the updated remaining length for the next loop iteration
    emitter.instruction("jmp __rt_preg_match_all_loop_linux_x86_64");           // continue counting the remaining non-overlapping regex matches

    emitter.label("__rt_preg_match_all_done_linux_x86_64");
    emitter.instruction("lea rdi, [rsp]");                                      // reload the compiled regex_t storage before freeing it with regfree()
    emitter.bl_c("pcre2_regfree");                                                    // release the compiled PCRE2 regex resources before returning the match count
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", match_count_off)); // return the total number of non-overlapping regex matches discovered in the subject
    emitter.instruction("jmp __rt_preg_match_all_ret_linux_x86_64");            // share the common epilogue after the successful match-count path

    emitter.label("__rt_preg_match_all_fail_linux_x86_64");
    emitter.instruction("xor eax, eax");                                        // return zero when regex compilation fails for preg_match_all()

    emitter.label("__rt_preg_match_all_ret_linux_x86_64");
    emitter.instruction(&format!("add rsp, {}", stack_size));                   // release the local regex_t, regmatch_t, and counting spill storage before returning
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the regex-count helper completes
    emitter.instruction("ret");                                                 // return the preg_match_all() integer count in the x86_64 integer result register
}
