//! Purpose:
//! Emits the `__rt_preg_match`, `__rt_preg_strip` runtime helper assembly for preg match.
//! Keeps PHP builtin semantics, libc/syscall boundaries, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - Regex helpers preserve PHP PCRE-flavored inputs for PCRE2 and must preserve match array construction.

use crate::codegen_support::{emit::Emitter, platform::Arch};

const PREG_OFFSET_CAPTURE: i64 = 256;
const PREG_UNMATCHED_AS_NULL: i64 = 512;
const PREG_CAPTURE_BOXED_FLAGS: i64 = PREG_OFFSET_CAPTURE | PREG_UNMATCHED_AS_NULL;
const PREG_MATCH_RAW_PAIRS: i64 = 1 << 30;

/// __rt_preg_match: check if a PCRE regex matches a subject string.
/// Input:  x1=pattern ptr, x2=pattern len, x3=subject ptr, x4=subject len
/// Output: x0=1 if match found, 0 if not
pub(crate) fn emit_preg_match(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_match_linux_x86_64(emitter);
        emit_preg_match_capture_linux_x86_64(emitter);
        emit_preg_match_capture_value_linux_x86_64(emitter);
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
    let subject_base_off = pattern_cstr_off + 8;
    let regexec_result_off = subject_base_off + 8;
    let stack_size = (regexec_result_off + 40 + 15) & !15;
    let save_off = stack_size - 16;

    emitter.blank();
    emitter.comment("--- runtime: preg_match ---");
    emitter.label_global("__rt_preg_match");

    // -- set up stack frame --
    emitter.instruction(&format!("sub sp, sp, #{}", stack_size));               // allocate preg_match stack frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", save_off));         // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_off));                // set new frame pointer

    // -- save inputs --
    emitter.instruction(&format!("str x1, [sp, #{}]", pattern_ptr_off));        // save pattern ptr
    emitter.instruction(&format!("str x2, [sp, #{}]", pattern_len_off));        // save pattern len
    emitter.instruction(&format!("str x3, [sp, #{}]", subject_ptr_off));        // save subject ptr
    emitter.instruction(&format!("str x4, [sp, #{}]", subject_len_off));        // save subject len

    // -- resolve the optional start offset (x6) into a REG_STARTEND window --
    emitter.instruction("cmp x6, #0");                                          // negative offsets count back from the subject end, like php-src
    emitter.instruction("b.ge __rt_preg_match_offset_nonneg");                  // non-negative offsets are already absolute
    emitter.instruction("mov x9, #-9223372036854775808");                       // load PHP_INT_MIN

    emitter.instruction("cmp x6, x9");                                          // php-src raises ValueError exactly for PHP_INT_MIN

    emitter.instruction("b.eq __rt_preg_match_offset_min");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_len_off));        // offset += subject_len for negative offsets
    emitter.instruction("add x6, x6, x9");                                      // resolved start offset
    emitter.instruction("cmp x6, #0");                                          // an excessive negative offset clamps to the subject start, like php-src

    emitter.instruction("b.ge __rt_preg_match_offset_nonneg");
    emitter.instruction("mov x6, #0");                                          // clamp the resolved offset to zero

    emitter.label("__rt_preg_match_offset_nonneg");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_len_off));        // reload subject len for the bounds check
    emitter.instruction("cmp x6, x9");                                          // start beyond the subject end is an error, like php-src

    emitter.instruction("b.gt __rt_preg_match_offset_overflow");                // positive overflow returns false + PREG_INTERNAL_ERROR

    if emitter.platform.regmatch_t_size() == 8 {
        emitter.instruction(&format!("str w6, [sp, #{}]", regmatch_off));       // REG_STARTEND window start (rm_so, 32-bit regoff_t)
        emitter.instruction(&format!("str w9, [sp, #{}]", regmatch_off + emitter.platform.regmatch_rm_eo_offset())); // REG_STARTEND window end (rm_eo = subject len)
    } else {
        emitter.instruction(&format!("str x6, [sp, #{}]", regmatch_off));       // REG_STARTEND window start (rm_so, 64-bit regoff_t)
        emitter.instruction(&format!("str x9, [sp, #{}]", regmatch_off + emitter.platform.regmatch_rm_eo_offset())); // REG_STARTEND window end (rm_eo = subject len)
    }

    // -- strip delimiters from pattern --
    emitter.instruction("bl __rt_preg_strip");                                  // → x1=stripped, x2=len, x3=flags
    emitter.instruction(&format!("str x1, [sp, #{}]", pattern_ptr_off));        // save stripped pattern ptr
    emitter.instruction(&format!("str x2, [sp, #{}]", pattern_len_off));        // save stripped pattern len
    emitter.instruction(&format!("str x3, [sp, #{}]", flags_off));              // save flags

    // -- prepare locale state for regex helpers --
    super::emit_prepare_regex_locale(emitter);

    // -- compile regex: pcre2_regcomp_len(&regex_t, pattern, len, flags) --
    emitter.instruction("mov x0, sp");                                          // x0 = regex_t at sp+0
    emitter.instruction(&format!("ldr x1, [sp, #{}]", pattern_ptr_off));        // x1 = stripped pattern ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", pattern_len_off));        // x2 = stripped pattern len
    emitter.instruction(&format!("ldr x3, [sp, #{}]", flags_off));              // x3 = PCRE2 POSIX compile flags from delimiter parsing
    emitter.bl_c("pcre2_regcomp_len");                                          // compile regex through PCRE2
    emitter.instruction("cbnz x0, __rt_preg_match_error");                      // compile failed → false (regcomp set PREG_INTERNAL_ERROR)


    // -- execute regex: pcre2_regexec_len(&regex_t, subject, len, nmatch, &regmatch_t, eflags) --
    emitter.instruction("mov x0, sp");                                          // x0 = regex_t
    emitter.instruction(&format!("ldr x1, [sp, #{}]", subject_ptr_off));        // x1 = subject ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", subject_len_off));        // x2 = subject len
    emitter.instruction("mov x3, #1");                                          // nmatch = 1
    emitter.instruction(&format!("add x4, sp, #{}", regmatch_off));             // x4 = regmatch_t buffer
    emitter.instruction("mov x5, #0x80");                                       // eflags = REG_STARTEND so regexec honors the resolved start window
    emitter.bl_c("pcre2_regexec_len");                                          // regexec → x0=0 if match
    emitter.instruction(&format!("str x0, [sp, #{}]", regexec_result_off));     // save regexec result

    // -- free compiled regex --
    emitter.instruction("mov x0, sp");                                          // x0 = regex_t
    emitter.bl_c("pcre2_regfree");                                                    // free compiled regex

    // -- return result --
    emitter.instruction(&format!("ldr x0, [sp, #{}]", regexec_result_off));     // reload regexec result
    emitter.instruction("cmp x0, #17");                                         // REG_NOMATCH means a clean no-match

    emitter.instruction("b.eq __rt_preg_match_no");
    emitter.instruction("cbnz x0, __rt_preg_match_error");                      // any other regexec failure → false

    emitter.instruction("mov x9, #1");                                          // matched → return int 1

    emitter.instruction("b __rt_preg_match_box_int");                           // box the match flag


    emitter.label("__rt_preg_match_no");
    emitter.instruction("mov x9, #0");                                          // no match → return int 0

    emitter.instruction("b __rt_preg_match_box_int");                           // box the match flag


    emitter.label("__rt_preg_match_error");
    emitter.instruction("b __rt_preg_match_box_false");                         // error → return boxed false


    emitter.label("__rt_preg_match_offset_overflow");
    emitter.instruction("mov x0, #1");                                          // PREG_INTERNAL_ERROR

    emitter.instruction("bl elephc_pcre2_set_last_error");                      // record the error for preg_last_error()

    emitter.instruction("b __rt_preg_match_box_false");                         // positive overflow → boxed false


    emitter.label("__rt_preg_match_offset_min");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));         // restore frame pointer and return address before throwing

    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // release the frame before the ValueError throw

    crate::codegen_support::hash_crypto::emit_throw_unknown_algorithm_value_error(
        emitter,
        "_preg_match_offset_min_msg",
        77,
    );

    emitter.label("__rt_preg_match_ret");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));         // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller

    emitter.label("__rt_preg_match_box_int");                                   // x9 = int payload → boxed int in x0

    emitter.instruction("mov x0, #0");                                          // tag 0 = int

    emitter.instruction("mov x1, x9");                                          // int payload

    emitter.instruction("mov x2, xzr");                                         // no high payload word

    emitter.instruction("bl __rt_mixed_from_value");                            // box the integer as a Mixed cell

    emitter.instruction("b __rt_preg_match_ret");                               // share the epilogue


    emitter.label("__rt_preg_match_box_false");                                 // boxed false in x0

    emitter.instruction("mov x0, #3");                                          // tag 3 = bool

    emitter.instruction("mov x1, #0");                                          // false payload

    emitter.instruction("mov x2, xzr");                                         // no high payload word

    emitter.instruction("bl __rt_mixed_from_value");                            // box false as a Mixed cell

    emitter.instruction("b __rt_preg_match_ret");                               // share the epilogue


    emit_preg_match_capture_arm64(emitter);
    emit_preg_match_capture_value_arm64(emitter);
}

/// Emits ARM64 `__rt_preg_match_capture`, returning the match flag and `$matches` array.
fn emit_preg_match_capture_arm64(emitter: &mut Emitter) {
    let regex_t_size = emitter.platform.regex_t_size();
    let regex_re_nsub_off = emitter.platform.regex_re_nsub_offset();
    let regmatch_size = emitter.platform.regmatch_t_size();
    let regmatch_rm_eo_off = emitter.platform.regmatch_rm_eo_offset();
    let regmatches_ptr_off = regex_t_size;
    let nmatch_off = regmatches_ptr_off + 8;
    let pattern_ptr_off = nmatch_off + 8;
    let pattern_len_off = pattern_ptr_off + 8;
    let subject_ptr_off = pattern_len_off + 8;
    let subject_len_off = subject_ptr_off + 8;
    let flags_off = subject_len_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_base_off = pattern_cstr_off + 8;
    let regexec_result_off = subject_base_off + 8;
    let matches_array_off = regexec_result_off + 8;
    let group_idx_off = matches_array_off + 8;
    let max_group_off = group_idx_off + 8;
    let allow_hash_off = max_group_off + 8;
    let php_flags_off = allow_hash_off + 8;
    let capture_cell_off = php_flags_off + 8;
    let stripped_ptr_off = capture_cell_off + 8;
    let stripped_len_off = stripped_ptr_off + 8;
    let names_buf_off = stripped_len_off + 8;
    let name_idx_off = names_buf_off + 8;
    let cur_name_ptr_off = name_idx_off + 8;
    let cur_name_len_off = cur_name_ptr_off + 8;
    let start_off = cur_name_len_off + 8;
    let stack_size = (start_off + 96 + 15) & !15;
    let save_off = stack_size - 16;

    emitter.blank();
    emitter.comment("--- runtime: preg_match_capture ---");
    emitter.label_global("__rt_preg_match_capture");

    // -- set up stack frame --
    emitter.instruction(&format!("sub sp, sp, #{}", stack_size));               // allocate preg_match capture stack frame
    emitter.instruction(&format!("add x9, sp, #{}", save_off));                 // compute save-slot address beyond ARM64 pair-store range
    emitter.instruction("stp x29, x30, [x9]");                                  // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_off));                // establish the preg_match capture frame pointer

    // -- save inputs --
    emitter.instruction(&format!("str x1, [sp, #{}]", pattern_ptr_off));        // save pattern ptr
    emitter.instruction(&format!("str x2, [sp, #{}]", pattern_len_off));        // save pattern len
    emitter.instruction(&format!("str x3, [sp, #{}]", subject_ptr_off));        // save subject ptr
    emitter.instruction(&format!("str x4, [sp, #{}]", subject_len_off));        // save subject len
    emitter.instruction(&format!("str x5, [sp, #{}]", allow_hash_off));         // save the allow-named-hash flag passed by the caller
    emitter.instruction(&format!("str x7, [sp, #{}]", php_flags_off));          // preserve the PHP capture flags for the array builders
    emitter.instruction(&format!("str xzr, [sp, #{}]", names_buf_off));         // default the group-name map to null until it is built

    // -- resolve the optional start offset (x6) into a REG_STARTEND window --
    emitter.instruction("cmp x6, #0");                                          // negative offsets count back from the subject end, like php-src
    emitter.instruction("b.ge __rt_preg_match_capture_offset_nonneg");          // non-negative offsets are already absolute
    emitter.instruction("mov x9, #-9223372036854775808");                       // load PHP_INT_MIN

    emitter.instruction("cmp x6, x9");                                          // php-src raises ValueError exactly for PHP_INT_MIN

    emitter.instruction("b.eq __rt_preg_match_capture_offset_min");             // branch to the ValueError throw path

    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_len_off));        // offset += subject_len for negative offsets
    emitter.instruction("add x6, x6, x9");                                      // resolved start offset
    emitter.instruction("cmp x6, #0");                                          // an excessive negative offset clamps to the subject start, like php-src

    emitter.instruction("b.ge __rt_preg_match_capture_offset_nonneg");
    emitter.instruction("mov x6, #0");                                          // clamp the resolved offset to zero

    emitter.label("__rt_preg_match_capture_offset_nonneg");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_len_off));        // reload subject len for the bounds check
    emitter.instruction("cmp x6, x9");                                          // start beyond the subject end is an error, like php-src

    emitter.instruction("b.gt __rt_preg_match_capture_offset_overflow");        // positive overflow returns false + PREG_INTERNAL_ERROR

    emitter.instruction(&format!("str x6, [sp, #{}]", start_off));             // stash the resolved start offset for the regexec window

    // -- strip delimiters and compile PCRE regex --
    emitter.instruction("bl __rt_preg_strip");                                  // strip delimiters and expose regex flags
    emitter.instruction(&format!("str x1, [sp, #{}]", stripped_ptr_off));       // save stripped pattern ptr
    emitter.instruction(&format!("str x2, [sp, #{}]", stripped_len_off));       // save stripped pattern len
    emitter.instruction(&format!("str x3, [sp, #{}]", flags_off));              // save stripped regex flags

    // -- when a hash destination is permitted, record the named-group map --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", allow_hash_off));         // reload the allow-named-hash flag
    emitter.instruction("cbz x9, __rt_preg_match_capture_skip_names");          // plain indexed destinations never need the name map
    emitter.instruction(&format!("ldr x0, [sp, #{}]", stripped_ptr_off));       // pass the stripped pattern pointer to the group-name scanner
    emitter.instruction(&format!("ldr x1, [sp, #{}]", stripped_len_off));       // pass the stripped pattern length to the group-name scanner
    emitter.instruction("bl __rt_preg_group_names");                            // build the name -> group-index map for named captures
    emitter.instruction(&format!("str x0, [sp, #{}]", names_buf_off));          // save the name-map buffer for the capture loops and cleanup
    emitter.label("__rt_preg_match_capture_skip_names");

    super::emit_prepare_regex_locale(emitter);
    emitter.instruction("mov x0, sp");                                          // x0 = regex_t storage
    emitter.instruction(&format!("ldr x1, [sp, #{}]", stripped_ptr_off));       // x1 = stripped pattern ptr
    emitter.instruction(&format!("ldr x2, [sp, #{}]", stripped_len_off));       // x2 = stripped pattern len
    emitter.instruction(&format!("ldr x3, [sp, #{}]", flags_off));              // x3 = PCRE2 POSIX compile flags from delimiter parsing
    emitter.bl_c("pcre2_regcomp_len");                                          // compile regex through PCRE2
    emitter.instruction("cbnz x0, __rt_preg_match_capture_error");              // compile failure → false + empty matches (regcomp set PREG_INTERNAL_ERROR)


    // -- allocate a capture buffer sized from regex_t.re_nsub --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", regex_re_nsub_off));      // load regex_t.re_nsub after successful compilation
    emitter.instruction("add x9, x9, #1");                                      // include the full-match slot in the regmatch count
    emitter.instruction(&format!("str x9, [sp, #{}]", nmatch_off));             // save dynamic regmatch count for loops and array sizing
    if regmatch_size == 16 {
        emitter.instruction("lsl x0, x9, #4");                                  // malloc bytes = nmatch * 16-byte regmatch_t slots
    } else {
        emitter.instruction("lsl x0, x9, #3");                                  // malloc bytes = nmatch * 8-byte regmatch_t slots
    }
    emitter.bl_c("malloc");                                                     // allocate the regmatch_t vector for all capture groups
    emitter.instruction("cbz x0, __rt_preg_match_capture_malloc_fail");         // allocation failure returns no match after freeing regex_t
    emitter.instruction(&format!("str x0, [sp, #{}]", regmatches_ptr_off));     // save dynamic regmatch_t buffer pointer

    // -- run regex against the length-explicit subject --
    emit_preg_match_init_regmatches_arm64(emitter, regmatches_ptr_off, nmatch_off, regmatch_size);
    emitter.instruction("mov x0, sp");                                          // pass regex_t storage to regexec
    emitter.instruction(&format!("ldr x1, [sp, #{}]", subject_ptr_off));        // pass subject ptr to regexec
    emitter.instruction(&format!("ldr x2, [sp, #{}]", subject_len_off));        // pass subject len to regexec
    emitter.instruction(&format!("ldr x3, [sp, #{}]", nmatch_off));             // request one regmatch slot for every capture group
    emitter.instruction(&format!("ldr x4, [sp, #{}]", regmatches_ptr_off));     // pass dynamic regmatch_t capture buffer
    emitter.instruction(&format!("ldr x6, [sp, #{}]", start_off));             // reload resolved start offset for the REG_STARTEND window
    if regmatch_size == 16 {
        emitter.instruction("str x6, [x4]");                                    // REG_STARTEND window start in regmatches[0].rm_so
        emitter.instruction(&format!("ldr x7, [sp, #{}]", subject_len_off));    // window end is the whole subject
        emitter.instruction(&format!("str x7, [x4, #{}]", emitter.platform.regmatch_rm_eo_offset())); // REG_STARTEND window end in regmatches[0].rm_eo
    } else {
        emitter.instruction("str w6, [x4]");                                    // REG_STARTEND window start in regmatches[0].rm_so (32-bit regoff_t)
        emitter.instruction(&format!("ldr x7, [sp, #{}]", subject_len_off));    // window end is the whole subject
        emitter.instruction(&format!("str w7, [x4, #{}]", emitter.platform.regmatch_rm_eo_offset())); // REG_STARTEND window end in regmatches[0].rm_eo
    }
    emitter.instruction("mov x5, #0x80");                                       // eflags = REG_STARTEND so regexec honors the resolved start window
    emitter.bl_c("pcre2_regexec_len");                                          // execute regex and fill capture offsets
    emitter.instruction(&format!("str x0, [sp, #{}]", regexec_result_off));     // save regexec status across cleanup
    emitter.instruction("mov x0, sp");                                          // reload regex_t storage for regfree
    emitter.bl_c("pcre2_regfree");                                                    // release compiled regex resources
    emitter.instruction(&format!("ldr x0, [sp, #{}]", regexec_result_off));     // reload regexec status
    emitter.instruction("cmp x0, #17");                                         // REG_NOMATCH means a clean no-match

    emitter.instruction("b.eq __rt_preg_match_capture_no_match");
    emitter.instruction("cbnz x0, __rt_preg_match_capture_error");              // any other regexec failure → false + empty matches


    // -- find highest populated capture so trailing unmatched groups are omitted --
    emitter.instruction(&format!("ldr x12, [sp, #{}]", nmatch_off));            // reload the dynamic regmatch count
    emitter.instruction("sub x12, x12, #1");                                    // start scanning from the last compiled capture slot
    emitter.label("__rt_preg_match_capture_scan");
    emitter.instruction("mov x14, x12");                                        // copy capture index before scaling to regmatch offset
    if regmatch_size == 16 {
        emitter.instruction("lsl x14, x14, #4");                                // scale capture index by 16-byte regmatch_t slots
    } else {
        emitter.instruction("lsl x14, x14, #3");                                // scale capture index by compact 8-byte regmatch_t slots
    }
    emitter.instruction(&format!("ldr x15, [sp, #{}]", regmatches_ptr_off));    // load dynamic capture buffer base
    emitter.instruction("add x14, x15, x14");                                   // compute address of this regmatch_t slot
    emit_arm_load_regoff_from_index(emitter, "x13", "x14", 0, regmatch_size);
    emitter.instruction("cmp x13, #0");                                         // check whether this capture participated
    emitter.instruction("b.ge __rt_preg_match_capture_scan_found");             // use this as the last emitted capture
    emitter.instruction("cbz x12, __rt_preg_match_capture_scan_found");         // keep at least the full match slot after a successful regexec
    emitter.instruction("sub x12, x12, #1");                                    // move to the previous capture slot
    emitter.instruction("b __rt_preg_match_capture_scan");                      // continue searching for the highest populated capture
    emitter.label("__rt_preg_match_capture_scan_found");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", php_flags_off));          // reload flags before choosing the visible capture count
    emitter.instruction(&format!("tst x9, #{}", PREG_UNMATCHED_AS_NULL));       // unmatched-null keeps trailing unmatched groups
    emitter.instruction("b.eq __rt_preg_match_capture_max_group");              // default mode keeps the scanned highest match
    emitter.instruction(&format!("ldr x12, [sp, #{}]", nmatch_off));            // include every compiled capture in unmatched-null mode
    emitter.instruction("sub x12, x12, #1");                                    // convert the capture count to the last index
    emitter.label("__rt_preg_match_capture_max_group");
    emitter.instruction(&format!("str x12, [sp, #{}]", max_group_off));         // save highest capture index to materialize

    // -- choose between an indexed array and a named-group associative hash --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", allow_hash_off));         // reload the allow-named-hash flag
    emitter.instruction("cbz x9, __rt_preg_match_capture_build_indexed");       // plain destinations keep the contiguous indexed layout
    emitter.instruction(&format!("ldr x10, [sp, #{}]", names_buf_off));         // reload the group-name map buffer
    emitter.instruction("cbz x10, __rt_preg_match_capture_build_indexed");      // no map (allocation failure) falls back to indexed
    emitter.instruction("ldr w11, [x10]");                                      // load the recorded named-group count
    emitter.instruction("cbz w11, __rt_preg_match_capture_build_indexed");      // no named groups falls back to indexed
    emit_preg_match_capture_build_hash_arm64(
        emitter,
        nmatch_off,
        max_group_off,
        group_idx_off,
        matches_array_off,
        php_flags_off,
        names_buf_off,
        name_idx_off,
        cur_name_ptr_off,
        cur_name_len_off,
        regmatches_ptr_off,
        subject_ptr_off,
        regmatch_rm_eo_off,
        regmatch_size,
    );

    // -- allocate and fill matches array --
    emitter.label("__rt_preg_match_capture_build_indexed");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", nmatch_off));             // allocate enough slots for every compiled capture
    emitter.instruction(&format!("ldr x9, [sp, #{}]", php_flags_off));          // reload the PHP capture flags
    emitter.instruction(&format!("mov x10, #{}", PREG_CAPTURE_BOXED_FLAGS));    // select boxed slots for offset pairs or null captures
    emitter.instruction("tst x9, x10");                                         // test whether this result needs boxed values
    emitter.instruction("b.ne __rt_preg_match_capture_indexed_boxed_alloc");    // use Mixed cells when flags require them
    emitter.instruction("mov x1, #16");                                         // plain captures keep pointer/length string slots
    emitter.instruction("b __rt_preg_match_capture_indexed_alloc");             // allocate the plain string array
    emitter.label("__rt_preg_match_capture_indexed_boxed_alloc");
    emitter.instruction("mov x1, #8");                                          // boxed captures use one Mixed-cell pointer per slot
    emitter.label("__rt_preg_match_capture_indexed_alloc");
    emitter.instruction("bl __rt_array_new");                                   // allocate the indexed matches array
    emitter.instruction(&format!("str x0, [sp, #{}]", matches_array_off));      // save matches array pointer across pushes
    emitter.instruction(&format!("ldr x9, [sp, #{}]", php_flags_off));          // reload flags after the allocation call
    emitter.instruction(&format!("mov x10, #{}", PREG_CAPTURE_BOXED_FLAGS));    // reload the boxed-slot mask
    emitter.instruction("tst x9, x10");                                         // recheck whether slots must hold Mixed cells
    emitter.instruction("b.eq __rt_preg_match_capture_indexed_init");           // plain arrays need no metadata change
    emitter.instruction(&format!("ldr x0, [sp, #{}]", matches_array_off));      // reload the new array for its slot stamp
    super::preg_match_all_capture::emit_stamp_mixed_arm64(emitter, "x0");
    emitter.label("__rt_preg_match_capture_indexed_init");
    emitter.instruction(&format!("str xzr, [sp, #{}]", group_idx_off));         // start with capture index zero
    emitter.label("__rt_preg_match_capture_group_loop");
    emitter.instruction(&format!("ldr x12, [sp, #{}]", group_idx_off));         // reload current capture index
    emitter.instruction(&format!("ldr x13, [sp, #{}]", max_group_off));         // reload highest capture index
    emitter.instruction("cmp x12, x13");                                        // have all required captures been materialized?
    emitter.instruction("b.gt __rt_preg_match_capture_success");                // finish after the highest populated capture
    emitter.instruction("mov x14, x12");                                        // copy capture index before scaling to regmatch offset
    if regmatch_size == 16 {
        emitter.instruction("lsl x14, x14, #4");                                // scale capture index by 16-byte regmatch_t slots
    } else {
        emitter.instruction("lsl x14, x14, #3");                                // scale capture index by compact 8-byte regmatch_t slots
    }
    emitter.instruction(&format!("ldr x17, [sp, #{}]", regmatches_ptr_off));    // load dynamic capture buffer base
    emitter.instruction("add x14, x17, x14");                                   // compute address of this regmatch_t slot
    emit_arm_load_regoff_from_index(emitter, "x15", "x14", 0, regmatch_size);
    emit_arm_load_regoff_from_index(
        emitter,
        "x16",
        "x14",
        regmatch_rm_eo_off,
        regmatch_size,
    );
    emitter.instruction(&format!("ldr x9, [sp, #{}]", php_flags_off));          // reload the PHP capture flags
    emitter.instruction(&format!("mov x10, #{}", PREG_CAPTURE_BOXED_FLAGS));    // reload the boxed-value mask
    emitter.instruction("tst x9, x10");                                         // select the flagged capture-value builder
    emitter.instruction("b.ne __rt_preg_match_capture_boxed_value");            // build a string, null, or offset pair
    emitter.instruction("cmp x15, #0");                                         // detect unmatched captures before the highest populated slot
    emitter.instruction("b.lt __rt_preg_match_capture_empty_string");           // emit PHP's empty string for an interior unmatched capture
    emitter.instruction("sub x2, x16, x15");                                    // capture length = rm_eo - rm_so
    emitter.instruction(&format!("ldr x1, [sp, #{}]", subject_ptr_off));       // reload subject base
    emitter.instruction("add x1, x1, x15");                                     // compute capture string pointer
    emitter.instruction("b __rt_preg_match_capture_push");                      // append this capture string
    emitter.label("__rt_preg_match_capture_empty_string");
    emitter.instruction("mov x1, #0");                                          // empty unmatched capture has a null pointer
    emitter.instruction("mov x2, #0");                                          // empty unmatched capture has zero length
    emitter.label("__rt_preg_match_capture_push");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", matches_array_off));      // reload matches array pointer
    emitter.instruction("bl __rt_array_push_str");                              // append capture string to matches array
    emitter.instruction(&format!("str x0, [sp, #{}]", matches_array_off));      // save possibly-grown matches array pointer
    emitter.instruction("b __rt_preg_match_capture_group_next");                // advance after the plain string push
    emitter.label("__rt_preg_match_capture_boxed_value");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", subject_ptr_off));        // pass the full subject for absolute capture offsets
    emitter.instruction("mov x1, x15");                                         // pass the capture start offset
    emitter.instruction("mov x2, x16");                                         // pass the capture end offset
    emitter.instruction(&format!("ldr x3, [sp, #{}]", php_flags_off));          // pass the PHP capture flags
    emitter.instruction("bl __rt_preg_match_capture_value");                    // build the flagged Mixed capture value
    emitter.instruction(&format!("str x0, [sp, #{}]", capture_cell_off));       // preserve the owned cell across the array push
    emitter.instruction(&format!("ldr x0, [sp, #{}]", matches_array_off));      // reload the destination array
    emitter.instruction(&format!("ldr x1, [sp, #{}]", capture_cell_off));       // pass the boxed capture value
    emitter.instruction("bl __rt_array_push_refcounted");                       // retain and append the boxed value
    emitter.instruction(&format!("str x0, [sp, #{}]", matches_array_off));      // save possibly-grown matches array pointer
    emitter.instruction(&format!("ldr x9, [sp, #{}]", php_flags_off));          // reload flags to identify raw pair results
    emitter.instruction("mov x10, #0x40000000");                                // load the internal raw-pair bit
    emitter.instruction("orr x10, x10, #0x100");                                // include PREG_OFFSET_CAPTURE in the mask
    emitter.instruction("and x9, x9, x10");                                     // isolate raw-pair and offset-capture bits
    emitter.instruction("cmp x9, x10");                                         // both bits identify a raw pair pointer
    emitter.instruction("b.ne __rt_preg_match_capture_release_mixed");          // other flagged values are Mixed cells
    emitter.instruction(&format!("ldr x0, [sp, #{}]", capture_cell_off));       // reload the owned raw pair
    emitter.instruction("bl __rt_decref_array");                                // drop the local pair reference after retention
    emitter.instruction("b __rt_preg_match_capture_group_next");                // finish the raw-pair iteration
    emitter.label("__rt_preg_match_capture_release_mixed");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", capture_cell_off));       // reload the helper-owned cell
    emitter.instruction("bl __rt_decref_mixed");                                // drop the local reference after the array retained it
    emitter.label("__rt_preg_match_capture_group_next");
    emitter.instruction(&format!("ldr x12, [sp, #{}]", group_idx_off));         // reload capture index after helper calls
    emitter.instruction("add x12, x12, #1");                                    // advance to next capture index
    emitter.instruction(&format!("str x12, [sp, #{}]", group_idx_off));         // save next capture index
    emitter.instruction("b __rt_preg_match_capture_group_loop");                // continue materializing captures

    emitter.label("__rt_preg_match_capture_success");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", regmatches_ptr_off));     // reload dynamic capture buffer for cleanup
    emitter.bl_c("free");                                                       // free the dynamic regmatch_t vector before returning matches
    emitter.instruction("mov x9, #1");                                          // report that preg_match found a match (int payload 1)

    emitter.instruction("b __rt_preg_match_capture_box_int");                   // box the flag; the trampoline loads the matches array into x1


    emitter.label("__rt_preg_match_capture_no_match");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", regmatches_ptr_off));     // reload dynamic capture buffer for the no-match cleanup path
    emitter.bl_c("free");                                                       // free the dynamic regmatch_t vector before returning an empty matches array
    emitter.instruction("b __rt_preg_match_capture_empty");                     // allocate and return the empty matches array

    emitter.label("__rt_preg_match_capture_malloc_fail");
    emitter.instruction("mov x0, sp");                                          // reload regex_t storage after capture-buffer allocation failed
    emitter.bl_c("pcre2_regfree");                                              // free compiled regex resources before returning false

    emitter.instruction("mov x0, #1");                                          // PREG_INTERNAL_ERROR

    emitter.instruction("bl elephc_pcre2_set_last_error");                      // record the allocation failure for preg_last_error()

    emitter.instruction("b __rt_preg_match_capture_error");                     // allocation failure → false + empty matches


    emitter.label("__rt_preg_match_capture_offset_overflow");
    emitter.instruction("mov x0, #1");                                          // PREG_INTERNAL_ERROR

    emitter.instruction("bl elephc_pcre2_set_last_error");                      // record the overflow for preg_last_error()

    emitter.instruction("b __rt_preg_match_capture_error");                     // positive offset overflow → false + empty matches


    emitter.label("__rt_preg_match_capture_offset_min");
    emitter.instruction(&format!("add x9, sp, #{}", save_off));                 // compute the save-slot address before throwing

    emitter.instruction("ldp x29, x30, [x9]");                                  // restore frame pointer and return address before throwing

    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // release the frame before the ValueError throw

    crate::codegen_support::hash_crypto::emit_throw_unknown_algorithm_value_error(
        emitter,
        "_preg_match_offset_min_msg",
        77,
    );

    emitter.label("__rt_preg_match_capture_error");
    emitter.instruction("mov x0, #0");                                          // empty array capacity for the error paths

    emitter.instruction("mov x1, #16");                                         // empty matches array still has string slot metadata

    emitter.instruction("bl __rt_array_new");                                   // allocate empty indexed string matches array

    emitter.instruction(&format!("str x0, [sp, #{}]", matches_array_off));      // stash the empty matches array for the boxing trampoline

    emitter.instruction("b __rt_preg_match_capture_box_false");                 // error → boxed false + empty matches


    emitter.label("__rt_preg_match_capture_empty");
    emitter.instruction("mov x0, #0");                                          // empty array capacity for the no-match path

    emitter.instruction("mov x1, #16");                                         // empty matches array still has string slot metadata

    emitter.instruction("bl __rt_array_new");                                   // allocate empty indexed string matches array

    emitter.instruction(&format!("str x0, [sp, #{}]", matches_array_off));      // stash the empty matches array for the boxing trampoline

    emitter.instruction("mov x9, #0");                                          // report no match (int payload 0)

    emitter.instruction("b __rt_preg_match_capture_box_int");                   // box the flag; the trampoline loads the matches array into x1


    emitter.label("__rt_preg_match_capture_box_int");                           // x9 = int payload → boxed int in x0, matches array in x1

    emitter.instruction("mov x0, #0");                                          // tag 0 = int

    emitter.instruction("mov x1, x9");                                          // int payload

    emitter.instruction("mov x2, xzr");                                         // no high payload word

    emitter.instruction("bl __rt_mixed_from_value");                            // box the integer as a Mixed cell

    emitter.instruction(&format!("ldr x1, [sp, #{}]", matches_array_off));      // return the matches array pointer in x1

    emitter.instruction("b __rt_preg_match_capture_ret");                       // share helper epilogue


    emitter.label("__rt_preg_match_capture_box_false");                         // boxed false in x0, matches array in x1

    emitter.instruction("mov x0, #3");                                          // tag 3 = bool

    emitter.instruction("mov x1, #0");                                          // false payload

    emitter.instruction("mov x2, xzr");                                         // no high payload word

    emitter.instruction("bl __rt_mixed_from_value");                            // box false as a Mixed cell

    emitter.instruction(&format!("ldr x1, [sp, #{}]", matches_array_off));      // return the matches array pointer in x1

    emitter.instruction("b __rt_preg_match_capture_ret");                       // share helper epilogue


    emitter.label("__rt_preg_match_capture_ret");
    // -- free the group-name map (if any) before returning, preserving the results --
    emitter.instruction(&format!("str x0, [sp, #{}]", cur_name_ptr_off));       // stash the match flag across the free call
    emitter.instruction(&format!("str x1, [sp, #{}]", cur_name_len_off));       // stash the matches array/hash pointer across the free call
    emitter.instruction(&format!("ldr x0, [sp, #{}]", names_buf_off));          // reload the group-name map buffer
    emitter.instruction("cbz x0, __rt_preg_match_capture_ret_free_done");       // skip the free when no name map was allocated
    emitter.bl_c("free");                                                       // release the scratch group-name map buffer
    emitter.instruction(&format!("str xzr, [sp, #{}]", names_buf_off));         // clear the freed pointer to avoid any double free
    emitter.label("__rt_preg_match_capture_ret_free_done");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", cur_name_ptr_off));       // restore the match flag
    emitter.instruction(&format!("ldr x1, [sp, #{}]", cur_name_len_off));       // restore the matches array/hash pointer
    emitter.instruction(&format!("add x9, sp, #{}", save_off));                 // compute save-slot address for epilogue restore
    emitter.instruction("ldp x29, x30, [x9]");                                  // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // deallocate preg_match capture stack frame
    emitter.instruction("ret");                                                 // return match flag in x0 and matches array in x1
}

/// Emits the ARM64 named-group hash builder for `__rt_preg_match_capture`.
///
/// Builds a Mixed-valued associative hash containing the numeric captures `0..=max_group`
/// under integer keys plus every named capture under its string key, so `$m['name']` reads
/// resolve through `__rt_hash_get`. Each substring is boxed through `__rt_mixed_from_value`
/// (which persists the bytes) and inserted with `__rt_hash_set`, which takes ownership of the
/// boxed value. The finished hash is left in `matches_array_off`; control falls through to the
/// shared success epilogue which frees the regmatch vector and returns.
#[allow(clippy::too_many_arguments)]
fn emit_preg_match_capture_build_hash_arm64(
    emitter: &mut Emitter,
    nmatch_off: usize,
    max_group_off: usize,
    group_idx_off: usize,
    matches_array_off: usize,
    php_flags_off: usize,
    names_buf_off: usize,
    name_idx_off: usize,
    cur_name_ptr_off: usize,
    cur_name_len_off: usize,
    regmatches_ptr_off: usize,
    subject_base_off: usize,
    regmatch_rm_eo_off: usize,
    regmatch_size: usize,
) {
    // -- allocate a Mixed-valued hash sized for the captures plus the named entries --
    emitter.instruction(&format!("ldr x0, [sp, #{}]", nmatch_off));             // request one bucket per compiled capture group
    emitter.instruction("add x0, x0, #8");                                      // reserve extra capacity for the named-key entries
    emitter.instruction("mov x1, #7");                                          // value_type 7 = boxed Mixed hash slots
    emitter.instruction("bl __rt_hash_new");                                    // allocate the associative matches hash
    emitter.instruction(&format!("str x0, [sp, #{}]", matches_array_off));      // reuse the matches slot to hold the hash pointer
    emitter.instruction(&format!("str xzr, [sp, #{}]", group_idx_off));         // start inserting from capture index zero

    // -- insert the numeric captures 0..=max_group under integer keys --
    emitter.label("__rt_preg_match_capture_hash_int_loop");
    emitter.instruction(&format!("ldr x12, [sp, #{}]", group_idx_off));         // reload the current capture index
    emitter.instruction(&format!("ldr x13, [sp, #{}]", max_group_off));         // reload the highest populated capture index
    emitter.instruction("cmp x12, x13");                                        // have all numeric captures been inserted?
    emitter.instruction("b.gt __rt_preg_match_capture_hash_named");             // move on to the named captures once done
    emitter.instruction("mov x14, x12");                                        // copy the capture index before scaling to a regmatch offset
    if regmatch_size == 16 {
        emitter.instruction("lsl x14, x14, #4");                                // scale the capture index by 16-byte regmatch_t slots
    } else {
        emitter.instruction("lsl x14, x14, #3");                                // scale the capture index by compact 8-byte regmatch_t slots
    }
    emitter.instruction(&format!("ldr x15, [sp, #{}]", regmatches_ptr_off));    // load the dynamic regmatch_t buffer base
    emitter.instruction("add x14, x15, x14");                                   // compute the address of this regmatch_t slot
    emit_arm_load_regoff_from_index(emitter, "x15", "x14", 0, regmatch_size);
    emit_arm_load_regoff_from_index(emitter, "x16", "x14", regmatch_rm_eo_off, regmatch_size);
    emitter.instruction(&format!("ldr x0, [sp, #{}]", subject_base_off));       // pass the full subject for absolute capture offsets
    emitter.instruction("mov x1, x15");                                         // pass the numeric capture start offset
    emitter.instruction("mov x2, x16");                                         // pass the numeric capture end offset
    emitter.instruction(&format!("ldr x3, [sp, #{}]", php_flags_off));          // pass the PHP capture flags
    emitter.instruction("bl __rt_preg_match_capture_value");                    // build the string, null, or offset pair
    emitter.instruction("mov x3, x0");                                          // value_lo = the owned Mixed capture value
    emitter.instruction(&format!("ldr x0, [sp, #{}]", matches_array_off));      // reload the matches hash pointer
    emitter.instruction(&format!("ldr x1, [sp, #{}]", group_idx_off));          // key_lo = the numeric capture index
    emitter.instruction("mov x2, #-1");                                         // key_hi = -1 marks an integer hash key
    emitter.instruction("mov x4, #0");                                          // boxed Mixed values leave the high word empty
    emitter.instruction("mov x5, #7");                                          // value_tag 7 = boxed Mixed payload
    emitter.instruction("bl __rt_hash_set");                                    // insert the numeric capture into the hash
    emitter.instruction(&format!("str x0, [sp, #{}]", matches_array_off));      // save the possibly-grown hash pointer
    emitter.instruction(&format!("ldr x12, [sp, #{}]", group_idx_off));         // reload the capture index after the helper calls
    emitter.instruction("add x12, x12, #1");                                    // advance to the next capture index
    emitter.instruction(&format!("str x12, [sp, #{}]", group_idx_off));         // save the next capture index
    emitter.instruction("b __rt_preg_match_capture_hash_int_loop");             // continue inserting numeric captures

    // -- insert each named capture under its string key --
    emitter.label("__rt_preg_match_capture_hash_named");
    emitter.instruction(&format!("str xzr, [sp, #{}]", name_idx_off));          // start from the first named-group entry
    emitter.label("__rt_preg_match_capture_hash_named_loop");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", names_buf_off));          // reload the name-map buffer base
    emitter.instruction("ldr w10, [x9]");                                       // reload the recorded named-group count
    emitter.instruction(&format!("ldr x11, [sp, #{}]", name_idx_off));          // reload the current named-entry index
    emitter.instruction("cmp x11, x10");                                        // have all named captures been inserted?
    emitter.instruction("b.hs __rt_preg_match_capture_hash_done");              // finish once every named entry is materialized
    emitter.instruction("lsl x12, x11, #4");                                    // scale the entry index by the 16-byte entry stride
    emitter.instruction("add x12, x9, x12");                                    // advance to this entry from the buffer base
    emitter.instruction("add x12, x12, #8");                                    // skip the 8-byte header to the entry payload
    emitter.instruction("ldr x13, [x12]");                                      // load the entry name pointer
    emitter.instruction("ldr w14, [x12, #8]");                                  // load the entry name length
    emitter.instruction("ldr w15, [x12, #12]");                                 // load the entry capture-group index
    emitter.instruction(&format!("ldr x16, [sp, #{}]", max_group_off));         // reload the highest populated capture index
    emitter.instruction("cmp x15, x16");                                        // is this named group beyond the populated captures?
    emitter.instruction("b.gt __rt_preg_match_capture_hash_named_skip");        // PHP omits trailing unmatched named groups
    emitter.instruction(&format!("str x13, [sp, #{}]", cur_name_ptr_off));      // preserve the name pointer across the boxing helper
    emitter.instruction(&format!("str x14, [sp, #{}]", cur_name_len_off));      // preserve the name length across the boxing helper
    if regmatch_size == 16 {
        emitter.instruction("lsl x15, x15, #4");                                // scale the group index by 16-byte regmatch_t slots
    } else {
        emitter.instruction("lsl x15, x15, #3");                                // scale the group index by compact 8-byte regmatch_t slots
    }
    emitter.instruction(&format!("ldr x16, [sp, #{}]", regmatches_ptr_off));    // load the dynamic regmatch_t buffer base
    emitter.instruction("add x15, x16, x15");                                   // compute the address of the group's regmatch_t slot
    emit_arm_load_regoff_from_index(emitter, "x16", "x15", 0, regmatch_size);
    emit_arm_load_regoff_from_index(emitter, "x17", "x15", regmatch_rm_eo_off, regmatch_size);
    emitter.instruction(&format!("ldr x0, [sp, #{}]", subject_base_off));       // pass the full subject for absolute capture offsets
    emitter.instruction("mov x1, x16");                                         // pass the named capture start offset
    emitter.instruction("mov x2, x17");                                         // pass the named capture end offset
    emitter.instruction(&format!("ldr x3, [sp, #{}]", php_flags_off));          // pass the PHP capture flags
    emitter.instruction("bl __rt_preg_match_capture_value");                    // build the string, null, or offset pair
    emitter.instruction("mov x3, x0");                                          // value_lo = the owned Mixed capture value
    emitter.instruction(&format!("ldr x0, [sp, #{}]", matches_array_off));      // reload the matches hash pointer
    emitter.instruction(&format!("ldr x1, [sp, #{}]", cur_name_ptr_off));       // key_lo = the named-group name pointer
    emitter.instruction(&format!("ldr x2, [sp, #{}]", cur_name_len_off));       // key_hi = the name length marks a string key
    emitter.instruction("mov x4, #0");                                          // boxed Mixed values leave the high word empty
    emitter.instruction("mov x5, #7");                                          // value_tag 7 = boxed Mixed payload
    emitter.instruction("bl __rt_hash_set");                                    // insert the named capture into the hash
    emitter.instruction(&format!("str x0, [sp, #{}]", matches_array_off));      // save the possibly-grown hash pointer
    emitter.instruction(&format!("ldr x11, [sp, #{}]", name_idx_off));          // reload the named-entry index after the helper calls
    emitter.instruction("add x11, x11, #1");                                    // advance to the next named entry
    emitter.instruction(&format!("str x11, [sp, #{}]", name_idx_off));          // save the next named-entry index
    emitter.instruction("b __rt_preg_match_capture_hash_named_loop");           // continue inserting named captures

    emitter.label("__rt_preg_match_capture_hash_named_skip");
    emitter.instruction(&format!("ldr x11, [sp, #{}]", name_idx_off));          // reload the named-entry index for a skipped trailing group
    emitter.instruction("add x11, x11, #1");                                    // advance past the omitted trailing named group
    emitter.instruction(&format!("str x11, [sp, #{}]", name_idx_off));          // save the next named-entry index
    emitter.instruction("b __rt_preg_match_capture_hash_named_loop");           // continue scanning the remaining named captures

    emitter.label("__rt_preg_match_capture_hash_done");
    emitter.instruction("b __rt_preg_match_capture_success");                   // share the success epilogue (frees the regmatch vector)
}

/// Prefills ARM64 regmatch slots with unmatched sentinels before regexec.
fn emit_preg_match_init_regmatches_arm64(
    emitter: &mut Emitter,
    regmatches_ptr_off: usize,
    nmatch_off: usize,
    regmatch_size: usize,
) {
    emitter.instruction("mov x9, #-1");                                         // prepare unmatched sentinel for capture slots
    emitter.instruction(&format!("ldr x10, [sp, #{}]", regmatches_ptr_off));    // load dynamic regmatch_t buffer base
    emitter.instruction(&format!("ldr x11, [sp, #{}]", nmatch_off));            // load dynamic regmatch slot count
    emitter.instruction("mov x12, #0");                                         // initialize regmatch initialization index
    emitter.label("__rt_preg_match_capture_init_loop");
    emitter.instruction("cmp x12, x11");                                        // have all dynamic regmatch slots been initialized?
    emitter.instruction("b.ge __rt_preg_match_capture_init_done");              // stop once every slot has an unmatched sentinel
    emitter.instruction("mov x13, x12");                                        // copy index before scaling to native regmatch_t size
    if regmatch_size == 16 {
        emitter.instruction("lsl x13, x13, #4");                                // scale index by 16-byte regmatch_t slots
    } else {
        emitter.instruction("lsl x13, x13, #3");                                // scale index by compact 8-byte regmatch_t slots
    }
    emitter.instruction("add x13, x10, x13");                                   // compute the current dynamic regmatch slot address
    emitter.instruction("str x9, [x13]");                                       // mark the capture start offset as unmatched before regexec
    emitter.instruction("add x12, x12, #1");                                    // advance to the next capture slot
    emitter.instruction("b __rt_preg_match_capture_init_loop");                 // continue initializing dynamic capture slots
    emitter.label("__rt_preg_match_capture_init_done");
}

/// Loads an ARM64 regoff_t field from a dynamically addressed regmatch slot.
fn emit_arm_load_regoff_from_index(
    emitter: &mut Emitter,
    dst: &str,
    addr: &str,
    field_off: usize,
    regmatch_size: usize,
) {
    if field_off == 0 {
        if regmatch_size == 16 {
            emitter.instruction(&format!("ldr {dst}, [{addr}]"));               // load native 64-bit regoff_t from computed regmatch slot
        } else {
            emitter.instruction(&format!("ldrsw {dst}, [{addr}]"));             // sign-extend native 32-bit regoff_t from computed regmatch slot
        }
    } else if regmatch_size == 16 {
        emitter.instruction(&format!("ldr {dst}, [{addr}, #{}]", field_off));   // load native 64-bit regoff_t field from computed regmatch slot
    } else {
        emitter.instruction(&format!("ldrsw {dst}, [{addr}, #{}]", field_off)); // sign-extend native 32-bit regoff_t field from computed slot
    }
}

/// Emits the x86_64 Linux variant of `__rt_preg_match`.
/// Called from `emit_preg_match` when `target.arch == Arch::X86_64`.
/// Uses System V AMD64 ABI: pattern in rdi/rsi, subject in rdx/rcx, result in eax.
/// Compiles a PCRE2 regex via `pcre2_regcomp`, executes via `pcre2_regexec`, then frees with `pcre2_regfree`.
fn emit_preg_match_linux_x86_64(emitter: &mut Emitter) {
    let regex_t_size = emitter.platform.regex_t_size();
    let regmatch_off = regex_t_size;
    let subject_ptr_off = regmatch_off + emitter.platform.regmatch_t_size();
    let subject_len_off = subject_ptr_off + 8;
    let flags_off = subject_len_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_base_off = pattern_cstr_off + 8;
    let stripped_ptr_off = pattern_cstr_off;
    let stripped_len_off = subject_base_off;
    let regexec_result_off = subject_base_off + 8;
    let stack_size = (regexec_result_off + 16 + 15) & !15;

    emitter.blank();
    emitter.comment("--- runtime: preg_match ---");
    emitter.label_global("__rt_preg_match");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving regex compilation scratch storage
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the regex object, regmatch buffer, and subject spill slots
    emitter.instruction(&format!("sub rsp, {}", stack_size));                   // reserve aligned local storage for regex_t, regmatch_t, and the helper spill fields
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", subject_ptr_off)); // preserve the elephc subject pointer across delimiter stripping and regex compilation helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", subject_len_off)); // preserve the elephc subject length across delimiter stripping and regex compilation helper calls
    // -- resolve the optional start offset (r9) into a REG_STARTEND window --
    emitter.instruction("mov rax, r9");                                         // copy the caller-supplied byte offset (0 when omitted)
    emitter.instruction("test rax, rax");                                       // negative offsets count back from the subject end, like php-src
    emitter.instruction("jns __rt_preg_match_offset_nonneg_x");                 // non-negative offsets are already absolute
    emitter.instruction("mov r10, -9223372036854775808");                       // load PHP_INT_MIN

    emitter.instruction("cmp rax, r10");                                        // php-src raises ValueError exactly for PHP_INT_MIN

    emitter.instruction("je __rt_preg_match_offset_min_x");                     // branch to the ValueError throw path

    emitter.instruction(&format!("add rax, QWORD PTR [rsp + {}]", subject_len_off)); // offset += subject_len for negative offsets
    emitter.instruction("cmp rax, 0");                                          // an excessive negative offset clamps to the subject start, like php-src

    emitter.instruction("jge __rt_preg_match_offset_nonneg_x");
    emitter.instruction("xor eax, eax");                                        // clamp the resolved offset to zero

    emitter.label("__rt_preg_match_offset_nonneg_x");
    emitter.instruction(&format!("cmp rax, QWORD PTR [rsp + {}]", subject_len_off)); // start beyond the subject end is an error, like php-src

    emitter.instruction("jg __rt_preg_match_offset_overflow_x");                // positive overflow returns false + PREG_INTERNAL_ERROR

    if emitter.platform.regmatch_t_size() == 8 {
        emitter.instruction(&format!("mov DWORD PTR [rsp + {}], eax", regmatch_off)); // REG_STARTEND window start (rm_so, 32-bit regoff_t)
        emitter.instruction(&format!("mov ecx, DWORD PTR [rsp + {}]", subject_len_off)); // window end is the whole subject (rm_eo)
        emitter.instruction(&format!("mov DWORD PTR [rsp + {}], ecx", regmatch_off + emitter.platform.regmatch_rm_eo_offset())); // REG_STARTEND window end (rm_eo)
    } else {
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", regmatch_off)); // REG_STARTEND window start (rm_so, 64-bit regoff_t)
        emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", subject_len_off)); // window end is the whole subject (rm_eo)
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", regmatch_off + emitter.platform.regmatch_rm_eo_offset())); // REG_STARTEND window end (rm_eo)
    }
    emitter.instruction("mov rax, rdi");                                        // move the elephc pattern pointer into the preg-strip helper input register
    emitter.instruction("mov rdx, rsi");                                        // move the elephc pattern length into the preg-strip helper input register
    emitter.instruction("call __rt_preg_strip");                                // strip slash delimiters and collect supported regex flags from the elephc pattern payload
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", stripped_ptr_off)); // preserve the stripped pattern pointer for the upcoming regcomp_len() call
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", stripped_len_off)); // preserve the stripped pattern length for the upcoming regcomp_len() call
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", flags_off));  // preserve the regex flag word returned by the delimiter-strip helper for the later regcomp_len() call
    super::emit_prepare_regex_locale(emitter);
    emitter.instruction("lea rdi, [rsp]");                                      // pass the local regex_t storage as the first regcomp_len() argument
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", stripped_ptr_off)); // pass the stripped pattern pointer as the second regcomp_len() argument
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", stripped_len_off)); // pass the stripped pattern length as the third regcomp_len() argument
    emitter.instruction(&format!("mov ecx, DWORD PTR [rsp + {}]", flags_off));  // pass PCRE2 POSIX compile flags from delimiter parsing
    emitter.bl_c("pcre2_regcomp_len");                                          // compile the length-explicit PCRE pattern into the local regex_t storage
    emitter.instruction("test eax, eax");                                       // did regcomp_len() succeed and produce a compiled regex object?
    emitter.instruction("jnz __rt_preg_match_error_linux_x86_64");              // compile failed → false (regcomp set PREG_INTERNAL_ERROR)

    emitter.instruction("lea rdi, [rsp]");                                      // pass the compiled regex_t storage as the first regexec_len() argument
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", subject_ptr_off)); // pass the elephc subject pointer as the second regexec_len() argument
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // pass the elephc subject length as the third regexec_len() argument
    emitter.instruction("mov ecx, 1");                                          // request exactly one regmatch_t capture because preg_match() only needs match/no-match
    emitter.instruction(&format!("lea r8, [rsp + {}]", regmatch_off));          // pass the local regmatch_t buffer as the match output slot for regexec_len()
    emitter.instruction("mov r9d, 0x80");                                       // pass eflags = REG_STARTEND so regexec honors the resolved start window
    emitter.bl_c("pcre2_regexec_len");                                          // execute the compiled PCRE2 regex against the length-explicit subject
    emitter.instruction(&format!("mov DWORD PTR [rsp + {}], eax", regexec_result_off)); // preserve the regexec() result code across the mandatory regfree() cleanup call
    emitter.instruction("lea rdi, [rsp]");                                      // reload the compiled regex_t storage before freeing it with regfree()
    emitter.bl_c("pcre2_regfree");                                                    // release any internal PCRE2 regex resources held by the local regex_t object
    emitter.instruction(&format!("mov eax, DWORD PTR [rsp + {}]", regexec_result_off)); // reload the saved regexec() status code after regfree() clobbered caller-saved registers
    emitter.instruction("cmp eax, 17");                                         // REG_NOMATCH means a clean no-match

    emitter.instruction("je __rt_preg_match_no_linux_x86_64");
    emitter.instruction("test eax, eax");                                       // interpret a zero regexec() result as a successful regex match
    emitter.instruction("jnz __rt_preg_match_error_linux_x86_64");              // any other regexec failure → false

    emitter.instruction("mov rdx, 1");                                          // matched → int payload 1

    emitter.instruction("jmp __rt_preg_match_box_int_x");                       // box the match flag


    emitter.label("__rt_preg_match_no_linux_x86_64");
    emitter.instruction("xor edx, edx");                                        // no match → int payload 0

    emitter.instruction("jmp __rt_preg_match_box_int_x");                       // box the match flag


    emitter.label("__rt_preg_match_error_linux_x86_64");
    emitter.instruction("jmp __rt_preg_match_box_false_x");                     // error → boxed false


    emitter.label("__rt_preg_match_offset_overflow_x");
    emitter.instruction("mov edi, 1");                                          // PREG_INTERNAL_ERROR

    emitter.instruction("call elephc_pcre2_set_last_error");                    // record the error for preg_last_error()

    emitter.instruction("jmp __rt_preg_match_box_false_x");                     // positive overflow → boxed false


    emitter.label("__rt_preg_match_offset_min_x");
    emitter.instruction(&format!("add rsp, {}", stack_size));                   // release the frame before the ValueError throw

    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before throwing

    crate::codegen_support::hash_crypto::emit_throw_unknown_algorithm_value_error(
        emitter,
        "_preg_match_offset_min_msg",
        77,
    );

    emitter.label("__rt_preg_match_ret_linux_x86_64");
    emitter.instruction(&format!("add rsp, {}", stack_size));                   // release the local regex_t, regmatch_t, and subject spill storage before returning
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the regex helper completes
    emitter.instruction("ret");                                                 // return the boxed preg_match() result in the x86_64 integer result register


    emitter.label("__rt_preg_match_box_int_x");                                 // rdx = int payload → boxed int in rax

    emitter.instruction("xor eax, eax");                                        // tag 0 = int

    emitter.instruction("mov rdi, rdx");                                        // int payload

    emitter.instruction("xor esi, esi");                                        // no high payload word

    emitter.instruction("call __rt_mixed_from_value");                          // box the integer as a Mixed cell

    emitter.instruction("jmp __rt_preg_match_ret_linux_x86_64");                // share the epilogue


    emitter.label("__rt_preg_match_box_false_x");                               // boxed false in rax

    emitter.instruction("mov eax, 3");                                          // tag 3 = bool

    emitter.instruction("xor edi, edi");                                        // false payload

    emitter.instruction("xor esi, esi");                                        // no high payload word

    emitter.instruction("call __rt_mixed_from_value");                          // box false as a Mixed cell

    emitter.instruction("jmp __rt_preg_match_ret_linux_x86_64");                // share the epilogue

}

/// Emits x86_64 `__rt_preg_match_capture`, returning the match flag and `$matches` array.
fn emit_preg_match_capture_linux_x86_64(emitter: &mut Emitter) {
    let regex_t_size = emitter.platform.regex_t_size();
    let regex_re_nsub_off = emitter.platform.regex_re_nsub_offset();
    let regmatch_size = emitter.platform.regmatch_t_size();
    let regmatch_rm_eo_off = emitter.platform.regmatch_rm_eo_offset();
    let regmatches_ptr_off = regex_t_size;
    let nmatch_off = regmatches_ptr_off + 8;
    let subject_ptr_off = nmatch_off + 8;
    let subject_len_off = subject_ptr_off + 8;
    let flags_off = subject_len_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_base_off = pattern_cstr_off + 8;
    let regexec_result_off = subject_base_off + 8;
    let matches_array_off = regexec_result_off + 8;
    let group_idx_off = matches_array_off + 8;
    let max_group_off = group_idx_off + 8;
    let allow_hash_off = max_group_off + 8;
    let php_flags_off = allow_hash_off + 8;
    let capture_cell_off = php_flags_off + 8;
    let stripped_ptr_off = capture_cell_off + 8;
    let stripped_len_off = stripped_ptr_off + 8;
    let names_buf_off = stripped_len_off + 8;
    let name_idx_off = names_buf_off + 8;
    let cur_name_ptr_off = name_idx_off + 8;
    let cur_name_len_off = cur_name_ptr_off + 8;
    let start_off = cur_name_len_off + 8;
    let stack_size = (start_off + 32 + 15) & !15;

    emitter.blank();
    emitter.comment("--- runtime: preg_match_capture ---");
    emitter.label_global("__rt_preg_match_capture");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving capture helper storage
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for regex and capture spill slots
    emitter.instruction(&format!("sub rsp, {}", stack_size));                   // reserve local storage for regex_t, regmatch buffer, and matches array state
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", subject_ptr_off)); // preserve the elephc subject pointer across pattern helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", subject_len_off)); // preserve the elephc subject length across pattern helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r8", allow_hash_off)); // save the allow-named-hash flag passed by the caller
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", php_flags_off)); // preserve the PHP capture flags for the array builders
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", names_buf_off)); // default the group-name map to null until it is built
    // -- resolve the optional start offset (r9) into a REG_STARTEND window --
    emitter.instruction("mov rax, r9");                                         // copy the caller-supplied byte offset (0 when omitted)
    emitter.instruction("test rax, rax");                                       // negative offsets count back from the subject end, like php-src
    emitter.instruction("jns __rt_preg_match_capture_offset_nonneg_x");         // non-negative offsets are already absolute
    emitter.instruction("mov r10, -9223372036854775808");                       // load PHP_INT_MIN

    emitter.instruction("cmp rax, r10");                                        // php-src raises ValueError exactly for PHP_INT_MIN

    emitter.instruction("je __rt_preg_match_capture_offset_min_x");             // branch to the ValueError throw path

    emitter.instruction(&format!("add rax, QWORD PTR [rsp + {}]", subject_len_off)); // offset += subject_len for negative offsets
    emitter.instruction("cmp rax, 0");                                          // an excessive negative offset clamps to the subject start, like php-src

    emitter.instruction("jge __rt_preg_match_capture_offset_nonneg_x");
    emitter.instruction("xor eax, eax");                                        // clamp the resolved offset to zero

    emitter.label("__rt_preg_match_capture_offset_nonneg_x");
    emitter.instruction(&format!("cmp rax, QWORD PTR [rsp + {}]", subject_len_off)); // start beyond the subject end is an error, like php-src

    emitter.instruction("jg __rt_preg_match_capture_offset_overflow_x");        // positive overflow returns false + PREG_INTERNAL_ERROR

    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", start_off));  // stash the resolved start offset for the regexec window
    emitter.instruction("mov rax, rdi");                                        // move pattern pointer into preg-strip helper input register
    emitter.instruction("mov rdx, rsi");                                        // move pattern length into preg-strip helper input register
    emitter.instruction("call __rt_preg_strip");                                // strip slash delimiters and collect supported regex flags
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", stripped_ptr_off)); // save stripped pattern ptr
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", stripped_len_off)); // save stripped pattern len
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", flags_off));  // save stripped regex flags for regcomp_len

    // -- when a hash destination is permitted, record the named-group map --
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", allow_hash_off)); // reload the allow-named-hash flag
    emitter.instruction("test r8, r8");                                         // plain indexed destinations never need the name map
    emitter.instruction("jz __rt_preg_match_capture_skip_names_x");             // skip the scan for indexed destinations
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", stripped_ptr_off)); // pass the stripped pattern pointer to the group-name scanner
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", stripped_len_off)); // pass the stripped pattern length to the group-name scanner
    emitter.instruction("call __rt_preg_group_names");                          // build the name -> group-index map for named captures
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", names_buf_off)); // save the name-map buffer for the capture loops and cleanup
    emitter.label("__rt_preg_match_capture_skip_names_x");

    super::emit_prepare_regex_locale(emitter);
    emitter.instruction("lea rdi, [rsp]");                                      // pass local regex_t storage to regcomp_len
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", stripped_ptr_off)); // pass stripped pattern ptr to regcomp_len
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", stripped_len_off)); // pass stripped pattern len to regcomp_len
    emitter.instruction(&format!("mov ecx, DWORD PTR [rsp + {}]", flags_off));  // pass PCRE2 POSIX compile flags from delimiter parsing
    emitter.bl_c("pcre2_regcomp_len");                                          // compile regex through PCRE2
    emitter.instruction("test eax, eax");                                       // did regex compilation succeed?
    emitter.instruction("jnz __rt_preg_match_capture_error_linux_x86_64");      // compile failure → false + empty matches (regcomp set PREG_INTERNAL_ERROR)

    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", regex_re_nsub_off)); // load regex_t.re_nsub after successful compilation
    emitter.instruction("add r9, 1");                                           // include the full-match slot in the regmatch count
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", nmatch_off));  // save dynamic regmatch count for loops and array sizing
    emitter.instruction("mov rdi, r9");                                         // copy nmatch before scaling it to a malloc byte count
    if regmatch_size == 16 {
        emitter.instruction("shl rdi, 4");                                      // malloc bytes = nmatch * 16-byte regmatch_t slots
    } else {
        emitter.instruction("shl rdi, 3");                                      // malloc bytes = nmatch * 8-byte regmatch_t slots
    }
    emitter.bl_c("malloc");                                                     // allocate the regmatch_t vector for all capture groups
    emitter.instruction("test rax, rax");                                       // did malloc return a capture buffer?
    emitter.instruction("jz __rt_preg_match_capture_malloc_fail_linux_x86_64"); // allocation failure frees regex_t and returns false

    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", regmatches_ptr_off)); // save dynamic regmatch_t buffer pointer
    emit_preg_match_init_regmatches_x86_64(emitter, regmatches_ptr_off, nmatch_off, regmatch_size);
    emitter.instruction("lea rdi, [rsp]");                                      // pass compiled regex_t storage to regexec_len
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", subject_ptr_off)); // pass subject ptr to regexec_len
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // pass subject len to regexec_len
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", nmatch_off)); // request one regmatch slot for every capture group
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", regmatches_ptr_off)); // pass dynamic regmatch_t capture buffer
    if emitter.platform.regmatch_t_size() == 8 {
        emitter.instruction(&format!("mov r10d, DWORD PTR [rsp + {}]", start_off)); // reload resolved start offset (32-bit regoff_t window)
        emitter.instruction("mov DWORD PTR [r8], r10d");                        // REG_STARTEND window start in regmatches[0].rm_so
        emitter.instruction(&format!("mov r10d, DWORD PTR [rsp + {}]", subject_len_off)); // window end is the whole subject
        emitter.instruction(&format!("mov DWORD PTR [r8 + {}], r10d", emitter.platform.regmatch_rm_eo_offset())); // REG_STARTEND window end in regmatches[0].rm_eo
    } else {
        emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", start_off)); // reload resolved start offset (64-bit regoff_t window)
        emitter.instruction("mov QWORD PTR [r8], r10");                         // REG_STARTEND window start in regmatches[0].rm_so
        emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", subject_len_off)); // window end is the whole subject
        emitter.instruction(&format!("mov QWORD PTR [r8 + {}], r10", emitter.platform.regmatch_rm_eo_offset())); // REG_STARTEND window end in regmatches[0].rm_eo
    }
    emitter.instruction("mov r9d, 0x80");                                       // pass eflags = REG_STARTEND so regexec honors the resolved start window
    emitter.bl_c("pcre2_regexec_len");                                          // execute regex and fill capture offsets
    emitter.instruction(&format!("mov DWORD PTR [rsp + {}], eax", regexec_result_off)); // save regexec status across regfree
    emitter.instruction("lea rdi, [rsp]");                                      // reload regex_t storage for regfree
    emitter.bl_c("pcre2_regfree");                                                    // release compiled regex resources
    emitter.instruction(&format!("mov eax, DWORD PTR [rsp + {}]", regexec_result_off)); // reload saved regexec status
    emitter.instruction("cmp eax, 17");                                         // REG_NOMATCH means a clean no-match

    emitter.instruction("je __rt_preg_match_capture_no_match_linux_x86_64");    // no match frees capture storage and returns an empty array

    emitter.instruction("test eax, eax");                                       // was there a successful regex match?
    emitter.instruction("jnz __rt_preg_match_capture_error_linux_x86_64");      // any other regexec failure → false + empty matches


    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", nmatch_off));  // reload the dynamic regmatch count
    emitter.instruction("sub r9, 1");                                           // start scanning from the last compiled capture slot
    emitter.label("__rt_preg_match_capture_scan_linux_x86_64");
    emitter.instruction("mov r10, r9");                                         // copy capture index before scaling
    emitter.instruction(&format!("imul r10, {}", regmatch_size));               // scale capture index to native regmatch_t stride
    emitter.instruction(&format!("mov r12, QWORD PTR [rsp + {}]", regmatches_ptr_off)); // load dynamic capture buffer base
    emitter.instruction("add r10, r12");                                        // compute address of this regmatch_t slot
    emit_x86_load_regoff_from_index(emitter, "r11", "r10", 0, regmatch_size);
    emitter.instruction("cmp r11, 0");                                          // check whether this capture participated
    emitter.instruction("jge __rt_preg_match_capture_scan_found_linux_x86_64"); // use this as the highest emitted capture
    emitter.instruction("test r9, r9");                                         // have we reached the full-match slot?
    emitter.instruction("jz __rt_preg_match_capture_scan_found_linux_x86_64");  // keep at least the full match after successful regexec
    emitter.instruction("sub r9, 1");                                           // move to the previous capture slot
    emitter.instruction("jmp __rt_preg_match_capture_scan_linux_x86_64");       // continue searching for the highest populated capture
    emitter.label("__rt_preg_match_capture_scan_found_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", php_flags_off)); // reload flags before choosing the visible capture count
    emitter.instruction(&format!("test r10, {}", PREG_UNMATCHED_AS_NULL));      // unmatched-null keeps trailing unmatched groups
    emitter.instruction("jz __rt_preg_match_capture_max_group_linux_x86_64");   // default mode keeps the scanned highest match
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", nmatch_off));  // include every compiled capture in unmatched-null mode
    emitter.instruction("sub r9, 1");                                           // convert the capture count to the last index
    emitter.label("__rt_preg_match_capture_max_group_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", max_group_off)); // save highest capture index to materialize

    // -- choose between an indexed array and a named-group associative hash --
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", allow_hash_off)); // reload the allow-named-hash flag
    emitter.instruction("test r9, r9");                                         // plain destinations keep the contiguous indexed layout
    emitter.instruction("jz __rt_preg_match_capture_build_indexed_x");          // fall back to the indexed builder
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", names_buf_off)); // reload the group-name map buffer
    emitter.instruction("test r10, r10");                                       // no map (allocation failure) falls back to indexed
    emitter.instruction("jz __rt_preg_match_capture_build_indexed_x");          // fall back to the indexed builder
    emitter.instruction("mov r11d, DWORD PTR [r10]");                           // load the recorded named-group count
    emitter.instruction("test r11d, r11d");                                     // no named groups falls back to indexed
    emitter.instruction("jz __rt_preg_match_capture_build_indexed_x");          // fall back to the indexed builder
    emit_preg_match_capture_build_hash_x86_64(
        emitter,
        nmatch_off,
        max_group_off,
        group_idx_off,
        matches_array_off,
        php_flags_off,
        names_buf_off,
        name_idx_off,
        cur_name_ptr_off,
        cur_name_len_off,
        regmatches_ptr_off,
        subject_ptr_off,
        regmatch_rm_eo_off,
        regmatch_size,
    );

    emitter.label("__rt_preg_match_capture_build_indexed_x");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", nmatch_off)); // allocate enough slots for every compiled capture
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", php_flags_off)); // reload the PHP capture flags
    emitter.instruction(&format!("test r9, {}", PREG_CAPTURE_BOXED_FLAGS));     // select boxed slots for offset pairs or null captures
    emitter.instruction("jnz __rt_preg_match_capture_indexed_boxed_alloc_x");   // use Mixed cells when flags require them
    emitter.instruction("mov rsi, 16");                                         // plain captures keep pointer/length string slots
    emitter.instruction("jmp __rt_preg_match_capture_indexed_alloc_x");         // allocate the plain string array
    emitter.label("__rt_preg_match_capture_indexed_boxed_alloc_x");
    emitter.instruction("mov rsi, 8");                                          // boxed captures use one Mixed-cell pointer per slot
    emitter.label("__rt_preg_match_capture_indexed_alloc_x");
    emitter.instruction("call __rt_array_new");                                 // allocate the indexed matches array
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", matches_array_off)); // save matches array pointer across pushes
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", php_flags_off)); // reload flags after the allocation call
    emitter.instruction(&format!("test r9, {}", PREG_CAPTURE_BOXED_FLAGS));     // recheck whether slots must hold Mixed cells
    emitter.instruction("jz __rt_preg_match_capture_indexed_init_x");           // plain arrays need no metadata change
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", matches_array_off)); // reload the new array for its slot stamp
    super::preg_match_all_capture::emit_stamp_mixed_x86_64(emitter, "rax");
    emitter.label("__rt_preg_match_capture_indexed_init_x");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", group_idx_off)); // start with capture index zero
    emitter.label("__rt_preg_match_capture_group_loop_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", group_idx_off)); // reload current capture index
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", max_group_off)); // reload highest capture index
    emitter.instruction("cmp r9, r8");                                          // have all required captures been materialized?
    emitter.instruction("jg __rt_preg_match_capture_success_linux_x86_64");     // finish after the highest populated capture
    emitter.instruction("mov r10, r9");                                         // copy capture index before scaling
    emitter.instruction(&format!("imul r10, {}", regmatch_size));               // scale capture index to native regmatch_t stride
    emitter.instruction(&format!("mov r12, QWORD PTR [rsp + {}]", regmatches_ptr_off)); // load dynamic capture buffer base
    emitter.instruction("add r10, r12");                                        // compute address of this regmatch_t slot
    emit_x86_load_regoff_from_index(emitter, "r11", "r10", 0, regmatch_size);
    emit_x86_load_regoff_from_index(
        emitter,
        "rcx",
        "r10",
        regmatch_rm_eo_off,
        regmatch_size,
    );
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", php_flags_off)); // reload the PHP capture flags
    emitter.instruction(&format!("test r9, {}", PREG_CAPTURE_BOXED_FLAGS));     // select the flagged capture-value builder
    emitter.instruction("jnz __rt_preg_match_capture_boxed_value_x");           // build a string, null, or offset pair
    emitter.instruction("cmp r11, 0");                                          // detect unmatched captures before the highest populated slot
    emitter.instruction("jl __rt_preg_match_capture_empty_string_linux_x86_64"); // emit PHP's empty string for an interior unmatched capture
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", subject_ptr_off)); // reload subject base
    emitter.instruction("add rsi, r11");                                        // compute capture string pointer
    emitter.instruction("mov rdx, rcx");                                        // copy capture end offset before subtracting start
    emitter.instruction("sub rdx, r11");                                        // capture length = rm_eo - rm_so
    emitter.instruction("jmp __rt_preg_match_capture_push_linux_x86_64");       // append this capture string
    emitter.label("__rt_preg_match_capture_empty_string_linux_x86_64");
    emitter.instruction("xor esi, esi");                                        // empty unmatched capture has a null pointer
    emitter.instruction("xor edx, edx");                                        // empty unmatched capture has zero length
    emitter.label("__rt_preg_match_capture_push_linux_x86_64");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", matches_array_off)); // reload matches array pointer
    emitter.instruction("call __rt_array_push_str");                            // append capture string to matches array
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", matches_array_off)); // save possibly-grown matches array pointer
    emitter.instruction("jmp __rt_preg_match_capture_group_next_linux_x86_64"); // advance after the plain string push
    emitter.label("__rt_preg_match_capture_boxed_value_x");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", subject_ptr_off)); // pass the full subject for absolute capture offsets
    emitter.instruction("mov rsi, r11");                                        // pass the capture start offset
    emitter.instruction("mov rdx, rcx");                                        // pass the capture end offset
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", php_flags_off)); // pass the PHP capture flags
    emitter.instruction("call __rt_preg_match_capture_value");                  // build the flagged Mixed capture value
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", capture_cell_off)); // preserve the owned cell across the array push
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", matches_array_off)); // reload the destination array
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", capture_cell_off)); // pass the boxed capture value
    emitter.instruction("call __rt_array_push_refcounted");                     // retain and append the boxed value
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", matches_array_off)); // save possibly-grown matches array pointer
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", php_flags_off)); // reload flags to identify raw pair results
    emitter.instruction(&format!("mov r8, {}", PREG_MATCH_RAW_PAIRS | PREG_OFFSET_CAPTURE)); // load the raw-pair mask
    emitter.instruction("and r9, r8");                                          // isolate raw-pair and offset-capture bits
    emitter.instruction("cmp r9, r8");                                          // both bits identify a raw pair pointer
    emitter.instruction("jne __rt_preg_match_capture_release_mixed_x");         // other flagged values are Mixed cells
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", capture_cell_off)); // reload the owned raw pair
    emitter.instruction("call __rt_decref_array");                              // drop the local pair reference after retention
    emitter.instruction("jmp __rt_preg_match_capture_group_next_linux_x86_64"); // finish the raw-pair iteration
    emitter.label("__rt_preg_match_capture_release_mixed_x");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", capture_cell_off)); // reload the helper-owned cell
    emitter.instruction("call __rt_decref_mixed");                              // drop the local reference after the array retained it
    emitter.label("__rt_preg_match_capture_group_next_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", group_idx_off)); // reload capture index after helper calls
    emitter.instruction("add r9, 1");                                           // advance to next capture index
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", group_idx_off)); // save next capture index
    emitter.instruction("jmp __rt_preg_match_capture_group_loop_linux_x86_64"); // continue materializing captures

    emitter.label("__rt_preg_match_capture_success_linux_x86_64");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", regmatches_ptr_off)); // reload dynamic capture buffer for cleanup
    emitter.bl_c("free");                                                       // free the dynamic regmatch_t vector before returning matches
    emitter.instruction("mov rdx, 1");                                          // report that preg_match found a match (int payload 1)

    emitter.instruction("jmp __rt_preg_match_capture_box_int_x");               // box the flag; the trampoline reloads the matches array into rdx


    emitter.label("__rt_preg_match_capture_no_match_linux_x86_64");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", regmatches_ptr_off)); // reload dynamic capture buffer for the no-match cleanup path
    emitter.bl_c("free");                                                       // free the dynamic regmatch_t vector before returning an empty matches array
    emitter.instruction("jmp __rt_preg_match_capture_empty_linux_x86_64");      // allocate and return the empty matches array

    emitter.label("__rt_preg_match_capture_malloc_fail_linux_x86_64");
    emitter.instruction("lea rdi, [rsp]");                                      // reload regex_t storage after capture-buffer allocation failed
    emitter.bl_c("pcre2_regfree");                                              // free compiled regex resources before returning false

    emitter.instruction("mov edi, 1");                                          // PREG_INTERNAL_ERROR

    emitter.instruction("call elephc_pcre2_set_last_error");                    // record the allocation failure for preg_last_error()

    emitter.instruction("jmp __rt_preg_match_capture_error_linux_x86_64");      // allocation failure → false + empty matches


    emitter.label("__rt_preg_match_capture_offset_overflow_x");
    emitter.instruction("mov edi, 1");                                          // PREG_INTERNAL_ERROR

    emitter.instruction("call elephc_pcre2_set_last_error");                    // record the overflow for preg_last_error()

    emitter.instruction("jmp __rt_preg_match_capture_error_linux_x86_64");      // positive offset overflow → false + empty matches


    emitter.label("__rt_preg_match_capture_offset_min_x");
    emitter.instruction(&format!("add rsp, {}", stack_size));                   // release the frame before the ValueError throw

    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before throwing

    crate::codegen_support::hash_crypto::emit_throw_unknown_algorithm_value_error(
        emitter,
        "_preg_match_offset_min_msg",
        77,
    );

    emitter.label("__rt_preg_match_capture_error_linux_x86_64");
    emitter.instruction("xor edi, edi");                                        // empty array capacity for the error paths

    emitter.instruction("mov esi, 16");                                         // empty matches array still uses string slot metadata

    emitter.instruction("call __rt_array_new");                                 // allocate empty indexed string matches array

    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", matches_array_off)); // stash the empty matches array for the boxing trampoline

    emitter.instruction("jmp __rt_preg_match_capture_box_false_x");             // error → boxed false + empty matches


    emitter.label("__rt_preg_match_capture_empty_linux_x86_64");
    emitter.instruction("xor edi, edi");                                        // empty array capacity for the no-match path

    emitter.instruction("mov esi, 16");                                         // empty matches array still uses string slot metadata

    emitter.instruction("call __rt_array_new");                                 // allocate empty indexed string matches array

    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", matches_array_off)); // stash the empty matches array for the boxing trampoline

    emitter.instruction("xor edx, edx");                                        // report no match (int payload 0)

    emitter.instruction("jmp __rt_preg_match_capture_box_int_x");               // box the flag; the trampoline reloads the matches array into rdx


    emitter.label("__rt_preg_match_capture_box_int_x");                         // rdx = int payload → boxed int in rax, matches array in rdx

    emitter.instruction("xor eax, eax");                                        // tag 0 = int

    emitter.instruction("mov rdi, rdx");                                        // int payload

    emitter.instruction("xor esi, esi");                                        // no high payload word

    emitter.instruction("call __rt_mixed_from_value");                          // box the integer as a Mixed cell

    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", matches_array_off)); // return matches array pointer in rdx

    emitter.instruction("jmp __rt_preg_match_capture_ret_linux_x86_64");        // share helper epilogue


    emitter.label("__rt_preg_match_capture_box_false_x");                       // boxed false in rax, matches array in rdx

    emitter.instruction("mov eax, 3");                                          // tag 3 = bool

    emitter.instruction("xor edi, edi");                                        // false payload

    emitter.instruction("xor esi, esi");                                        // no high payload word

    emitter.instruction("call __rt_mixed_from_value");                          // box false as a Mixed cell

    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", matches_array_off)); // return matches array pointer in rdx

    emitter.instruction("jmp __rt_preg_match_capture_ret_linux_x86_64");        // share helper epilogue


    emitter.label("__rt_preg_match_capture_ret_linux_x86_64");
    // -- free the group-name map (if any) before returning, preserving the results --
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", cur_name_ptr_off)); // stash the match flag across the free call
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", cur_name_len_off)); // stash the matches array/hash pointer across the free call
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", names_buf_off)); // reload the group-name map buffer
    emitter.instruction("test rdi, rdi");                                       // skip the free when no name map was allocated
    emitter.instruction("jz __rt_preg_match_capture_ret_free_done_x");          // nothing to release for indexed destinations
    emitter.bl_c("free");                                                       // release the scratch group-name map buffer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", names_buf_off)); // clear the freed pointer to avoid any double free
    emitter.label("__rt_preg_match_capture_ret_free_done_x");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", cur_name_ptr_off)); // restore the match flag
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", cur_name_len_off)); // restore the matches array/hash pointer
    emitter.instruction(&format!("add rsp, {}", stack_size));                   // release capture helper local storage
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return match flag in rax and matches array in rdx
}

/// Emits the x86_64 named-group hash builder for `__rt_preg_match_capture`.
///
/// Builds a Mixed-valued associative hash containing the numeric captures `0..=max_group`
/// under integer keys plus every named capture under its string key, so `$m['name']` reads
/// resolve through `__rt_hash_get`. Each substring is boxed through `__rt_mixed_from_value`
/// (tag in `rax`, value_lo/value_hi in `rdi`/`rsi` per the SysV runtime convention), which
/// persists the bytes, and inserted with `__rt_hash_set`, which takes ownership of the boxed
/// value. The finished hash is left in `matches_array_off`; control jumps to the shared
/// success epilogue which frees the regmatch vector and returns.
#[allow(clippy::too_many_arguments)]
fn emit_preg_match_capture_build_hash_x86_64(
    emitter: &mut Emitter,
    nmatch_off: usize,
    max_group_off: usize,
    group_idx_off: usize,
    matches_array_off: usize,
    php_flags_off: usize,
    names_buf_off: usize,
    name_idx_off: usize,
    cur_name_ptr_off: usize,
    cur_name_len_off: usize,
    regmatches_ptr_off: usize,
    subject_base_off: usize,
    regmatch_rm_eo_off: usize,
    regmatch_size: usize,
) {
    // -- allocate a Mixed-valued hash sized for the captures plus the named entries --
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", nmatch_off)); // request one bucket per compiled capture group
    emitter.instruction("add rdi, 8");                                          // reserve extra capacity for the named-key entries
    emitter.instruction("mov esi, 7");                                          // value_type 7 = boxed Mixed hash slots
    emitter.instruction("call __rt_hash_new");                                  // allocate the associative matches hash
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", matches_array_off)); // reuse the matches slot to hold the hash pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", group_idx_off)); // start inserting from capture index zero

    // -- insert the numeric captures 0..=max_group under integer keys --
    emitter.label("__rt_preg_match_capture_hash_int_loop_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", group_idx_off)); // reload the current capture index
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", max_group_off)); // reload the highest populated capture index
    emitter.instruction("cmp r9, r8");                                          // have all numeric captures been inserted?
    emitter.instruction("jg __rt_preg_match_capture_hash_named_linux_x86_64");  // move on to the named captures once done
    emitter.instruction("mov r10, r9");                                         // copy the capture index before scaling to a regmatch offset
    emitter.instruction(&format!("imul r10, {}", regmatch_size));               // scale the capture index to the native regmatch_t stride
    emitter.instruction(&format!("mov r12, QWORD PTR [rsp + {}]", regmatches_ptr_off)); // load the dynamic regmatch_t buffer base
    emitter.instruction("add r10, r12");                                        // compute the address of this regmatch_t slot
    emit_x86_load_regoff_from_index(emitter, "r11", "r10", 0, regmatch_size);
    emit_x86_load_regoff_from_index(emitter, "rcx", "r10", regmatch_rm_eo_off, regmatch_size);
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", subject_base_off)); // pass the full subject for absolute capture offsets
    emitter.instruction("mov rsi, r11");                                        // pass the numeric capture start offset
    emitter.instruction("mov rdx, rcx");                                        // pass the numeric capture end offset
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", php_flags_off)); // pass the PHP capture flags
    emitter.instruction("call __rt_preg_match_capture_value");                  // build the string, null, or offset pair
    emitter.instruction("mov rcx, rax");                                        // value_lo = the owned Mixed capture value
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", matches_array_off)); // reload the matches hash pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", group_idx_off)); // key_lo = the numeric capture index
    emitter.instruction("mov rdx, -1");                                         // key_hi = -1 marks an integer hash key
    emitter.instruction("xor r8d, r8d");                                        // boxed Mixed values leave the high word empty
    emitter.instruction("mov r9d, 7");                                          // value_tag 7 = boxed Mixed payload
    emitter.instruction("call __rt_hash_set");                                  // insert the numeric capture into the hash
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", matches_array_off)); // save the possibly-grown hash pointer
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", group_idx_off)); // reload the capture index after the helper calls
    emitter.instruction("add r9, 1");                                           // advance to the next capture index
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", group_idx_off)); // save the next capture index
    emitter.instruction("jmp __rt_preg_match_capture_hash_int_loop_linux_x86_64"); // continue inserting numeric captures

    // -- insert each named capture under its string key --
    emitter.label("__rt_preg_match_capture_hash_named_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", name_idx_off)); // start from the first named-group entry
    emitter.label("__rt_preg_match_capture_hash_named_loop_linux_x86_64");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", names_buf_off)); // reload the name-map buffer base
    emitter.instruction("mov r10d, DWORD PTR [r9]");                            // reload the recorded named-group count
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", name_idx_off)); // reload the current named-entry index
    emitter.instruction("cmp r11, r10");                                        // have all named captures been inserted?
    emitter.instruction("jae __rt_preg_match_capture_hash_done_linux_x86_64");  // finish once every named entry is materialized
    emitter.instruction("mov r12, r11");                                        // copy the entry index before scaling to the entry stride
    emitter.instruction("shl r12, 4");                                          // scale the entry index by the 16-byte entry stride
    emitter.instruction("add r12, r9");                                         // advance to this entry from the buffer base
    emitter.instruction("add r12, 8");                                          // skip the 8-byte header to the entry payload
    emitter.instruction("mov r13, QWORD PTR [r12]");                            // load the entry name pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r13", cur_name_ptr_off)); // preserve the name pointer across the boxing helper
    emitter.instruction("mov r13d, DWORD PTR [r12 + 8]");                       // load the entry name length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r13", cur_name_len_off)); // preserve the name length across the boxing helper
    emitter.instruction("mov r13d, DWORD PTR [r12 + 12]");                      // load the entry capture-group index
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", max_group_off)); // reload the highest populated capture index
    emitter.instruction("cmp r13, r10");                                        // is this named group beyond the populated captures?
    emitter.instruction("jg __rt_preg_match_capture_hash_named_skip_linux_x86_64"); // PHP omits trailing unmatched named groups
    emitter.instruction(&format!("imul r13, {}", regmatch_size));               // scale the group index to the native regmatch_t stride
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", regmatches_ptr_off)); // load the dynamic regmatch_t buffer base
    emitter.instruction("add r13, r10");                                        // compute the address of the group's regmatch_t slot
    emit_x86_load_regoff_from_index(emitter, "r11", "r13", 0, regmatch_size);
    emit_x86_load_regoff_from_index(emitter, "rcx", "r13", regmatch_rm_eo_off, regmatch_size);
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", subject_base_off)); // pass the full subject for absolute capture offsets
    emitter.instruction("mov rsi, r11");                                        // pass the named capture start offset
    emitter.instruction("mov rdx, rcx");                                        // pass the named capture end offset
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", php_flags_off)); // pass the PHP capture flags
    emitter.instruction("call __rt_preg_match_capture_value");                  // build the string, null, or offset pair
    emitter.instruction("mov rcx, rax");                                        // value_lo = the owned Mixed capture value
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", matches_array_off)); // reload the matches hash pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", cur_name_ptr_off)); // key_lo = the named-group name pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", cur_name_len_off)); // key_hi = the name length marks a string key
    emitter.instruction("xor r8d, r8d");                                        // boxed Mixed values leave the high word empty
    emitter.instruction("mov r9d, 7");                                          // value_tag 7 = boxed Mixed payload
    emitter.instruction("call __rt_hash_set");                                  // insert the named capture into the hash
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", matches_array_off)); // save the possibly-grown hash pointer
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", name_idx_off)); // reload the named-entry index after the helper calls
    emitter.instruction("add r11, 1");                                          // advance to the next named entry
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r11", name_idx_off)); // save the next named-entry index
    emitter.instruction("jmp __rt_preg_match_capture_hash_named_loop_linux_x86_64"); // continue inserting named captures

    emitter.label("__rt_preg_match_capture_hash_named_skip_linux_x86_64");
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", name_idx_off)); // reload the named-entry index for a skipped trailing group
    emitter.instruction("add r11, 1");                                          // advance past the omitted trailing named group
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r11", name_idx_off)); // save the next named-entry index
    emitter.instruction("jmp __rt_preg_match_capture_hash_named_loop_linux_x86_64"); // continue scanning the remaining named captures

    emitter.label("__rt_preg_match_capture_hash_done_linux_x86_64");
    emitter.instruction("jmp __rt_preg_match_capture_success_linux_x86_64");    // share the success epilogue (frees the regmatch vector)
}

/// Prefills x86_64 regmatch slots with unmatched sentinels before regexec.
fn emit_preg_match_init_regmatches_x86_64(
    emitter: &mut Emitter,
    regmatches_ptr_off: usize,
    nmatch_off: usize,
    regmatch_size: usize,
) {
    emitter.instruction("mov r9, -1");                                          // prepare unmatched sentinel for capture slots
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", regmatches_ptr_off)); // load dynamic regmatch_t buffer base
    emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", nmatch_off)); // load dynamic regmatch slot count
    emitter.instruction("xor r12d, r12d");                                      // initialize regmatch initialization index
    emitter.label("__rt_preg_match_capture_init_loop_linux_x86_64");
    emitter.instruction("cmp r12, r11");                                        // have all dynamic regmatch slots been initialized?
    emitter.instruction("jge __rt_preg_match_capture_init_done_linux_x86_64");  // stop once every slot has an unmatched sentinel
    emitter.instruction("mov r13, r12");                                        // copy index before scaling to native regmatch_t size
    emitter.instruction(&format!("imul r13, {}", regmatch_size));               // scale index by the target regmatch_t stride
    emitter.instruction("add r13, r10");                                        // compute the current dynamic regmatch slot address
    emitter.instruction("mov QWORD PTR [r13], r9");                             // mark the capture start offset as unmatched before regexec
    emitter.instruction("add r12, 1");                                          // advance to the next capture slot
    emitter.instruction("jmp __rt_preg_match_capture_init_loop_linux_x86_64");  // continue initializing dynamic capture slots
    emitter.label("__rt_preg_match_capture_init_done_linux_x86_64");
}

/// Loads an x86_64 regoff_t field from a dynamically addressed regmatch slot.
fn emit_x86_load_regoff_from_index(
    emitter: &mut Emitter,
    dst: &str,
    addr_reg: &str,
    field_off: usize,
    regmatch_size: usize,
) {
    let suffix = if field_off == 0 {
        String::new()
    } else {
        format!(" + {field_off}")
    };
    if regmatch_size == 16 {
        emitter.instruction(&format!("mov {dst}, QWORD PTR [{addr_reg}{suffix}]")); // load native 64-bit regoff_t from computed regmatch slot
    } else {
        emitter.instruction(&format!("movsxd {dst}, DWORD PTR [{addr_reg}{suffix}]")); // sign-extend native 32-bit regoff_t from computed slot
    }
}

/// Emits the x86_64 capture-value builder shared by indexed and named-hash results.
/// Input: rdi=subject base, rsi=rm_so, rdx=rm_eo, rcx=PHP flags.
/// Output: rax=an owned Mixed capture value, or a raw pair pointer for indexed destinations.
fn emit_preg_match_capture_value_linux_x86_64(emitter: &mut Emitter) {
    let subject_off = 0;
    let start_off = 8;
    let end_off = 16;
    let flags_off = 24;
    let pair_off = 32;
    let piece_ptr_off = 40;
    let piece_len_off = 48;
    let piece_abs_off = 56;
    let cell_off = 64;
    let stack_size = 80;

    emitter.blank();
    emitter.comment("--- runtime: preg_match_capture_value ---");
    emitter.label_global("__rt_preg_match_capture_value");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the capture-value frame
    emitter.instruction(&format!("sub rsp, {}", stack_size));                   // reserve capture-value spill slots
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdi", subject_off)); // save the full subject base
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rsi", start_off));  // save the capture start offset
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", end_off));    // save the capture end offset
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", flags_off));  // save the PHP capture flags

    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", start_off));  // load the capture start
    emitter.instruction("cmp rax, 0");                                          // negative starts mark unmatched groups
    emitter.instruction("jl __rt_preg_capture_value_unmatched_x");              // use the unmatched representation
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", piece_abs_off)); // matched offsets are already absolute
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", subject_off)); // load the subject base
    emitter.instruction("add rdi, rax");                                        // compute the capture string pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdi", piece_ptr_off)); // save the capture string pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", end_off));    // load the capture end
    emitter.instruction("sub rdx, rax");                                        // compute the capture byte length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", piece_len_off)); // save the capture byte length
    emitter.instruction("jmp __rt_preg_capture_value_flags_x");                 // select the flagged result shape
    emitter.label("__rt_preg_capture_value_unmatched_x");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], -1", piece_abs_off)); // unmatched groups report offset -1
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", piece_ptr_off)); // unmatched strings have no source pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", piece_len_off)); // unmatched strings have zero length
    emitter.label("__rt_preg_capture_value_flags_x");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", flags_off));  // reload the PHP capture flags
    emitter.instruction(&format!("test rax, {}", PREG_OFFSET_CAPTURE));         // check for offset-pair results
    emitter.instruction("jnz __rt_preg_capture_value_pair_x");                  // build a two-element pair when requested

    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", start_off));  // reload the capture start
    emitter.instruction("cmp rax, 0");                                          // only unmatched groups can become null
    emitter.instruction("jge __rt_preg_capture_value_string_x");                // matched groups always box their string
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", flags_off));  // reload flags for the null check
    emitter.instruction(&format!("test rax, {}", PREG_UNMATCHED_AS_NULL));      // check for unmatched-null results
    emitter.instruction("jz __rt_preg_capture_value_string_x");                 // default unmatched groups are empty strings
    emitter.instruction("mov rax, 8");                                          // runtime tag 8 = null
    emitter.instruction("xor edi, edi");                                        // null has no low payload
    emitter.instruction("xor esi, esi");                                        // null has no high payload
    emitter.instruction("jmp __rt_preg_capture_value_box_single_x");            // box the null value
    emitter.label("__rt_preg_capture_value_string_x");
    emitter.instruction("mov rax, 1");                                          // runtime tag 1 = string
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", piece_ptr_off)); // load the string payload
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", piece_len_off)); // load the string length
    emitter.label("__rt_preg_capture_value_box_single_x");
    emitter.instruction("call __rt_mixed_from_value");                          // box the string or null
    emitter.instruction("jmp __rt_preg_capture_value_ret_x");                   // return the owned cell

    emitter.label("__rt_preg_capture_value_pair_x");
    emitter.instruction("mov edi, 2");                                          // pair capacity = string and offset
    emitter.instruction("mov esi, 8");                                          // pair slots hold Mixed-cell pointers
    emitter.instruction("call __rt_array_new");                                 // allocate the pair array
    super::preg_match_all_capture::emit_stamp_mixed_x86_64(emitter, "rax");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", pair_off));   // save the pair across boxing calls
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", start_off));  // reload the capture start
    emitter.instruction("cmp rax, 0");                                          // only unmatched groups can become null
    emitter.instruction("jge __rt_preg_capture_value_pair_string_x");           // matched groups box their string
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", flags_off));  // reload flags for the null check
    emitter.instruction(&format!("test rax, {}", PREG_UNMATCHED_AS_NULL));      // check for unmatched-null pairs
    emitter.instruction("jz __rt_preg_capture_value_pair_string_x");            // default pairs start with an empty string
    emitter.instruction("mov rax, 8");                                          // runtime tag 8 = null
    emitter.instruction("xor edi, edi");                                        // null has no low payload
    emitter.instruction("xor esi, esi");                                        // null has no high payload
    emitter.instruction("jmp __rt_preg_capture_value_pair_box_string_x");       // box the null string half
    emitter.label("__rt_preg_capture_value_pair_string_x");
    emitter.instruction("mov rax, 1");                                          // runtime tag 1 = string
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", piece_ptr_off)); // load the string payload
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", piece_len_off)); // load the string length
    emitter.label("__rt_preg_capture_value_pair_box_string_x");
    emitter.instruction("call __rt_mixed_from_value");                          // box the string-or-null half
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", pair_off));    // reload the pair array
    emitter.instruction("mov QWORD PTR [r9 + 24], rax");                        // transfer the owned cell into pair[0]
    emitter.instruction("mov QWORD PTR [r9], 1");                               // publish the first pair element
    emitter.instruction("xor eax, eax");                                        // runtime tag 0 = integer
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", piece_abs_off)); // load the absolute or unmatched offset
    emitter.instruction("xor esi, esi");                                        // integer high word is zero
    emitter.instruction("call __rt_mixed_from_value");                          // box the offset integer
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", pair_off));    // reload the pair array
    emitter.instruction("mov QWORD PTR [r9 + 32], rax");                        // transfer the owned cell into pair[1]
    emitter.instruction("mov QWORD PTR [r9], 2");                               // publish the complete pair
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", flags_off));  // reload flags for the destination representation
    emitter.instruction(&format!("test rax, {}", PREG_MATCH_RAW_PAIRS));        // raw indexed destinations need the pair pointer itself
    emitter.instruction("jz __rt_preg_capture_value_box_pair_x");               // boxed destinations need a Mixed array cell
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", pair_off));   // return the owned raw pair pointer
    emitter.instruction("jmp __rt_preg_capture_value_ret_x");                   // skip boxing for raw indexed destinations
    emitter.label("__rt_preg_capture_value_box_pair_x");
    emitter.instruction("mov rax, 4");                                          // runtime tag 4 = indexed array
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", pair_off));   // load the pair pointer
    emitter.instruction("xor esi, esi");                                        // array payloads use one word
    emitter.instruction("call __rt_mixed_from_value");                          // retain and box the pair for the caller
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", cell_off));   // preserve the outer cell across cleanup
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", pair_off));   // reload the original pair reference
    emitter.instruction("call __rt_decref_array");                              // drop it after the outer cell retained the pair
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", cell_off));   // restore the outer capture cell
    emitter.label("__rt_preg_capture_value_ret_x");
    emitter.instruction(&format!("add rsp, {}", stack_size));                   // release the capture-value frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the owned Mixed cell
}

/// Emits the ARM64 capture-value builder shared by indexed and named-hash results.
/// Input: x0=subject base, x1=rm_so, x2=rm_eo, x3=PHP flags.
/// Output: x0=an owned Mixed capture value, or a raw pair pointer for indexed destinations.
fn emit_preg_match_capture_value_arm64(emitter: &mut Emitter) {
    let subject_off = 0;
    let start_off = 8;
    let end_off = 16;
    let flags_off = 24;
    let pair_off = 32;
    let piece_ptr_off = 40;
    let piece_len_off = 48;
    let piece_abs_off = 56;
    let cell_off = 64;
    let stack_size = 96;
    let save_off = 80;

    emitter.blank();
    emitter.comment("--- runtime: preg_match_capture_value ---");
    emitter.label_global("__rt_preg_match_capture_value");
    emitter.instruction(&format!("sub sp, sp, #{}", stack_size));               // reserve the capture-value frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", save_off));         // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_off));                // establish the capture-value frame pointer
    emitter.instruction(&format!("str x0, [sp, #{}]", subject_off));            // save the full subject base
    emitter.instruction(&format!("str x1, [sp, #{}]", start_off));              // save the capture start offset
    emitter.instruction(&format!("str x2, [sp, #{}]", end_off));                // save the capture end offset
    emitter.instruction(&format!("str x3, [sp, #{}]", flags_off));              // save the PHP capture flags

    emitter.instruction(&format!("ldr x9, [sp, #{}]", start_off));              // load the capture start
    emitter.instruction("cmp x9, #0");                                          // negative starts mark unmatched groups
    emitter.instruction("b.lt __rt_preg_capture_value_unmatched_arm64");        // use the unmatched representation
    emitter.instruction(&format!("str x9, [sp, #{}]", piece_abs_off));          // matched offsets are already absolute
    emitter.instruction(&format!("ldr x10, [sp, #{}]", subject_off));           // load the subject base
    emitter.instruction("add x10, x10, x9");                                    // compute the capture string pointer
    emitter.instruction(&format!("str x10, [sp, #{}]", piece_ptr_off));         // save the capture string pointer
    emitter.instruction(&format!("ldr x11, [sp, #{}]", end_off));               // load the capture end
    emitter.instruction("sub x11, x11, x9");                                    // compute the capture byte length
    emitter.instruction(&format!("str x11, [sp, #{}]", piece_len_off));         // save the capture byte length
    emitter.instruction("b __rt_preg_capture_value_flags_arm64");               // select the flagged result shape
    emitter.label("__rt_preg_capture_value_unmatched_arm64");
    emitter.instruction(&format!("mov x9, #-1"));                               // unmatched groups report offset -1
    emitter.instruction(&format!("str x9, [sp, #{}]", piece_abs_off));          // save the unmatched offset
    emitter.instruction(&format!("str xzr, [sp, #{}]", piece_ptr_off));         // unmatched strings have no source pointer
    emitter.instruction(&format!("str xzr, [sp, #{}]", piece_len_off));         // unmatched strings have zero length
    emitter.label("__rt_preg_capture_value_flags_arm64");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", flags_off));              // reload the PHP capture flags
    emitter.instruction(&format!("tst x9, #{}", PREG_OFFSET_CAPTURE));          // check for offset-pair results
    emitter.instruction("b.ne __rt_preg_capture_value_pair_arm64");             // build a two-element pair when requested

    emitter.instruction(&format!("ldr x9, [sp, #{}]", start_off));              // reload the capture start
    emitter.instruction("cmp x9, #0");                                          // only unmatched groups can become null
    emitter.instruction("b.ge __rt_preg_capture_value_string_arm64");           // matched groups always box their string
    emitter.instruction(&format!("ldr x9, [sp, #{}]", flags_off));              // reload flags for the null check
    emitter.instruction(&format!("tst x9, #{}", PREG_UNMATCHED_AS_NULL));       // check for unmatched-null results
    emitter.instruction("b.eq __rt_preg_capture_value_string_arm64");           // default unmatched groups are empty strings
    emitter.instruction("mov x0, #8");                                          // runtime tag 8 = null
    emitter.instruction("mov x1, #0");                                          // null has no low payload
    emitter.instruction("mov x2, #0");                                          // null has no high payload
    emitter.instruction("b __rt_preg_capture_value_box_single_arm64");          // box the null value
    emitter.label("__rt_preg_capture_value_string_arm64");
    emitter.instruction("mov x0, #1");                                          // runtime tag 1 = string
    emitter.instruction(&format!("ldr x1, [sp, #{}]", piece_ptr_off));          // load the string payload
    emitter.instruction(&format!("ldr x2, [sp, #{}]", piece_len_off));          // load the string length
    emitter.label("__rt_preg_capture_value_box_single_arm64");
    emitter.instruction("bl __rt_mixed_from_value");                            // box the string or null
    emitter.instruction("b __rt_preg_capture_value_ret_arm64");                 // return the owned cell

    emitter.label("__rt_preg_capture_value_pair_arm64");
    emitter.instruction("mov x0, #2");                                          // pair capacity = string and offset
    emitter.instruction("mov x1, #8");                                          // pair slots hold Mixed-cell pointers
    emitter.instruction("bl __rt_array_new");                                   // allocate the pair array
    super::preg_match_all_capture::emit_stamp_mixed_arm64(emitter, "x0");
    emitter.instruction(&format!("str x0, [sp, #{}]", pair_off));               // save the pair across boxing calls
    emitter.instruction(&format!("ldr x9, [sp, #{}]", start_off));              // reload the capture start
    emitter.instruction("cmp x9, #0");                                          // only unmatched groups can become null
    emitter.instruction("b.ge __rt_preg_capture_value_pair_string_arm64");      // matched groups box their string
    emitter.instruction(&format!("ldr x9, [sp, #{}]", flags_off));              // reload flags for the null check
    emitter.instruction(&format!("tst x9, #{}", PREG_UNMATCHED_AS_NULL));       // check for unmatched-null pairs
    emitter.instruction("b.eq __rt_preg_capture_value_pair_string_arm64");      // default pairs start with an empty string
    emitter.instruction("mov x0, #8");                                          // runtime tag 8 = null
    emitter.instruction("mov x1, #0");                                          // null has no low payload
    emitter.instruction("mov x2, #0");                                          // null has no high payload
    emitter.instruction("b __rt_preg_capture_value_pair_box_string_arm64");     // box the null string half
    emitter.label("__rt_preg_capture_value_pair_string_arm64");
    emitter.instruction("mov x0, #1");                                          // runtime tag 1 = string
    emitter.instruction(&format!("ldr x1, [sp, #{}]", piece_ptr_off));          // load the string payload
    emitter.instruction(&format!("ldr x2, [sp, #{}]", piece_len_off));          // load the string length
    emitter.label("__rt_preg_capture_value_pair_box_string_arm64");
    emitter.instruction("bl __rt_mixed_from_value");                            // box the string-or-null half
    emitter.instruction(&format!("ldr x9, [sp, #{}]", pair_off));               // reload the pair array
    emitter.instruction("str x0, [x9, #24]");                                   // transfer the owned cell into pair[0]
    emitter.instruction("mov x10, #1");                                         // prepare the first pair length
    emitter.instruction("str x10, [x9]");                                       // publish the first pair element
    emitter.instruction("mov x0, #0");                                          // runtime tag 0 = integer
    emitter.instruction(&format!("ldr x1, [sp, #{}]", piece_abs_off));          // load the absolute or unmatched offset
    emitter.instruction("mov x2, #0");                                          // integer high word is zero
    emitter.instruction("bl __rt_mixed_from_value");                            // box the offset integer
    emitter.instruction(&format!("ldr x9, [sp, #{}]", pair_off));               // reload the pair array
    emitter.instruction("str x0, [x9, #32]");                                   // transfer the owned cell into pair[1]
    emitter.instruction("mov x10, #2");                                         // prepare the complete pair length
    emitter.instruction("str x10, [x9]");                                       // publish the complete pair
    emitter.instruction(&format!("ldr x9, [sp, #{}]", flags_off));              // reload flags for the destination representation
    emitter.instruction("mov x10, #0x40000000");                                // raw indexed destinations need the pair pointer itself
    emitter.instruction("tst x9, x10");                                         // test the internal raw-pair flag
    emitter.instruction("b.eq __rt_preg_capture_value_box_pair_arm64");         // boxed destinations need a Mixed array cell
    emitter.instruction(&format!("ldr x0, [sp, #{}]", pair_off));               // return the owned raw pair pointer
    emitter.instruction("b __rt_preg_capture_value_ret_arm64");                 // skip boxing for raw indexed destinations
    emitter.label("__rt_preg_capture_value_box_pair_arm64");
    emitter.instruction("mov x0, #4");                                          // runtime tag 4 = indexed array
    emitter.instruction(&format!("ldr x1, [sp, #{}]", pair_off));               // load the pair pointer
    emitter.instruction("mov x2, #0");                                          // array payloads use one word
    emitter.instruction("bl __rt_mixed_from_value");                            // retain and box the pair for the caller
    emitter.instruction(&format!("str x0, [sp, #{}]", cell_off));               // preserve the outer cell across cleanup
    emitter.instruction(&format!("ldr x0, [sp, #{}]", pair_off));               // reload the original pair reference
    emitter.instruction("bl __rt_decref_array");                                // drop it after the outer cell retained the pair
    emitter.instruction(&format!("ldr x0, [sp, #{}]", cell_off));               // restore the outer capture cell
    emitter.label("__rt_preg_capture_value_ret_arm64");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));         // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // release the capture-value frame
    emitter.instruction("ret");                                                 // return the owned Mixed cell
}
