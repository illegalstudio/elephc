//! Purpose:
//! Emits the `__rt_preg_replace_callback` runtime helper for regex callbacks.
//! Keeps a private subject copy and a growable output block, invokes the callback
//! once per match, and appends each returned string.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - The replacement is built in a dedicated owned buffer so callback scratch
//!   cannot clobber it. The epilogue copies that buffer into a Mixed string and
//!   then releases it.
//! - The helper returns one Mixed cell. A replacement string is tag 1. An invalid
//!   pattern is tag 8 null: every pattern `__rt_preg_strip` rejects (bit 30: a
//!   bad or missing delimiter, an unknown modifier, the removed `/e`) and a
//!   compile failure. That null path runs before the output buffer is allocated.
//! - A setjmp boundary covers the replacement loop. On a callback throw the helper
//!   decrefs the matches array, frees the subject, the current output block, a
//!   pending callback result, the PCRE2 handle, and the offset-pair vector, then
//!   rethrows the original exception. A retained matches array keeps its extra ref.
//! - Every exec searches the whole private subject copy with `REG_STARTEND`, and each one
//!   after the first asks the shim for PCRE2's global continuation, like php-src's replace
//!   loop: an empty match retries at the same offset, the subject end is probed too, and
//!   no subject byte is skipped. The cursor slot holds the previous match end.
//! - The loop always ends with this helper's own exec, after the last callback, so an
//!   error a nested `preg_*` call recorded in a callback does not fail this call (it
//!   stays in `_preg_last_error`).
//! - Growth publishes the new output base into its stack slot before returning, so
//!   the throw path releases that block rather than a register `setjmp` restored.

use elephc_memoir::activation_records::TryRecord;
use elephc_memoir::strings::regex_callback_storage::{CallbackOwners, OwnedOutputWindow};
use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits the target's in-band null string pair into the given pointer/length registers.
fn emit_preg_replace_callback_null(emitter: &mut Emitter, ptr_reg: &str, len_reg: &str) {
    elephc_memoir::values::scalar_storage::emit_load_null_sentinel(emitter, ptr_reg);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("mov {}, #0", len_reg)),  // null has no string bytes
        Arch::X86_64 => emitter.instruction(&format!("xor {}, {}", len_reg, len_reg)), // null has no string bytes
    }
}

/// __rt_preg_replace_callback: replace regex matches with a callback result.
/// Input:  x1=pattern ptr, x2=pattern len, x3=callback ptr, x4=callback env ptr,
///         x5=subject ptr, x6=subject len
/// Output: x0=boxed Mixed cell (string, or PHP null when the pattern is invalid)
pub(crate) fn emit_preg_replace_callback(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_replace_callback_linux_x86_64(emitter);
        return;
    }

    let handle_off = 0;
    let regmatches_ptr_off = handle_off + 8;
    let nmatch_off = regmatches_ptr_off + 8;
    let pattern_ptr_off = nmatch_off + 8;
    let pattern_len_off = pattern_ptr_off + 8;
    let callback_ptr_off = pattern_len_off + 8;
    let callback_env_off = callback_ptr_off + 8;
    let subject_ptr_off = callback_env_off + 8;
    let subject_len_off = subject_ptr_off + 8;
    let flags_off = subject_len_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_cstr_off = pattern_cstr_off + 8;
    let output_start_off = subject_cstr_off + 8;
    let output_write_off = output_start_off + 8;
    let current_pos_off = output_write_off + 8;
    let matches_array_off = current_pos_off + 8;
    let group_idx_off = matches_array_off + 8;
    let prefix_len_off = group_idx_off + 8;
    let max_group_off = prefix_len_off + 8;
    let boxed_result_off = max_group_off + 8;
    let callback_result_ptr_off = boxed_result_off + 8;
    let callback_result_len_off = callback_result_ptr_off + 8;
    let output_cap_off = callback_result_len_off + 8;
    let output = OwnedOutputWindow::new(output_start_off, output_write_off, output_cap_off);
    let owners = CallbackOwners::new(
        output, subject_cstr_off, callback_result_ptr_off, matches_array_off,
        handle_off, regmatches_ptr_off,
    );
    let subject_end_off = output_cap_off + 8;
    let match_count_off = subject_end_off + 8;
    // The handler record is the standard 224-byte try/catch slot. It starts
    // after the local slots, and the frame-pointer pair sits after it.
    let handler_off = (match_count_off + 8 + 15) & !15;
    let stack_size = (handler_off
        + crate::codegen_support::try_handlers::TRY_HANDLER_SLOT_SIZE
        + 16
        + 15)
        & !15;
    let save_off = stack_size - 16;

    emitter.blank();
    emitter.comment("--- runtime: preg_replace_callback ---");
    emitter.label_global("__rt_preg_replace_callback");

    // -- set up stack frame --
    emitter.instruction(&format!("sub sp, sp, #{}", stack_size));               // allocate preg_replace_callback stack frame
    emitter.instruction(&format!("add x9, sp, #{}", save_off));                 // compute save-slot address beyond ARM64 pair-store immediate range
    emitter.instruction("stp x29, x30, [x9]");                                  // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_off));                // establish the runtime helper frame pointer

    // -- save all inputs --
    emitter.instruction(&format!("str x1, [sp, #{}]", pattern_ptr_off));        // save pattern pointer for delimiter stripping
    emitter.instruction(&format!("str x2, [sp, #{}]", pattern_len_off));        // save pattern length for delimiter stripping
    emitter.instruction(&format!("str x3, [sp, #{}]", callback_ptr_off));       // save callback entry point across libc calls
    emitter.instruction(&format!("str x4, [sp, #{}]", callback_env_off));       // save optional callback capture environment
    emitter.instruction(&format!("str x5, [sp, #{}]", subject_ptr_off));        // save subject pointer for fallback and C-string conversion
    emitter.instruction(&format!("str x6, [sp, #{}]", subject_len_off));        // save subject length for fallback and C-string conversion

    // -- strip delimiters and compile PCRE regex --
    emitter.instruction("bl __rt_preg_strip");                                  // strip delimiters and expose supported regex flags
    emitter.instruction("tbnz x3, #30, __rt_preg_replace_callback_fail");       // PHP rejects this pattern before compiling it
    emitter.instruction(&format!("str x3, [sp, #{}]", flags_off));              // save regex flags from the stripped pattern
    emitter.instruction("bl __rt_pcre_to_posix");                               // materialize PCRE pattern as a C string
    emitter.instruction(&format!("str x0, [sp, #{}]", pattern_cstr_off));       // save null-terminated PCRE pattern
    owners.emit_handle_out(emitter);
    emitter.instruction(&format!("ldr x1, [sp, #{}]", pattern_cstr_off));       // pass null-terminated PCRE pattern to regcomp
    emitter.instruction(&format!("ldr x2, [sp, #{}]", flags_off));              // pass PCRE2 POSIX compile flags from delimiter parsing
    emitter.instruction(&format!("add x3, sp, #{}", nmatch_off));               // receive the compiled match-slot count
    emitter.bl_c("elephc_pcre2_v1_compile");                                    // compile without exposing PCRE2-owned layouts
    emitter.instruction("cbnz x0, __rt_preg_replace_callback_fail");            // PHP returns null when regex compilation fails

    // -- allocate a reusable fixed offset-pair buffer --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", nmatch_off));             // load match-slot count returned by the shim
    owners.emit_allocate_pairs(emitter, "x9", "__rt_preg_replace_callback_malloc_fail");

    // -- materialize a private subject copy for repeated regexec calls --
    // The callback may run another regex that grows the shared `__rt_cstr2`
    // buffer. Keeping the subject in a private owned block means the outer
    // cursor stays valid across any nested conversion.
    emitter.instruction(&format!("ldr x2, [sp, #{}]", subject_len_off));        // reload the subject length
    emitter.instruction("adds x0, x2, #1");                                     // reserve room for the payload plus its NUL terminator
    emitter.instruction("b.cc __rt_preg_replace_callback_subject_len_ok");      // a representable length continues to allocation
    emitter.instruction("b __rt_alloc_overflow");                               // a wrapped length can never be terminated
    emitter.label("__rt_preg_replace_callback_subject_len_ok");
    owners.emit_allocate_subject(emitter);
    emitter.instruction("mov x9, x0");                                          // destination cursor
    emitter.instruction(&format!("ldr x10, [sp, #{}]", subject_ptr_off));       // source byte pointer
    emitter.instruction(&format!("ldr x11, [sp, #{}]", subject_len_off));       // source byte count
    emitter.instruction("mov x12, #0");                                         // copy index
    emitter.label("__rt_preg_replace_callback_subject_copy");
    emitter.instruction("cmp x12, x11");                                        // have all subject bytes been copied?
    emitter.instruction("b.ge __rt_preg_replace_callback_subject_copy_done");   // terminate the private copy
    emitter.instruction("ldrb w13, [x10, x12]");                                // load one subject byte
    emitter.instruction("strb w13, [x9, x12]");                                 // store it into the private copy
    emitter.instruction("add x12, x12, #1");                                    // advance the copy index
    emitter.instruction("b __rt_preg_replace_callback_subject_copy");           // continue copying subject bytes
    emitter.label("__rt_preg_replace_callback_subject_copy_done");
    emitter.instruction("strb wzr, [x9, x11]");                                 // terminate the private subject copy
    owners.emit_load_subject(emitter, "x0");
    emitter.bl_c("strlen");                                                     // retain the established C-string subject boundary
    emitter.instruction(&format!("str x0, [sp, #{}]", subject_end_off));        // save the subject end offset for every exec range

    // -- allocate a dedicated output buffer that callback scratch cannot clobber --
    output.emit_open(emitter);
    owners.emit_load_subject(emitter, "x9");
    emitter.instruction(&format!("str x9, [sp, #{}]", current_pos_off));        // the previous match end starts at the subject start
    emitter.instruction(&format!("str xzr, [sp, #{}]", match_count_off));       // no exec has matched yet
    owners.emit_initialize_match(emitter);
    emit_preg_replace_callback_install_boundary(
        emitter,
        handler_off,
        "__rt_preg_replace_callback_threw",
    );

    // -- replacement loop --
    emitter.label("__rt_preg_replace_callback_loop");
    owners.emit_load_handle(emitter);
    owners.emit_load_subject(emitter, "x1");
    emitter.instruction(&format!("ldr x2, [sp, #{}]", nmatch_off));             // request one regmatch slot for every compiled capture group
    owners.emit_load_pairs(emitter, "x3");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", current_pos_off));        // load the previous match end
    emitter.instruction("sub x9, x9, x1");                                      // turn it into the search start offset
    emitter.instruction("str x9, [x3]");                                        // publish the input range start
    emitter.instruction(&format!("ldr x9, [sp, #{}]", subject_end_off));        // load the subject end offset
    emitter.instruction("str x9, [x3, #8]");                                    // publish the input range end
    super::preg_match_all::emit_global_iteration_flags(emitter, match_count_off);
    super::preg_error_state::emit_exec_call(emitter);                           // execute and initialize every requested offset pair
    emitter.instruction("cbnz x0, __rt_preg_replace_callback_tail");            // copy the remaining subject when there are no more matches
    emitter.instruction(&format!("ldr x9, [sp, #{}]", match_count_off));        // load the match count
    emitter.instruction("add x9, x9, #1");                                      // later execs continue after this match
    emitter.instruction(&format!("str x9, [sp, #{}]", match_count_off));        // save the match count

    // -- remember unmatched prefix length before this match --
    owners.emit_load_pairs(emitter, "x14");
    emitter.instruction("ldr x9, [x14]");                                       // load full-match signed-64-bit start
    owners.emit_load_subject(emitter, "x10");
    emitter.instruction("add x9, x9, x10");                                     // address of the match start
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // load the previous match end
    emitter.instruction("sub x9, x9, x10");                                     // prefix length = match start - previous match end
    emitter.instruction(&format!("str x9, [sp, #{}]", prefix_len_off));         // save prefix byte count until callback scratch work is done

    // -- find highest populated capture so trailing unmatched captures are omitted --
    emitter.instruction(&format!("ldr x12, [sp, #{}]", nmatch_off));            // reload dynamic regmatch count
    emitter.instruction("sub x12, x12, #1");                                    // start scanning from the last compiled capture slot
    emitter.label("__rt_preg_replace_callback_scan");
    emitter.instruction("lsl x14, x12, #4");                                    // scale capture index by the fixed 16-byte pair stride
    owners.emit_load_pairs(emitter, "x15");
    emitter.instruction("add x14, x15, x14");                                   // compute address of this offset pair
    emitter.instruction("ldr x13, [x14]");                                      // load signed-64-bit capture start
    emitter.instruction("cmp x13, #0");                                         // check whether this capture participated
    emitter.instruction("b.ge __rt_preg_replace_callback_scan_found");          // use this as the last emitted capture
    emitter.instruction("cbz x12, __rt_preg_replace_callback_scan_found");      // keep at least the full-match slot
    emitter.instruction("sub x12, x12, #1");                                    // move to the previous capture slot
    emitter.instruction("b __rt_preg_replace_callback_scan");                   // continue searching for the highest populated capture
    emitter.label("__rt_preg_replace_callback_scan_found");
    emitter.instruction(&format!("str x12, [sp, #{}]", max_group_off));         // save highest capture index to materialize

    // -- build callback matches array from capture slots --
    emitter.label("__rt_preg_replace_callback_matches");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", nmatch_off));             // allocate enough slots for every compiled capture
    emitter.instruction("mov x1, #16");                                         // string array slots store pointer and length pairs
    emitter.instruction("bl __rt_array_new");                                   // allocate indexed string matches array
    owners.emit_publish_matches(emitter, "x0");
    emitter.instruction("mov x12, #0");                                         // start with $matches[0]
    emitter.instruction(&format!("str x12, [sp, #{}]", group_idx_off));         // save current capture index
    emitter.label("__rt_preg_replace_callback_group_loop");
    emitter.instruction(&format!("ldr x12, [sp, #{}]", group_idx_off));         // reload current capture index
    emitter.instruction(&format!("ldr x13, [sp, #{}]", max_group_off));         // reload highest capture index
    emitter.instruction("cmp x12, x13");                                        // have all required captures been materialized?
    emitter.instruction("b.gt __rt_preg_replace_callback_call");                // invoke callback after the highest populated capture
    emitter.instruction("lsl x14, x12, #4");                                    // scale capture index by the fixed 16-byte pair stride
    owners.emit_load_pairs(emitter, "x17");
    emitter.instruction("add x14, x17, x14");                                   // compute address of this offset pair
    emitter.instruction("ldr x15, [x14]");                                      // load signed-64-bit capture start
    emitter.instruction("ldr x16, [x14, #8]");                                  // load signed-64-bit capture end
    emitter.instruction("cmp x15, #0");                                         // check whether this capture was populated
    emitter.instruction("b.lt __rt_preg_replace_callback_empty_capture");       // emit an empty string for interior unmatched captures
    emitter.instruction("sub x2, x16, x15");                                    // compute capture byte length
    owners.emit_load_subject(emitter, "x1");
    emitter.instruction("add x1, x1, x15");                                     // capture byte pointer = subject + absolute capture start
    emitter.instruction("b __rt_preg_replace_callback_push_capture");           // append matched capture text
    emitter.label("__rt_preg_replace_callback_empty_capture");
    emitter.instruction("mov x1, #0");                                          // empty unmatched capture has a null pointer
    emitter.instruction("mov x2, #0");                                          // empty unmatched capture has zero length
    emitter.label("__rt_preg_replace_callback_push_capture");
    owners.emit_load_matches(emitter, "x0");
    emitter.instruction("bl __rt_array_push_str");                              // append owned capture string to matches array
    owners.emit_publish_matches(emitter, "x0");
    emitter.instruction(&format!("ldr x12, [sp, #{}]", group_idx_off));         // reload current capture index after helper call
    emitter.instruction("add x12, x12, #1");                                    // advance to next capture slot
    emitter.instruction(&format!("str x12, [sp, #{}]", group_idx_off));         // save next capture index
    emitter.instruction("b __rt_preg_replace_callback_group_loop");             // continue materializing capture strings

    // -- invoke callback and append its string result --
    emitter.label("__rt_preg_replace_callback_call");
    owners.emit_load_matches(emitter, "x0");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", callback_env_off));       // load optional callback capture environment
    emitter.instruction("cbz x9, __rt_preg_replace_callback_direct");           // omit env argument for direct callbacks
    emitter.instruction("mov x1, x9");                                          // pass capture environment after visible callback args
    emitter.label("__rt_preg_replace_callback_direct");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", callback_ptr_off));      // reload callback entry point
    emitter.instruction("blr x10");                                             // call callback and receive its owned replacement string in x1/x2
    owners.emit_publish_result(emitter, "x1");
    emitter.instruction(&format!("str x2, [sp, #{}]", callback_result_len_off)); // save persisted callback result length across prefix copying
    owners.emit_retire_matches(emitter);

    // -- copy unmatched prefix into the dedicated output buffer --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", prefix_len_off));         // reload unmatched prefix byte count
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // reload current subject cursor for prefix copy
    output.emit_ensure(emitter, "x9");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", prefix_len_off));         // reload the prefix byte count after the guard
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // reload the subject cursor after the guard
    output.emit_load_cursor(emitter, "x11");
    emitter.instruction("mov x12, #0");                                         // initialize prefix copy index
    emitter.label("__rt_preg_replace_callback_pre");
    emitter.instruction("cmp x12, x9");                                         // compare prefix copy index with rm_so
    emitter.instruction("b.ge __rt_preg_replace_callback_copy_repl_start");     // switch to callback result once the prefix is copied
    emitter.instruction("ldrb w13, [x10, x12]");                                // load next unmatched prefix byte
    emitter.instruction("strb w13, [x11]");                                     // append unmatched prefix byte to output
    emitter.instruction("add x11, x11, #1");                                    // advance output write pointer
    emitter.instruction("add x12, x12, #1");                                    // advance prefix copy index
    emitter.instruction("b __rt_preg_replace_callback_pre");                    // keep copying unmatched prefix bytes

    // -- append callback string result --
    emitter.label("__rt_preg_replace_callback_copy_repl_start");
    output.emit_publish_cursor(emitter, "x11");
    output.emit_ensure_stacked(emitter, callback_result_len_off);
    owners.emit_load_result(emitter, "x1");
    emitter.instruction(&format!("ldr x2, [sp, #{}]", callback_result_len_off)); // reload persisted callback result length
    output.emit_load_cursor(emitter, "x11");
    emitter.instruction("mov x12, #0");                                         // initialize callback-result copy index
    emitter.label("__rt_preg_replace_callback_copy_repl");
    emitter.instruction("cmp x12, x2");                                         // compare copied bytes against callback result length
    emitter.instruction("b.ge __rt_preg_replace_callback_advance");             // advance regex cursor when callback result is fully copied
    emitter.instruction("ldrb w13, [x1, x12]");                                 // load next callback result byte
    emitter.instruction("strb w13, [x11]");                                     // append callback result byte to output
    emitter.instruction("add x11, x11, #1");                                    // advance output write pointer
    emitter.instruction("add x12, x12, #1");                                    // advance callback-result copy index
    emitter.instruction("b __rt_preg_replace_callback_copy_repl");              // continue copying callback result bytes

    // -- advance past this match --
    emitter.label("__rt_preg_replace_callback_advance");
    output.emit_publish_cursor(emitter, "x11");
    owners.emit_retire_result(emitter);
    output.emit_load_cursor(emitter, "x11");
    owners.emit_load_pairs(emitter, "x14");
    emitter.instruction("ldr x9, [x14, #8]");                                   // load full-match signed-64-bit end
    owners.emit_load_subject(emitter, "x10");
    emitter.instruction("add x10, x10, x9");                                    // address of the match end
    emitter.instruction(&format!("str x10, [sp, #{}]", current_pos_off));       // unreplaced text resumes at the match end
    emitter.instruction("b __rt_preg_replace_callback_loop");                   // PCRE2 picks the next offset, retrying after an empty match

    // -- copy trailing subject after the last match --
    emitter.label("__rt_preg_replace_callback_tail");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // reload current subject cursor for tail copy
    emitter.instruction("mov x9, #0");                                          // measure the trailing subject length first
    emitter.label("__rt_preg_replace_callback_tail_measure");
    emitter.instruction("ldrb w13, [x10, x9]");                                 // load the next trailing byte
    emitter.instruction("cbz w13, __rt_preg_replace_callback_tail_measured");   // stop at the subject's null terminator
    emitter.instruction("add x9, x9, #1");                                      // advance the tail length
    emitter.instruction("b __rt_preg_replace_callback_tail_measure");           // continue measuring the tail
    emitter.label("__rt_preg_replace_callback_tail_measured");
    emitter.instruction(&format!("str x9, [sp, #{}]", prefix_len_off));         // preserve the measured tail length across the guard
    output.emit_ensure(emitter, "x9");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", prefix_len_off));         // reload the measured tail length after the guard
    emitter.instruction(&format!("ldr x10, [sp, #{}]", current_pos_off));       // reload the subject cursor after the guard
    output.emit_load_cursor(emitter, "x11");
    emitter.instruction("mov x12, #0");                                         // tail copy index
    emitter.label("__rt_preg_replace_callback_tail_loop");
    emitter.instruction("cmp x12, x9");                                         // have all tail bytes been copied?
    emitter.instruction("b.ge __rt_preg_replace_callback_done");                // finish once the trailing subject is emitted
    emitter.instruction("ldrb w13, [x10, x12]");                                // load one trailing byte
    emitter.instruction("strb w13, [x11]");                                     // append it to the output
    emitter.instruction("add x11, x11, #1");                                    // advance the output write cursor
    emitter.instruction("add x12, x12, #1");                                    // advance the tail copy index
    emitter.instruction("b __rt_preg_replace_callback_tail_loop");              // continue copying tail bytes

    // -- free regex and return final output slice --
    emitter.label("__rt_preg_replace_callback_done");
    output.emit_publish_cursor(emitter, "x11");
    emit_preg_replace_callback_unlink_boundary(emitter, handler_off);
    owners.emit_finish_matching(emitter, emit_release_pcre_handle);
    output.emit_load_base(emitter, "x1");
    output.emit_load_cursor(emitter, "x11");
    emitter.instruction("sub x2, x11, x1");                                     // compute output byte length
    emitter.instruction("b __rt_preg_replace_callback_ret");                    // share common epilogue

    // -- failure: PHP null for an invalid pattern or the removed /e modifier --
    emitter.label("__rt_preg_replace_callback_fail");
    emit_preg_replace_callback_null(emitter, "x1", "x2");
    emitter.instruction("b __rt_preg_replace_callback_ret");                    // box the null sentinel in the common epilogue

    emitter.label("__rt_preg_replace_callback_malloc_fail");
    owners.emit_retire_handle(emitter, emit_release_pcre_handle);
    emit_preg_replace_callback_null(emitter, "x1", "x2");

    // -- box a string cell, or a real PHP null when the pointer is the null sentinel --
    emitter.label("__rt_preg_replace_callback_ret");
    elephc_memoir::values::scalar_storage::emit_load_null_sentinel(emitter, "x9");
    emitter.instruction("cmp x1, x9");                                          // did pattern validation fail and produce the null sentinel?
    emitter.instruction("b.eq __rt_preg_replace_callback_box_null");            // box tag 8 instead of a null-sentinel string
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the replacement string
    emitter.instruction(&format!("str x0, [sp, #{}]", boxed_result_off));       // keep the boxed cell across the output-buffer release
    output.emit_retire(emitter);
    emitter.instruction(&format!("ldr x0, [sp, #{}]", boxed_result_off));       // restore the boxed string cell
    emitter.instruction("b __rt_preg_replace_callback_boxed");                  // return the boxed string cell
    emitter.label("__rt_preg_replace_callback_box_null");
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::NULL);                                          // runtime tag 8 = PHP null
    emitter.instruction("mov x1, #0");                                          // null has no low payload word
    emitter.instruction("mov x2, #0");                                          // null has no high payload word
    emitter.instruction("bl __rt_mixed_from_value");                            // box a real null Mixed cell
    emitter.label("__rt_preg_replace_callback_boxed");
    emitter.instruction(&format!("add x9, sp, #{}", save_off));                 // compute save-slot address beyond ARM64 pair-load immediate range
    emitter.instruction("ldp x29, x30, [x9]");                                  // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // release preg_replace_callback stack frame
    emitter.instruction("ret");                                                 // return to generated code

    emit_preg_replace_callback_rethrow(
        emitter,
        handler_off,
        "__rt_preg_replace_callback_threw",
        owners,
    );
}

/// Emits the x86_64 implementation of `__rt_preg_replace_callback`.
///
/// Mirrors the AArch64 contract with System V registers. The accumulated result lives in a
/// dedicated growable heap buffer, so a callback
/// may freely use the shared scratch arena without forcing a copy of the output per match.
fn emit_preg_replace_callback_linux_x86_64(emitter: &mut Emitter) {
    let handle_off = 0;
    let regmatches_ptr_off = handle_off + 8;
    let nmatch_off = regmatches_ptr_off + 8;
    let pattern_ptr_off = nmatch_off + 8;
    let pattern_len_off = pattern_ptr_off + 8;
    let callback_ptr_off = pattern_len_off + 8;
    let callback_env_off = callback_ptr_off + 8;
    let subject_ptr_off = callback_env_off + 8;
    let subject_len_off = subject_ptr_off + 8;
    let flags_off = subject_len_off + 8;
    let pattern_cstr_off = flags_off + 8;
    let subject_cstr_off = pattern_cstr_off + 8;
    let output_start_off = subject_cstr_off + 8;
    let output_write_off = output_start_off + 8;
    let current_pos_off = output_write_off + 8;
    let matches_array_off = current_pos_off + 8;
    let group_idx_off = matches_array_off + 8;
    let prefix_len_off = group_idx_off + 8;
    let max_group_off = prefix_len_off + 8;
    let boxed_result_off = max_group_off + 8;
    let callback_result_ptr_off = boxed_result_off + 8;
    let callback_result_len_off = callback_result_ptr_off + 8;
    let output_cap_off = callback_result_len_off + 8;
    let output = OwnedOutputWindow::new(output_start_off, output_write_off, output_cap_off);
    let owners = CallbackOwners::new(
        output, subject_cstr_off, callback_result_ptr_off, matches_array_off,
        handle_off, regmatches_ptr_off,
    );
    let subject_end_off = output_cap_off + 8;
    let match_count_off = subject_end_off + 8;
    let saved_r12_off = match_count_off + 8;
    // Same 224-byte handler record as the AArch64 path. `push rbp` already
    // accounts for the return address, so the record is the tail of the frame.
    let handler_off = (saved_r12_off + 8 + 15) & !15;
    let stack_size = (handler_off
        + crate::codegen_support::try_handlers::TRY_HANDLER_SLOT_SIZE
        + 15)
        & !15;

    emitter.blank();
    emitter.comment("--- runtime: preg_replace_callback ---");
    emitter.label_global("__rt_preg_replace_callback");

    // -- set up stack frame --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving regex callback scratch storage
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for regex callback spill slots
    emitter.instruction(&format!("sub rsp, {}", stack_size));                   // reserve aligned local storage for the handle, offset pairs, and callback state
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r12", saved_r12_off)); // preserve the caller's offset vector scratch register

    // -- save all inputs --
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdi", pattern_ptr_off)); // preserve pattern pointer across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rsi", pattern_len_off)); // preserve pattern length across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", callback_ptr_off)); // preserve callback entry point across regex helper calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", callback_env_off)); // preserve optional callback capture environment
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r8", subject_ptr_off)); // preserve subject pointer for fallback and C-string conversion
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", subject_len_off)); // preserve subject length for fallback and C-string conversion

    // -- strip delimiters and compile PCRE regex --
    emitter.instruction("mov rax, rdi");                                        // move pattern pointer into the delimiter-strip helper input register
    emitter.instruction("mov rdx, rsi");                                        // move pattern length into the delimiter-strip helper input register
    emitter.instruction("call __rt_preg_strip");                                // strip delimiters and gather supported regex flags
    emitter.instruction("bt rcx, 30");                                          // did delimiter parsing reject the pattern?
    emitter.instruction("jc __rt_preg_replace_callback_fail_linux_x86_64");     // PHP rejects this pattern before compiling it
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", flags_off));  // preserve delimiter-strip flags for regcomp
    emitter.instruction("call __rt_pcre_to_posix");                             // materialize PCRE pattern as a C string
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", pattern_cstr_off)); // preserve null-terminated PCRE pattern across compilation
    owners.emit_handle_out(emitter);
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", pattern_cstr_off)); // pass null-terminated PCRE pattern to regcomp
    emitter.instruction(&format!("mov edx, DWORD PTR [rsp + {}]", flags_off));  // pass PCRE2 POSIX compile flags from delimiter parsing
    emitter.instruction(&format!("lea rcx, [rsp + {}]", nmatch_off));           // receive the compiled match-slot count
    emitter.bl_c("elephc_pcre2_v1_compile");                                    // compile without exposing PCRE2-owned layouts
    emitter.instruction("test eax, eax");                                       // did regex compilation succeed?
    emitter.instruction("jnz __rt_preg_replace_callback_fail_linux_x86_64");    // PHP returns null when regex compilation fails

    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", nmatch_off)); // load match-slot count returned by the shim
    owners.emit_allocate_pairs(emitter, "rdi", "__rt_preg_replace_callback_malloc_fail_linux_x86_64");

    // -- materialize a private subject copy for repeated regexec calls --
    // The callback may run another regex that grows the shared `__rt_cstr2`
    // buffer. Keeping the subject in a private owned block means the outer
    // cursor stays valid across any nested conversion.
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // reload the subject length
    emitter.instruction("mov rax, rdx");                                        // start the private subject size from the byte length
    emitter.instruction("add rax, 1");                                          // reserve room for the payload plus its NUL terminator
    emitter.instruction("jnc __rt_preg_replace_callback_subject_len_ok_linux_x86_64"); // a representable length continues to allocation
    emitter.instruction("jmp __rt_alloc_overflow");                             // a wrapped length can never be terminated
    emitter.label("__rt_preg_replace_callback_subject_len_ok_linux_x86_64");
    owners.emit_allocate_subject(emitter);
    emitter.instruction("mov rdi, rax");                                        // destination cursor
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", subject_ptr_off)); // source byte pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subject_len_off)); // source byte count
    emitter.instruction("xor ecx, ecx");                                        // copy index
    emitter.label("__rt_preg_replace_callback_subject_copy_linux_x86_64");
    emitter.instruction("cmp rcx, rdx");                                        // have all subject bytes been copied?
    emitter.instruction("jge __rt_preg_replace_callback_subject_copy_done_linux_x86_64"); // terminate the private copy
    emitter.instruction("mov r8b, BYTE PTR [rsi + rcx]");                       // load one subject byte
    emitter.instruction("mov BYTE PTR [rdi + rcx], r8b");                       // store it into the private copy
    emitter.instruction("add rcx, 1");                                          // advance the copy index
    emitter.instruction("jmp __rt_preg_replace_callback_subject_copy_linux_x86_64"); // continue copying subject bytes
    emitter.label("__rt_preg_replace_callback_subject_copy_done_linux_x86_64");
    emitter.instruction("mov BYTE PTR [rdi + rdx], 0");                         // terminate the private subject copy
    owners.emit_load_subject(emitter, "rdi");
    emitter.bl_c("strlen");                                                     // retain the established C-string subject boundary
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subject_end_off)); // save the subject end offset for every exec range

    // -- allocate a dedicated output buffer that callback scratch cannot clobber --
    output.emit_open(emitter);
    owners.emit_load_subject(emitter, "rax");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", current_pos_off)); // the previous match end starts at the subject start
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", match_count_off)); // no exec has matched yet
    owners.emit_initialize_match(emitter);
    emit_preg_replace_callback_install_boundary(
        emitter,
        handler_off,
        "__rt_preg_replace_callback_threw_linux_x86_64",
    );

    // -- replacement loop --
    emitter.label("__rt_preg_replace_callback_loop_linux_x86_64");
    owners.emit_load_handle(emitter);
    owners.emit_load_subject(emitter, "rsi");
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", nmatch_off)); // request one regmatch slot for every compiled capture group
    owners.emit_load_pairs(emitter, "rcx");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", current_pos_off)); // load the previous match end
    emitter.instruction("sub r9, rsi");                                         // turn it into the search start offset
    emitter.instruction("mov QWORD PTR [rcx], r9");                             // publish the input range start
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", subject_end_off)); // load the subject end offset
    emitter.instruction("mov QWORD PTR [rcx + 8], r9");                         // publish the input range end
    super::preg_match_all::emit_global_iteration_flags(emitter, match_count_off);
    super::preg_error_state::emit_exec_call(emitter);                           // execute and initialize every requested offset pair
    emitter.instruction("test eax, eax");                                       // did the exec find another match?
    emitter.instruction("jnz __rt_preg_replace_callback_tail_linux_x86_64");    // copy the remaining subject once no more matches exist
    emitter.instruction(&format!("add QWORD PTR [rsp + {}], 1", match_count_off)); // later execs continue after this match

    // -- remember unmatched prefix length before this match --
    owners.emit_load_pairs(emitter, "r10");
    emitter.instruction("mov r9, QWORD PTR [r10]");                             // load full-match signed-64-bit start
    owners.emit_load_subject(emitter, "r10");
    emitter.instruction("add r9, r10");                                         // address of the match start
    emitter.instruction(&format!("sub r9, QWORD PTR [rsp + {}]", current_pos_off)); // prefix length = match start - previous match end
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", prefix_len_off)); // save prefix byte count until callback scratch work is done

    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", nmatch_off));  // reload dynamic regmatch count
    emitter.instruction("sub r9, 1");                                           // start scanning from the last compiled capture slot
    emitter.label("__rt_preg_replace_callback_scan_linux_x86_64");
    emitter.instruction("mov r10, r9");                                         // copy capture index before scaling
    emitter.instruction("shl r10, 4");                                          // scale capture index by the fixed 16-byte pair stride
    owners.emit_load_pairs(emitter, "r12");
    emitter.instruction("add r10, r12");                                        // compute address of this offset pair
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load signed-64-bit capture start
    emitter.instruction("cmp r11, 0");                                          // check whether this capture participated
    emitter.instruction("jge __rt_preg_replace_callback_scan_found_linux_x86_64"); // use this as the highest emitted capture
    emitter.instruction("test r9, r9");                                         // have we reached the full-match slot?
    emitter.instruction("jz __rt_preg_replace_callback_scan_found_linux_x86_64"); // keep at least the full match after successful regexec
    emitter.instruction("sub r9, 1");                                           // move to the previous capture slot
    emitter.instruction("jmp __rt_preg_replace_callback_scan_linux_x86_64");    // continue searching for the highest populated capture
    emitter.label("__rt_preg_replace_callback_scan_found_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", max_group_off)); // save highest capture index to materialize

    // -- build callback matches array from capture slots --
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", nmatch_off)); // allocate enough slots for every compiled capture
    emitter.instruction("mov rsi, 16");                                         // string array slots store pointer and length pairs
    emitter.instruction("call __rt_array_new");                                 // allocate indexed string matches array
    owners.emit_publish_matches(emitter, "rax");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", group_idx_off)); // start with $matches[0]
    emitter.label("__rt_preg_replace_callback_group_loop_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", group_idx_off)); // reload current capture index
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", max_group_off)); // reload highest capture index
    emitter.instruction("cmp r10, r9");                                         // have all required captures been materialized?
    emitter.instruction("jg __rt_preg_replace_callback_call_linux_x86_64");     // invoke callback after highest populated capture
    emitter.instruction("shl r10, 4");                                          // scale capture index by the fixed 16-byte pair stride
    owners.emit_load_pairs(emitter, "r12");
    emitter.instruction("add r10, r12");                                        // compute address of this offset pair
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load signed-64-bit capture start
    emitter.instruction("mov rcx, QWORD PTR [r10 + 8]");                        // load signed-64-bit capture end
    emitter.instruction("cmp r11, 0");                                          // check whether this capture was populated
    emitter.instruction("jl __rt_preg_replace_callback_empty_capture_linux_x86_64"); // emit an empty string for interior unmatched captures
    emitter.instruction("sub rcx, r11");                                        // compute capture byte length
    owners.emit_load_subject(emitter, "rsi");
    emitter.instruction("add rsi, r11");                                        // capture byte pointer = subject + absolute capture start
    emitter.instruction("jmp __rt_preg_replace_callback_push_capture_linux_x86_64"); // append matched capture text
    emitter.label("__rt_preg_replace_callback_empty_capture_linux_x86_64");
    emitter.instruction("xor esi, esi");                                        // empty unmatched capture has a null pointer
    emitter.instruction("xor edx, edx");                                        // empty unmatched capture has zero length
    emitter.label("__rt_preg_replace_callback_push_capture_linux_x86_64");
    owners.emit_load_matches(emitter, "rdi");
    emitter.instruction("test r11, r11");                                       // was the current capture matched?
    emitter.instruction("cmovge rdx, rcx");                                     // pass capture byte length for matched captures
    emitter.instruction("call __rt_array_push_str");                            // append owned capture string to matches array
    owners.emit_publish_matches(emitter, "rax");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", group_idx_off)); // reload current capture index after helper call
    emitter.instruction("add r10, 1");                                          // advance to next capture slot
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", group_idx_off)); // save next capture index
    emitter.instruction("jmp __rt_preg_replace_callback_group_loop_linux_x86_64"); // continue materializing capture strings

    // -- invoke callback and append its string result --
    emitter.label("__rt_preg_replace_callback_call_linux_x86_64");
    owners.emit_load_matches(emitter, "rdi");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {}], 0", callback_env_off)); // check whether callback has a capture environment
    emitter.instruction("je __rt_preg_replace_callback_direct_linux_x86_64");   // omit env argument for direct callbacks
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", callback_env_off)); // pass capture environment after visible callback args
    emitter.label("__rt_preg_replace_callback_direct_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", callback_ptr_off)); // reload callback entry point
    emitter.instruction("call r10");                                            // call callback and receive its owned replacement string in rax/rdx
    owners.emit_publish_result(emitter, "rax");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", callback_result_len_off)); // save persisted callback result length across prefix copying
    owners.emit_retire_matches(emitter);

    // -- copy unmatched prefix into the dedicated output buffer --
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", prefix_len_off)); // reload unmatched prefix byte count
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload current subject cursor for prefix copy
    output.emit_ensure(emitter, "r9");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", prefix_len_off)); // reload the prefix byte count after the guard
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload the subject cursor after the guard
    output.emit_load_cursor(emitter, "r11");
    emitter.instruction("xor ecx, ecx");                                        // initialize prefix copy index
    emitter.label("__rt_preg_replace_callback_pre_linux_x86_64");
    emitter.instruction("cmp rcx, r9");                                         // compare prefix copy index with rm_so
    emitter.instruction("jge __rt_preg_replace_callback_copy_repl_start_linux_x86_64"); // switch to callback result once prefix is copied
    emitter.instruction("mov r8b, BYTE PTR [r10 + rcx]");                       // load next unmatched prefix byte
    emitter.instruction("mov BYTE PTR [r11], r8b");                             // append unmatched prefix byte to output
    emitter.instruction("add r11, 1");                                          // advance output write pointer
    emitter.instruction("add rcx, 1");                                          // advance prefix copy index
    emitter.instruction("jmp __rt_preg_replace_callback_pre_linux_x86_64");     // keep copying unmatched prefix bytes

    // -- append callback string result --
    emitter.label("__rt_preg_replace_callback_copy_repl_start_linux_x86_64");
    output.emit_publish_cursor(emitter, "r11");
    output.emit_ensure_stacked(emitter, callback_result_len_off);
    owners.emit_load_result(emitter, "rax");
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", callback_result_len_off)); // reload persisted callback result length
    output.emit_load_cursor(emitter, "r11");
    emitter.instruction("xor ecx, ecx");                                        // initialize callback-result copy index
    emitter.label("__rt_preg_replace_callback_copy_repl_linux_x86_64");
    emitter.instruction("cmp rcx, rdx");                                        // compare copied bytes against callback result length
    emitter.instruction("jge __rt_preg_replace_callback_advance_linux_x86_64"); // advance regex cursor when callback result is fully copied
    emitter.instruction("mov r8b, BYTE PTR [rax + rcx]");                       // load next callback result byte
    emitter.instruction("mov BYTE PTR [r11], r8b");                             // append callback result byte to output
    emitter.instruction("add r11, 1");                                          // advance output write pointer
    emitter.instruction("add rcx, 1");                                          // advance callback-result copy index
    emitter.instruction("jmp __rt_preg_replace_callback_copy_repl_linux_x86_64"); // continue copying callback result bytes

    // -- advance past this match --
    emitter.label("__rt_preg_replace_callback_advance_linux_x86_64");
    output.emit_publish_cursor(emitter, "r11");
    owners.emit_retire_result(emitter);
    output.emit_load_cursor(emitter, "r11");
    owners.emit_load_pairs(emitter, "r10");
    emitter.instruction("mov r9, QWORD PTR [r10 + 8]");                         // load full-match signed-64-bit end
    owners.emit_load_subject(emitter, "r10");
    emitter.instruction("add r9, r10");                                         // address of the match end
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", current_pos_off)); // unreplaced text resumes at the match end
    emitter.instruction("jmp __rt_preg_replace_callback_loop_linux_x86_64");    // PCRE2 picks the next offset, retrying after an empty match

    // -- copy trailing subject after the last match --
    emitter.label("__rt_preg_replace_callback_tail_linux_x86_64");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload current subject cursor for tail copy
    emitter.instruction("xor r9d, r9d");                                        // measure the trailing subject length first
    emitter.label("__rt_preg_replace_callback_tail_measure_linux_x86_64");
    emitter.instruction("cmp BYTE PTR [r10 + r9], 0");                          // is this the subject's null terminator?
    emitter.instruction("je __rt_preg_replace_callback_tail_measured_linux_x86_64"); // stop measuring at the terminator
    emitter.instruction("add r9, 1");                                           // count one more trailing byte
    emitter.instruction("jmp __rt_preg_replace_callback_tail_measure_linux_x86_64"); // continue measuring the tail
    emitter.label("__rt_preg_replace_callback_tail_measured_linux_x86_64");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", prefix_len_off)); // preserve the measured tail length across the guard
    output.emit_ensure(emitter, "r9");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", prefix_len_off)); // reload the measured tail length after the guard
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", current_pos_off)); // reload the subject cursor after the guard
    output.emit_load_cursor(emitter, "r11");
    emitter.instruction("xor ecx, ecx");                                        // tail copy index
    emitter.label("__rt_preg_replace_callback_tail_loop_linux_x86_64");
    emitter.instruction("cmp rcx, r9");                                         // have all tail bytes been copied?
    emitter.instruction("jge __rt_preg_replace_callback_done_linux_x86_64");    // finish once the trailing subject is emitted
    emitter.instruction("mov r8b, BYTE PTR [r10 + rcx]");                       // load one trailing byte
    emitter.instruction("mov BYTE PTR [r11], r8b");                             // append it to the output
    emitter.instruction("add r11, 1");                                          // advance the output write cursor
    emitter.instruction("add rcx, 1");                                          // advance the tail copy index
    emitter.instruction("jmp __rt_preg_replace_callback_tail_loop_linux_x86_64"); // continue copying tail bytes

    // -- free regex and return final output slice --
    emitter.label("__rt_preg_replace_callback_done_linux_x86_64");
    output.emit_publish_cursor(emitter, "r11");
    emit_preg_replace_callback_unlink_boundary(emitter, handler_off);
    owners.emit_finish_matching(emitter, emit_release_pcre_handle);
    output.emit_load_base(emitter, "rax");
    output.emit_load_cursor(emitter, "rdx");
    emitter.instruction("sub rdx, rax");                                        // compute output byte length
    emitter.instruction("jmp __rt_preg_replace_callback_ret_linux_x86_64");     // share common epilogue

    // -- failure: PHP null for an invalid pattern or the removed /e modifier --
    emitter.label("__rt_preg_replace_callback_fail_linux_x86_64");
    emit_preg_replace_callback_null(emitter, "rax", "rdx");
    emitter.instruction("jmp __rt_preg_replace_callback_ret_linux_x86_64");     // box the null sentinel in the common epilogue

    emitter.label("__rt_preg_replace_callback_malloc_fail_linux_x86_64");
    owners.emit_retire_handle(emitter, emit_release_pcre_handle);
    emit_preg_replace_callback_null(emitter, "rax", "rdx");

    // -- box a string cell, or a real PHP null when the pointer is the null sentinel --
    emitter.label("__rt_preg_replace_callback_ret_linux_x86_64");
    elephc_memoir::values::scalar_storage::emit_load_null_sentinel(emitter, "r8");
    emitter.instruction("cmp rax, r8");                                         // did pattern validation fail and produce the null sentinel?
    emitter.instruction("je __rt_preg_replace_callback_box_null_linux_x86_64"); // box tag 8 instead of a null-sentinel string
    emitter.instruction("mov rdi, rax");                                        // low payload = string pointer
    emitter.instruction("mov rsi, rdx");                                        // high payload = string length
    elephc_memoir::emit_load_value_tag(emitter, "rax", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("call __rt_mixed_from_value");                          // persist and box the replacement string
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", boxed_result_off)); // keep the boxed cell across the output-buffer release
    output.emit_retire(emitter);
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", boxed_result_off)); // restore the boxed string cell
    emitter.instruction("jmp __rt_preg_replace_callback_boxed_linux_x86_64");   // return the boxed string cell
    emitter.label("__rt_preg_replace_callback_box_null_linux_x86_64");
    emitter.instruction("xor edi, edi");                                        // null has no low payload word
    emitter.instruction("xor esi, esi");                                        // null has no high payload word
    elephc_memoir::emit_load_value_tag(emitter, "rax", elephc_memoir::ValueTag::NULL);                                          // runtime tag 8 = PHP null
    emitter.instruction("call __rt_mixed_from_value");                          // box a real null Mixed cell
    emitter.label("__rt_preg_replace_callback_boxed_linux_x86_64");
    emitter.instruction(&format!("mov r12, QWORD PTR [rsp + {}]", saved_r12_off)); // restore the caller's offset vector scratch register
    emitter.instruction(&format!("add rsp, {}", stack_size));                   // release preg_replace_callback stack frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return to generated code

    emit_preg_replace_callback_rethrow(
        emitter,
        handler_off,
        "__rt_preg_replace_callback_threw_linux_x86_64",
        owners,
    );
}

/// Installs the setjmp boundary that owns this helper's private buffers.
///
/// `handler_off` is the 224-byte record. The first pass returns zero and enters
/// the replacement loop. A callback throw resumes at `threw_label` with the
/// original exception still in `_exc_value`. The caller unlinks the record on
/// both the success path and the throw path before any further call.
fn emit_preg_replace_callback_install_boundary(
    emitter: &mut Emitter,
    handler_off: usize,
    threw_label: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            elephc_memoir::activation_records::emit_save_sp_try_prefix(emitter, "x10", handler_off);
            TryRecord::Stack(elephc_memoir::RecordOffset::new(handler_off)).emit_publish_and_address_buffer(emitter);
            emitter.save_exception_handler();
            emitter.instruction(&format!("cbnz x0, {}", threw_label));          // nonzero means a callback throw resumed here
        }
        Arch::X86_64 => {
            elephc_memoir::activation_records::emit_save_sp_try_prefix(emitter, "r10", handler_off);
            TryRecord::Stack(elephc_memoir::RecordOffset::new(handler_off)).emit_publish_and_address_buffer(emitter);
            emitter.save_exception_handler();
            emitter.instruction("test eax, eax");                               // distinguish the first pass from a longjmp resume
            emitter.instruction(&format!("jnz {}", threw_label));               // nonzero means a callback throw resumed here
        }
    }
}

/// Unlinks this helper's handler so a later throw cannot longjmp into its frame.
///
/// Restores `_exc_handler_top` and `_rt_diag_suppression` from the record at
/// `handler_off`. Uses `x10`/`r10` only, so the output cursor in `x11`/`r11`
/// survives on the success path.
fn emit_preg_replace_callback_unlink_boundary(emitter: &mut Emitter, handler_off: usize) {
    let scratch = if emitter.target.arch == Arch::AArch64 { "x10" } else { "r10" };
    elephc_memoir::activation_records::emit_restore_sp_try_handler(emitter, scratch, handler_off);
}

/// Frees the helper-owned buffers after a callback throw, then resumes unwinding.
///
/// The output pointer is the stack slot growth updates, not a callee-saved
/// register `setjmp` restored to its pre-growth value. The matches array is
/// released with `__rt_decref_array` so a callback that stored it keeps the
/// surviving reference. `_exc_value` stays set so `__rt_throw_current`
/// rethrows the original exception.
fn emit_preg_replace_callback_rethrow(
    emitter: &mut Emitter,
    handler_off: usize,
    threw_label: &str,
    owners: CallbackOwners,
) {
    emitter.label(threw_label);
    emit_preg_replace_callback_unlink_boundary(emitter, handler_off);
    owners.emit_abort(emitter, emit_release_pcre_handle);
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("leave");                                           // restore entry alignment for the tail jump into the unwinder
    }
    crate::codegen_support::abi::emit_jump(emitter, "__rt_throw_current");
}

/// Frees an opaque handle through the host PCRE2 shim.
fn emit_release_pcre_handle(emitter: &mut Emitter) {
    emitter.bl_c("elephc_pcre2_v1_free");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::{AppleVariant, Arch, Platform, Target};

    /// The callback call sits inside the setjmp boundary, and the throw path frees
    /// the current output slot plus the other helper-owned buffers before rethrowing.
    /// Covers every supported target, including the iOS variants that share the
    /// AArch64 emitter.
    #[test]
    fn preg_replace_callback_throw_releases_private_buffers_on_every_target() {
        let targets = [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ];
        for target in targets {
            let mut emitter = Emitter::new(target);
            emit_preg_replace_callback(&mut emitter);
            assert_throw_boundary(&emitter.output(), target.arch);
        }
    }

    /// Checks one target's helper: setjmp guards the callback, and the throw
    /// label releases each private stack slot before rethrowing.
    ///
    /// Slot numbers come from the emitted loads and clears. A frame-layout
    /// change keeps this green as long as each release still retires the slot
    /// it loaded.
    fn assert_throw_boundary(asm: &str, arch: Arch) {
        let setjmp_at = asm.find("_setjmp").unwrap_or_else(|| panic!("missing setjmp:\n{asm}"));
        let invoke = if arch == Arch::X86_64 { "call r10" } else { "blr x10" };
        let invoke_at = asm
            .find(invoke)
            .unwrap_or_else(|| panic!("missing {invoke}:\n{asm}"));
        assert!(
            setjmp_at < invoke_at,
            "setjmp must run before the callback call"
        );
        assert!(
            asm.contains("__rt_preg_cb_ensure"),
            "output growth must publish through the ensure guard"
        );

        let threw = if arch == Arch::X86_64 {
            "__rt_preg_replace_callback_threw_linux_x86_64:"
        } else {
            "__rt_preg_replace_callback_threw:"
        };
        let region_at = asm
            .find(threw)
            .unwrap_or_else(|| panic!("missing {threw}:\n{asm}"));
        let region = &asm[region_at..];
        let rethrow_at = region
            .find("__rt_throw_current")
            .expect("throw path rethrows");
        let body = &region[..rethrow_at];
        let matches = released_slots(body, arch, "__rt_decref_array");
        let buffers = released_slots(body, arch, "__rt_heap_free_safe");
        assert_eq!(
            matches.len(),
            1,
            "throw path must release the matches array once:\n{body}"
        );
        assert_eq!(
            buffers.len(),
            3,
            "subject, output, and pending result must each be released:\n{body}"
        );
        let mut slots = matches;
        slots.extend(buffers);
        let mut unique = slots.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            unique.len(),
            slots.len(),
            "each throw-path release must retire a different slot: {slots:?}\n{body}"
        );
        assert!(body.contains("elephc_pcre2_v1_free"), "{body}");
        assert!(
            body.lines().any(|line| {
                let trimmed = line.trim();
                trimmed == "bl free" || trimmed == "bl _free" || trimmed == "call free"
            }),
            "throw path must free the offset-pair vector:\n{body}"
        );
        if arch == Arch::X86_64 {
            let leave_at = region
                .find("leave")
                .expect("x86 rethrow restores entry alignment");
            assert!(
                leave_at < rethrow_at,
                "leave before the tail jump into the unwinder"
            );
        }
    }

    /// Returns the stack slot each `helper` call loaded and then cleared.
    ///
    /// The helper call sits on the third instruction of the triple
    /// load / clear / call. The slot text is the frame offset the emitter
    /// chose, so the assertion follows the layout instead of naming it.
    fn released_slots(body: &str, arch: Arch, helper: &str) -> Vec<String> {
        let lines: Vec<&str> = body.lines().map(str::trim).collect();
        let call = if arch == Arch::X86_64 {
            format!("call {helper}")
        } else {
            format!("bl {helper}")
        };
        let mut slots = Vec::new();
        let mut index = 0;
        while index + 2 < lines.len() {
            if instruction_mnemonic(&lines[index + 2]) != call {
                index += 1;
                continue;
            }
            let loaded = stack_slot_operand(&lines[index], arch);
            let cleared = stack_slot_operand(&lines[index + 1], arch);
            assert_eq!(
                loaded, cleared,
                "{helper} must clear the slot it loaded:\n{}\n{}\n{body}",
                lines[index], lines[index + 1]
            );
            slots.push(loaded.expect("release loads a stack slot"));
            index += 3;
        }
        slots
    }

    /// Returns the instruction text of an assembly line, without its comment.
    fn instruction_mnemonic(line: &str) -> &str {
        line.split("//").next().unwrap_or(line).trim()
    }

    /// Returns the stack-slot operand shared by a load and the clear that follows it.
    fn stack_slot_operand(line: &str, arch: Arch) -> Option<String> {
        let code = instruction_mnemonic(line);
        let marker = if arch == Arch::X86_64 { "[rsp + " } else { "[sp, #" };
        let start = code.find(marker)? + marker.len();
        let end = start + code[start..].find(']')?;
        Some(code[start..end].to_string())
    }
}
