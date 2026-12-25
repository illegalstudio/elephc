//! Purpose:
//! Emits the `__rt_preg_grep_*` / `__rt_preg_filter_*` runtime helpers for PHP's
//! `preg_grep()` and `preg_filter()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - Mirrors php-src's `php_pcre_grep_impl()`: every entry is coerced to a string
//!   (strings directly, integers via `__rt_itoa`), matched with `pcre2_regexec_len`,
//!   and kept with its original key and value when `matched != invert`
//!   (`PREG_GREP_INVERT` = bit 0 of flags). `preg_filter` never inverts.
//! - On regex compilation failure the helper returns 0 (php-src returns `false`).
//! - Three representation variants per function: `_hash` for associative arrays,
//!   `_packed` for packed string arrays, `_mixed` to unbox a boxed Mixed array and
//!   re-box the fresh hash result.
//! - AArch64 input: x1=pattern ptr, x2=pattern len, x3=array, x4=flags; output x0.
//! - x86_64 input: rdi=pattern ptr, rsi=pattern len, rdx=array, rcx=flags; output rax.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits all preg_grep/preg_filter helpers for the active target.
pub(crate) fn emit_preg_grep(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_grep_linux_x86_64(emitter);
        return;
    }
    emit_preg_grep_arm64(emitter);
}

// ===========================================================================
// AArch64
// ===========================================================================

fn emit_preg_grep_arm64(emitter: &mut Emitter) {
    let regex_t_size = emitter.platform.regex_t_size();
    let regmatch_size = emitter.platform.regmatch_t_size();
    // Spill slots (hash and packed variants share the layout).
    let pat_ptr = 0;
    let pat_len = 8;
    let src = 16;
    let invert = 24;
    let regex_off = 32usize;
    let regmatch_off = regex_off + regex_t_size;
    let cursor = regmatch_off + regmatch_size;
    let key_lo = cursor + 8;
    let key_hi = key_lo + 8;
    let v_lo = key_hi + 8;
    let v_hi = v_lo + 8;
    let tag = v_hi + 8;
    let result = tag + 8;
    let subj_ptr = result + 8;
    let subj_len = subj_ptr + 8;
    let stripped_ptr = subj_len + 8;
    let stripped_len = stripped_ptr + 8;
    let cflags = stripped_len + 8;
    let idx = cflags + 8;
    let cell = idx + 8;
    let stack_size = (cell + 8 + 16 + 15) & !15;
    let save_off = stack_size - 16;

    // -- shared prologue for hash/packed: strip + compile --
    let prologue = |emitter: &mut Emitter, fail_label: &str| {
        emitter.instruction(&format!("sub sp, sp, #{}", stack_size));
        emitter.instruction(&format!("stp x29, x30, [sp, #{}]", save_off));
        emitter.instruction(&format!("add x29, sp, #{}", save_off));
        emitter.instruction(&format!("str x1, [sp, #{}]", pat_ptr));
        emitter.instruction(&format!("str x2, [sp, #{}]", pat_len));
        emitter.instruction(&format!("str x3, [sp, #{}]", src));
        emitter.instruction("and x9, x4, #1");                                 // invert = flags & PREG_GREP_INVERT
        emitter.instruction(&format!("str x9, [sp, #{}]", invert));
        emitter.instruction("bl __rt_preg_strip");                              // x1=stripped ptr, x2=len, x3=cflags
        emitter.instruction(&format!("str x1, [sp, #{}]", stripped_ptr));
        emitter.instruction(&format!("str x2, [sp, #{}]", stripped_len));
        emitter.instruction(&format!("str x3, [sp, #{}]", cflags));
        emitter.instruction(&format!("add x0, sp, #{}", regex_off));
        emitter.instruction(&format!("ldr x1, [sp, #{}]", stripped_ptr));
        emitter.instruction(&format!("ldr x2, [sp, #{}]", stripped_len));
        emitter.instruction(&format!("ldr x3, [sp, #{}]", cflags));
        emitter.bl_c("pcre2_regcomp_len");
        emitter.instruction(&format!("cbnz x0, {}", fail_label));
    };
    let epilogue = |emitter: &mut Emitter| {
        emitter.instruction(&format!("add x0, sp, #{}", regex_off));
        emitter.bl_c("pcre2_regfree");
        emitter.instruction(&format!("ldr x0, [sp, #{}]", result));
        emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));
        emitter.instruction(&format!("add sp, sp, #{}", stack_size));
        emitter.instruction("ret");
    };

    // -- subject coercion + match + keep, shared by hash loop --
    let match_and_maybe_keep = |emitter: &mut Emitter, loop_label: &str, sfx: &str| {
        // expects: tag in [sp,tag], v_lo/v_hi saved; subj computed into subj_ptr/subj_len
        emitter.instruction(&format!("add x0, sp, #{}", regex_off));
        emitter.instruction(&format!("ldr x1, [sp, #{}]", subj_ptr));
        emitter.instruction(&format!("ldr x2, [sp, #{}]", subj_len));
        emitter.instruction("mov x3, #1");
        emitter.instruction(&format!("add x4, sp, #{}", regmatch_off));
        emitter.instruction("mov x5, #0");
        emitter.bl_c("pcre2_regexec_len");
        emitter.instruction("cmp x0, #0");
        emitter.instruction("cset x9, eq");                                     // matched
        emitter.instruction(&format!("ldr x10, [sp, #{}]", invert));
        emitter.instruction("eor x9, x9, x10");                                 // keep = matched ^ invert
        emitter.instruction(&format!("cbz x9, {}", loop_label));
        // -- value ownership for the result hash --
        emitter.instruction(&format!("ldr x9, [sp, #{}]", tag));
        emitter.instruction("cmp x9, #1");
        emitter.instruction(&format!("b.eq __rt_preg_grep_val_str_{}", sfx));
        emitter.instruction("cmp x9, #4");
        emitter.instruction(&format!("b.lt __rt_preg_grep_val_copy_{}", sfx));
        emitter.instruction("cmp x9, #7");
        emitter.instruction(&format!("b.le __rt_preg_grep_val_ref_{}", sfx));
        emitter.instruction("cmp x9, #10");
        emitter.instruction(&format!("b.eq __rt_preg_grep_val_ref_{}", sfx));
        emitter.instruction("cmp x9, #11");
        emitter.instruction(&format!("b.eq __rt_preg_grep_val_ref_{}", sfx));
        emitter.instruction(&format!("b __rt_preg_grep_val_copy_{}", sfx));
        emitter.label(&format!("__rt_preg_grep_val_str_{}", sfx));
        emitter.instruction(&format!("ldr x1, [sp, #{}]", v_lo));
        emitter.instruction(&format!("ldr x2, [sp, #{}]", v_hi));
        emitter.bl_c("__rt_str_persist");
        emitter.instruction("mov x3, x1");
        emitter.instruction("mov x4, x2");
        emitter.instruction("mov x5, #1");
        emitter.instruction(&format!("b __rt_preg_grep_insert_{}", sfx));
        emitter.label(&format!("__rt_preg_grep_val_ref_{}", sfx));
        emitter.instruction(&format!("ldr x0, [sp, #{}]", v_lo));
        emitter.bl_c("__rt_incref");
        emitter.instruction(&format!("ldr x3, [sp, #{}]", v_lo));
        emitter.instruction("mov x4, xzr");
        emitter.instruction(&format!("ldr x5, [sp, #{}]", tag));
        emitter.instruction(&format!("b __rt_preg_grep_insert_{}", sfx));
        emitter.label(&format!("__rt_preg_grep_val_copy_{}", sfx));
        emitter.instruction(&format!("ldr x3, [sp, #{}]", v_lo));
        emitter.instruction(&format!("ldr x4, [sp, #{}]", v_hi));
        emitter.instruction(&format!("ldr x5, [sp, #{}]", tag));
        emitter.label(&format!("__rt_preg_grep_insert_{}", sfx));
        emitter.instruction(&format!("ldr x0, [sp, #{}]", result));
        emitter.instruction(&format!("ldr x1, [sp, #{}]", key_lo));
        emitter.instruction(&format!("ldr x2, [sp, #{}]", key_hi));
        emitter.bl_c("__rt_hash_set");
        emitter.instruction(&format!("str x0, [sp, #{}]", result));
        emitter.instruction(&format!("b {}", loop_label));
    };

    // -- hash variant --
    emitter.blank();
    emitter.comment("--- runtime: preg_grep (hash) ---");
    emitter.label_global("__rt_preg_grep_hash");
    prologue(emitter, "__rt_preg_grep_hash_fail");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", src));
    emitter.instruction("ldr x0, [x0, #8]");                                    // source capacity
    emitter.instruction(&format!("ldr x1, [sp, #{}]", src));
    emitter.instruction("ldr x1, [x1, #16]");                                   // source value tag
    emitter.bl_c("__rt_hash_new");
    emitter.instruction(&format!("str x0, [sp, #{}]", result));
    emitter.instruction(&format!("str xzr, [sp, #{}]", cursor));
    emitter.label("__rt_preg_grep_hash_loop");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", src));
    emitter.instruction(&format!("ldr x1, [sp, #{}]", cursor));
    emitter.bl_c("__rt_hash_iter_next");
    emitter.instruction("cmp x0, #-1");
    emitter.instruction("b.eq __rt_preg_grep_hash_done");
    emitter.instruction(&format!("str x0, [sp, #{}]", cursor));
    emitter.instruction(&format!("str x1, [sp, #{}]", key_lo));
    emitter.instruction(&format!("str x2, [sp, #{}]", key_hi));
    emitter.instruction(&format!("str x3, [sp, #{}]", v_lo));
    emitter.instruction(&format!("str x4, [sp, #{}]", v_hi));
    emitter.instruction(&format!("str x5, [sp, #{}]", tag));
    // coerce entry to subject string
    emitter.instruction(&format!("ldr x9, [sp, #{}]", tag));
    emitter.instruction("cmp x9, #1");
    emitter.instruction("b.eq __rt_preg_grep_hash_subj_str");
    emitter.instruction("cmp x9, #0");
    emitter.instruction("b.eq __rt_preg_grep_hash_subj_int");
    emitter.instruction("cmp x9, #3");
    emitter.instruction("b.eq __rt_preg_grep_hash_subj_bool");
    emitter.instruction(&format!("str xzr, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("str xzr, [sp, #{}]", subj_len));
    emitter.instruction("b __rt_preg_grep_hash_match");
    emitter.label("__rt_preg_grep_hash_subj_bool");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", v_lo));
    emitter.instruction("cbz x9, __rt_preg_grep_hash_subj_empty");
    emitter.instruction("mov x0, x9");
    emitter.bl_c("__rt_itoa");                                                 // true coerces to "1"
    emitter.instruction(&format!("str x0, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("str x1, [sp, #{}]", subj_len));
    emitter.instruction("b __rt_preg_grep_hash_match");
    emitter.label("__rt_preg_grep_hash_subj_empty");
    emitter.instruction(&format!("str xzr, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("str xzr, [sp, #{}]", subj_len));
    emitter.instruction("b __rt_preg_grep_hash_match");
    emitter.label("__rt_preg_grep_hash_subj_str");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", v_lo));
    emitter.instruction(&format!("str x9, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("ldr x9, [sp, #{}]", v_hi));
    emitter.instruction(&format!("str x9, [sp, #{}]", subj_len));
    emitter.instruction("b __rt_preg_grep_hash_match");
    emitter.label("__rt_preg_grep_hash_subj_int");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", v_lo));
    emitter.bl_c("__rt_itoa");                                                 // x1=ptr, x2=len
    emitter.instruction(&format!("str x1, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("str x2, [sp, #{}]", subj_len));
    emitter.label("__rt_preg_grep_hash_match");
    match_and_maybe_keep(emitter, "__rt_preg_grep_hash_loop", "h");
    emitter.label("__rt_preg_grep_hash_done");
    epilogue(emitter);
    emitter.label("__rt_preg_grep_hash_fail");
    emitter.instruction("mov x0, #0");                                          // compile failure → 0 (php-src false)
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));
    emitter.instruction("ret");

    // -- packed variant --
    emitter.blank();
    emitter.comment("--- runtime: preg_grep (packed) ---");
    emitter.label_global("__rt_preg_grep_packed");
    prologue(emitter, "__rt_preg_grep_packed_fail");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", src));
    emitter.instruction("ldr x0, [x0]");                                        // packed length
    emitter.instruction("mov x1, #1");                                         // string value tag
    emitter.bl_c("__rt_hash_new");
    emitter.instruction(&format!("str x0, [sp, #{}]", result));
    emitter.instruction(&format!("str xzr, [sp, #{}]", idx));
    emitter.label("__rt_preg_grep_packed_loop");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", idx));
    emitter.instruction(&format!("ldr x10, [sp, #{}]", src));
    emitter.instruction("ldr x10, [x10]");                                      // len
    emitter.instruction("cmp x9, x10");
    emitter.instruction("b.hs __rt_preg_grep_packed_done");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", src));
    emitter.instruction("ldr x11, [x10, #16]");                                 // elem_size
    emitter.instruction("cmp x11, #16");
    emitter.instruction("b.eq __rt_preg_grep_packed_str");
    emitter.instruction("ldr x11, [x10, #-8]");                                 // heap kind word
    emitter.instruction("lsr x11, x11, #8");
    emitter.instruction("and x11, x11, #0x7f");
    emitter.instruction("cmp x11, #7");
    emitter.instruction("b.ne __rt_preg_grep_packed_raw");
    // -- 8-byte boxed Mixed slots: slot = src + 24 + i*8 --
    emitter.instruction("add x10, x10, #24");
    emitter.instruction("lsl x11, x9, #3");
    emitter.instruction("add x10, x10, x11");
    emitter.instruction("ldr x12, [x10]");                                     // boxed cell
    emitter.instruction(&format!("str x12, [sp, #{}]", cell));                  // spill cell across helper calls
    emitter.instruction("ldr x13, [x12]");                                     // element tag
    emitter.instruction(&format!("str x13, [sp, #{}]", tag));
    emitter.instruction("ldr x13, [x12, #8]");
    emitter.instruction(&format!("str x13, [sp, #{}]", v_lo));
    emitter.instruction("ldr x13, [x12, #16]");
    emitter.instruction(&format!("str x13, [sp, #{}]", v_hi));
    emitter.instruction(&format!("ldr x9, [sp, #{}]", tag));
    emitter.instruction("cmp x9, #1");
    emitter.instruction("b.eq __rt_preg_grep_packed_subj_str");
    emitter.instruction("cmp x9, #0");
    emitter.instruction("b.eq __rt_preg_grep_packed_subj_int");
    emitter.instruction("cmp x9, #3");
    emitter.instruction("b.eq __rt_preg_grep_packed_subj_bool");
    emitter.instruction(&format!("str xzr, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("str xzr, [sp, #{}]", subj_len));
    emitter.instruction("b __rt_preg_grep_packed_subj_done");
    emitter.label("__rt_preg_grep_packed_subj_bool");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", v_lo));
    emitter.instruction("cbz x9, __rt_preg_grep_packed_subj_done");
    emitter.instruction("mov x0, x9");
    emitter.bl_c("__rt_itoa");                                                 // true coerces to "1"
    emitter.instruction(&format!("str x0, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("str x1, [sp, #{}]", subj_len));
    emitter.label("__rt_preg_grep_packed_subj_str");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", v_lo));
    emitter.instruction(&format!("str x9, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("ldr x9, [sp, #{}]", v_hi));
    emitter.instruction(&format!("str x9, [sp, #{}]", subj_len));
    emitter.instruction("b __rt_preg_grep_packed_subj_done");
    emitter.label("__rt_preg_grep_packed_subj_int");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", v_lo));
    emitter.bl_c("__rt_itoa");                                                 // x0=ptr, x1=len
    emitter.instruction(&format!("str x0, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("str x1, [sp, #{}]", subj_len));
    emitter.label("__rt_preg_grep_packed_subj_done");
    // keep the boxed cell itself as a tag-7 Mixed value
    emitter.instruction(&format!("ldr x9, [sp, #{}]", cell));
    emitter.instruction(&format!("str x9, [sp, #{}]", v_lo));
    emitter.instruction(&format!("str xzr, [sp, #{}]", v_hi));
    emitter.instruction("mov x9, #7");
    emitter.instruction(&format!("str x9, [sp, #{}]", tag));
    emitter.instruction(&format!("ldr x9, [sp, #{}]", idx));
    emitter.instruction(&format!("str x9, [sp, #{}]", key_lo));                // int key
    emitter.instruction("mov x9, #-1");
    emitter.instruction(&format!("str x9, [sp, #{}]", key_hi));                // int-key sentinel
    emitter.instruction(&format!("ldr x9, [sp, #{}]", idx));
    emitter.instruction("add x9, x9, #1");
    emitter.instruction(&format!("str x9, [sp, #{}]", idx));
    emitter.instruction("b __rt_preg_grep_packed_match");
    // -- 8-byte raw scalar slots: treat every element as an integer --
    emitter.label("__rt_preg_grep_packed_raw");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", src));
    emitter.instruction("add x10, x10, #24");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", idx));
    emitter.instruction("lsl x11, x9, #3");
    emitter.instruction("add x10, x10, x11");
    emitter.instruction("ldr x12, [x10]");                                     // raw scalar
    emitter.instruction("mov x0, x12");
    emitter.bl_c("__rt_itoa");                                                 // x0=ptr, x1=len
    emitter.instruction(&format!("str x0, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("str x1, [sp, #{}]", subj_len));
    emitter.instruction(&format!("str x12, [sp, #{}]", v_lo));
    emitter.instruction(&format!("str xzr, [sp, #{}]", v_hi));
    emitter.instruction(&format!("str xzr, [sp, #{}]", tag));                          // keep as int
    emitter.instruction(&format!("ldr x9, [sp, #{}]", idx));
    emitter.instruction(&format!("str x9, [sp, #{}]", key_lo));
    emitter.instruction("mov x9, #-1");
    emitter.instruction(&format!("str x9, [sp, #{}]", key_hi));
    emitter.instruction(&format!("ldr x9, [sp, #{}]", idx));
    emitter.instruction("add x9, x9, #1");
    emitter.instruction(&format!("str x9, [sp, #{}]", idx));
    emitter.instruction("b __rt_preg_grep_packed_match");
    // -- 16-byte string slots: slot = src + 24 + i*16 --
    emitter.label("__rt_preg_grep_packed_str");
    emitter.instruction(&format!("ldr x10, [sp, #{}]", src));
    emitter.instruction("add x10, x10, #24");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", idx));
    emitter.instruction("lsl x11, x9, #4");
    emitter.instruction("add x10, x10, x11");
    emitter.instruction("ldr x12, [x10]");                                     // value ptr
    emitter.instruction("ldr x13, [x10, #8]");                                 // value len
    emitter.instruction(&format!("str x12, [sp, #{}]", subj_ptr));
    emitter.instruction(&format!("str x13, [sp, #{}]", subj_len));
    emitter.instruction(&format!("str x9, [sp, #{}]", key_lo));                // int key
    emitter.instruction("mov x9, #-1");
    emitter.instruction(&format!("str x9, [sp, #{}]", key_hi));                // int-key sentinel
    emitter.instruction(&format!("str x12, [sp, #{}]", v_lo));
    emitter.instruction(&format!("str x13, [sp, #{}]", v_hi));
    emitter.instruction("mov x9, #1");
    emitter.instruction(&format!("str x9, [sp, #{}]", tag));
    emitter.instruction(&format!("ldr x9, [sp, #{}]", idx));
    emitter.instruction("add x9, x9, #1");
    emitter.instruction(&format!("str x9, [sp, #{}]", idx));
    emitter.label("__rt_preg_grep_packed_match");
    match_and_maybe_keep(emitter, "__rt_preg_grep_packed_loop", "p");
    emitter.label("__rt_preg_grep_packed_done");
    epilogue(emitter);
    emitter.label("__rt_preg_grep_packed_fail");
    emitter.instruction("mov x0, #0");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));
    emitter.instruction("ret");

    // -- mixed dispatch variant --
    emitter.blank();
    emitter.comment("--- runtime: preg_grep (mixed dispatch) ---");
    emitter.label_global("__rt_preg_grep_mixed");
    emitter.instruction("sub sp, sp, #48");
    emitter.instruction("stp x29, x30, [sp, #32]");
    emitter.instruction("add x29, sp, #32");
    emitter.instruction("str x4, [sp, #24]");                                   // save flags
    emitter.instruction("str x1, [sp, #0]");                                    // save pattern ptr
    emitter.instruction("str x2, [sp, #8]");                                    // save pattern len
    emitter.instruction("ldr x9, [x3]");                                        // boxed tag
    emitter.instruction("ldr x3, [x3, #8]");                                    // unbox payload
    emitter.instruction("cbz x3, __rt_preg_grep_mixed_bad");
    emitter.instruction("cmp x9, #4");
    emitter.instruction("b.eq __rt_preg_grep_mixed_packed");
    emitter.instruction("cmp x9, #5");
    emitter.instruction("b.ne __rt_preg_grep_mixed_bad");
    emitter.instruction(&format!("ldr x1, [sp, #0]"));
    emitter.instruction(&format!("ldr x2, [sp, #8]"));
    emitter.instruction(&format!("ldr x4, [sp, #24]"));
    emitter.instruction("bl __rt_preg_grep_hash");
    emitter.instruction("b __rt_preg_grep_mixed_box");
    emitter.label("__rt_preg_grep_mixed_packed");
    emitter.instruction(&format!("ldr x1, [sp, #0]"));
    emitter.instruction(&format!("ldr x2, [sp, #8]"));
    emitter.instruction(&format!("ldr x4, [sp, #24]"));
    emitter.instruction("bl __rt_preg_grep_packed");
    emitter.label("__rt_preg_grep_mixed_box");
    emitter.instruction("cbz x0, __rt_preg_grep_mixed_zero");                   // compile failure → 0
    emitter.instruction("str x0, [sp, #16]");                                   // raw result
    emitter.instruction("mov x1, x0");
    emitter.instruction("mov x0, #5");                                          // tag 5 = assoc array
    emitter.instruction("mov x2, xzr");
    emitter.bl_c("__rt_mixed_from_value");                                      // x0 = boxed result
    emitter.instruction("mov x9, x0");                                          // keep the boxed result
    emitter.instruction("mov x0, x9");
    emitter.instruction("ldp x29, x30, [sp, #32]");
    emitter.instruction("add sp, sp, #48");
    emitter.instruction("ret");
    emitter.label("__rt_preg_grep_mixed_zero");
    emitter.instruction("mov x0, #3");                                          // tag 3 = bool
    emitter.instruction("mov x1, #0");                                          // false payload
    emitter.instruction("mov x2, xzr");
    emitter.bl_c("__rt_mixed_from_value");                                      // return boxed false like php-src
    emitter.instruction("ldp x29, x30, [sp, #32]");
    emitter.instruction("add sp, sp, #48");
    emitter.instruction("ret");
    emitter.label("__rt_preg_grep_mixed_bad");
    emitter.instruction("mov x0, #3");                                          // tag 3 = bool
    emitter.instruction("mov x1, #0");                                          // non-array payload → boxed false
    emitter.instruction("mov x2, xzr");
    emitter.instruction("bl __rt_mixed_from_value");
    emitter.instruction("ldp x29, x30, [sp, #32]");
    emitter.instruction("add sp, sp, #48");
    emitter.instruction("ret");

    // -- preg_filter wrappers: clear the invert bit, tail-call the grep variant --
    emitter.blank();
    emitter.comment("--- runtime: preg_filter (invert cleared) ---");
    emitter.label_global("__rt_preg_filter_hash");
    emitter.instruction("bic x4, x4, #1");
    emitter.instruction("b __rt_preg_grep_hash");
    emitter.label_global("__rt_preg_filter_packed");
    emitter.instruction("bic x4, x4, #1");
    emitter.instruction("b __rt_preg_grep_packed");
    emitter.label_global("__rt_preg_filter_mixed");
    emitter.instruction("bic x4, x4, #1");
    emitter.instruction("b __rt_preg_grep_mixed");
}

// ===========================================================================
// x86_64
// ===========================================================================

fn emit_preg_grep_linux_x86_64(emitter: &mut Emitter) {
    let regex_t_size = emitter.platform.regex_t_size();
    let regmatch_size = emitter.platform.regmatch_t_size();
    let pat_ptr = 0;
    let pat_len = 8;
    let src = 16;
    let invert = 24;
    let regex_off = 32usize;
    let regmatch_off = regex_off + regex_t_size;
    let cursor = regmatch_off + regmatch_size;
    let key_lo = cursor + 8;
    let key_hi = key_lo + 8;
    let v_lo = key_hi + 8;
    let v_hi = v_lo + 8;
    let tag = v_hi + 8;
    let result = tag + 8;
    let subj_ptr = result + 8;
    let subj_len = subj_ptr + 8;
    let stripped_ptr = subj_len + 8;
    let stripped_len = stripped_ptr + 8;
    let cflags = stripped_len + 8;
    let idx = cflags + 8;
    let cell = idx + 8;
    let stack_size = (cell + 8 + 15) & !15;

    let prologue = |emitter: &mut Emitter, fail_label: &str| {
        emitter.instruction("push rbp");
        emitter.instruction("mov rbp, rsp");
        emitter.instruction(&format!("sub rsp, {}", stack_size));
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdi", pat_ptr));
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rsi", pat_len));
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", src));
        emitter.instruction("mov rax, rcx");
        emitter.instruction("and rax, 1");                                      // invert = flags & PREG_GREP_INVERT
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", invert));
        emitter.instruction("mov rax, rdi");
        emitter.instruction("mov rdx, rsi");
        emitter.instruction("call __rt_preg_strip");                            // rax=stripped ptr, rdx=len, rcx=cflags
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", stripped_ptr));
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", stripped_len));
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", cflags));
        emitter.instruction(&format!("lea rdi, [rsp + {}]", regex_off));
        emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", stripped_ptr));
        emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", stripped_len));
        emitter.instruction(&format!("mov ecx, DWORD PTR [rsp + {}]", cflags));
        emitter.bl_c("pcre2_regcomp_len");
        emitter.instruction(&format!("test eax, eax"));
        emitter.instruction(&format!("jnz {}", fail_label));
    };
    let epilogue = |emitter: &mut Emitter| {
        emitter.instruction(&format!("lea rdi, [rsp + {}]", regex_off));
        emitter.bl_c("pcre2_regfree");
        emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", result));
        emitter.instruction(&format!("add rsp, {}", stack_size));
        emitter.instruction("pop rbp");
        emitter.instruction("ret");
    };
    let match_and_maybe_keep = |emitter: &mut Emitter, loop_label: &str, sfx: &str| {
        emitter.instruction(&format!("lea rdi, [rsp + {}]", regex_off));
        emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", subj_ptr));
        emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", subj_len));
        emitter.instruction("mov ecx, 1");
        emitter.instruction(&format!("lea r8, [rsp + {}]", regmatch_off));
        emitter.instruction("xor r9d, r9d");
        emitter.bl_c("pcre2_regexec_len");
        emitter.instruction("xor r10, r10");
        emitter.instruction("test eax, eax");
        emitter.instruction("sete r10b");                                       // matched
        emitter.instruction(&format!("mov r11, QWORD PTR [rsp + {}]", invert));
        emitter.instruction("xor r10, r11");                                    // keep = matched ^ invert
        emitter.instruction(&format!("test r10, r10"));
        emitter.instruction(&format!("jz {}", loop_label));
        // -- value ownership for the result hash --
        emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", tag));
        emitter.instruction("cmp r9, 1");
        emitter.instruction(&format!("je __rt_preg_grep_val_str_x_{}", sfx));
        emitter.instruction("cmp r9, 4");
        emitter.instruction(&format!("jb __rt_preg_grep_val_copy_x_{}", sfx));
        emitter.instruction("cmp r9, 7");
        emitter.instruction(&format!("jle __rt_preg_grep_val_ref_x_{}", sfx));
        emitter.instruction("cmp r9, 10");
        emitter.instruction(&format!("je __rt_preg_grep_val_ref_x_{}", sfx));
        emitter.instruction("cmp r9, 11");
        emitter.instruction(&format!("je __rt_preg_grep_val_ref_x_{}", sfx));
        emitter.instruction(&format!("jmp __rt_preg_grep_val_copy_x_{}", sfx));
        emitter.label(&format!("__rt_preg_grep_val_str_x_{}", sfx));
        emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", v_lo));
        emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", v_hi));
        emitter.bl_c("__rt_str_persist");                                       // rax=ptr, rdx=len
        emitter.instruction("mov rcx, rax");
        emitter.instruction("mov r8, rdx");
        emitter.instruction("mov r9, 1");
        emitter.instruction(&format!("jmp __rt_preg_grep_insert_x_{}", sfx));
        emitter.label(&format!("__rt_preg_grep_val_ref_x_{}", sfx));
        emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", v_lo));
        emitter.bl_c("__rt_incref");
        emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", v_lo));
        emitter.instruction("xor r8d, r8d");
        emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", tag));
        emitter.instruction(&format!("jmp __rt_preg_grep_insert_x_{}", sfx));
        emitter.label(&format!("__rt_preg_grep_val_copy_x_{}", sfx));
        emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", v_lo));
        emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {}]", v_hi));
        emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", tag));
        emitter.label(&format!("__rt_preg_grep_insert_x_{}", sfx));
        emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", result));
        emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", key_lo));
        emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {}]", key_hi));
        emitter.bl_c("__rt_hash_set");
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", result));
        emitter.instruction(&format!("jmp {}", loop_label));
    };

    // -- hash variant --
    emitter.blank();
    emitter.comment("--- runtime: preg_grep (hash) ---");
    emitter.label_global("__rt_preg_grep_hash");
    prologue(emitter, "__rt_preg_grep_hash_fail_x");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", src));
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // source capacity
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", src));
    emitter.instruction("mov rsi, QWORD PTR [rax + 16]");                       // source value tag
    emitter.bl_c("__rt_hash_new");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", result));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", cursor));
    emitter.label("__rt_preg_grep_hash_loop_x");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", src));
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {}]", cursor));
    emitter.bl_c("__rt_hash_iter_next");
    emitter.instruction("cmp rax, -1");
    emitter.instruction("je __rt_preg_grep_hash_done_x");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", cursor));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdi", key_lo));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", key_hi));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rcx", v_lo));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r8", v_hi));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", tag));
    // coerce entry to subject string
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", tag));
    emitter.instruction("cmp r9, 1");
    emitter.instruction("je __rt_preg_grep_hash_subj_str_x");
    emitter.instruction("cmp r9, 0");
    emitter.instruction("je __rt_preg_grep_hash_subj_int_x");
    emitter.instruction("cmp r9, 3");
    emitter.instruction("je __rt_preg_grep_hash_subj_bool_x");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", subj_ptr));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", subj_len));
    emitter.instruction("jmp __rt_preg_grep_hash_match_x");
    emitter.label("__rt_preg_grep_hash_subj_bool_x");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", v_lo));
    emitter.instruction("test rax, rax");
    emitter.instruction("jz __rt_preg_grep_hash_subj_empty_x");
    emitter.bl_c("__rt_itoa");                                                 // true coerces to "1"
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subj_ptr));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", subj_len));
    emitter.instruction("jmp __rt_preg_grep_hash_match_x");
    emitter.label("__rt_preg_grep_hash_subj_empty_x");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", subj_ptr));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", subj_len));
    emitter.instruction("jmp __rt_preg_grep_hash_match_x");
    emitter.label("__rt_preg_grep_hash_subj_str_x");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", v_lo));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subj_ptr));
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", v_hi));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subj_len));
    emitter.instruction("jmp __rt_preg_grep_hash_match_x");
    emitter.label("__rt_preg_grep_hash_subj_int_x");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", v_lo));
    emitter.bl_c("__rt_itoa");                                                 // rax=ptr, rdx=len
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subj_ptr));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", subj_len));
    emitter.label("__rt_preg_grep_hash_match_x");
    match_and_maybe_keep(emitter, "__rt_preg_grep_hash_loop_x", "h");
    emitter.label("__rt_preg_grep_hash_done_x");
    epilogue(emitter);
    emitter.label("__rt_preg_grep_hash_fail_x");
    emitter.instruction("xor eax, eax");
    emitter.instruction(&format!("add rsp, {}", stack_size));
    emitter.instruction("pop rbp");
    emitter.instruction("ret");

    // -- packed variant --
    emitter.blank();
    emitter.comment("--- runtime: preg_grep (packed) ---");
    emitter.label_global("__rt_preg_grep_packed");
    prologue(emitter, "__rt_preg_grep_packed_fail_x");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", src));
    emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // packed length
    emitter.instruction("mov rsi, 1");                                          // string value tag
    emitter.bl_c("__rt_hash_new");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", result));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", idx));
    emitter.label("__rt_preg_grep_packed_loop_x");
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", idx));
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", src));
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // len
    emitter.instruction("cmp r9, r10");
    emitter.instruction("jae __rt_preg_grep_packed_done_x");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", src));
    emitter.instruction("mov r11, QWORD PTR [r10 + 16]");                       // elem_size
    emitter.instruction("cmp r11, 16");
    emitter.instruction("je __rt_preg_grep_packed_str_x");
    emitter.instruction("mov r11, QWORD PTR [r10 - 8]");                        // heap kind word
    emitter.instruction("shr r11, 8");
    emitter.instruction("and r11, 0x7f");
    emitter.instruction("cmp r11, 7");
    emitter.instruction("jne __rt_preg_grep_packed_raw_x");
    // -- 8-byte boxed Mixed slots: slot = src + 24 + i*8 --
    emitter.instruction("add r10, 24");
    emitter.instruction("mov rcx, r9");
    emitter.instruction("shl rcx, 3");                                          // i*8
    emitter.instruction("add r10, rcx");
    emitter.instruction("mov r12, QWORD PTR [r10]");                           // boxed cell
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r12", cell));       // spill cell across helper calls
    emitter.instruction("mov r13, QWORD PTR [r12]");                           // element tag
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r13", tag));
    emitter.instruction("mov r13, QWORD PTR [r12 + 8]");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r13", v_lo));
    emitter.instruction("mov r13, QWORD PTR [r12 + 16]");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r13", v_hi));
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", tag));
    emitter.instruction("cmp r9, 1");
    emitter.instruction("je __rt_preg_grep_packed_subj_str_x");
    emitter.instruction("cmp r9, 0");
    emitter.instruction("je __rt_preg_grep_packed_subj_int_x");
    emitter.instruction("cmp r9, 3");
    emitter.instruction("je __rt_preg_grep_packed_subj_bool_x");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", subj_ptr));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", subj_len));
    emitter.instruction("jmp __rt_preg_grep_packed_subj_done_x");
    emitter.label("__rt_preg_grep_packed_subj_bool_x");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", v_lo));
    emitter.instruction("test rax, rax");
    emitter.instruction("jz __rt_preg_grep_packed_subj_done_x");
    emitter.bl_c("__rt_itoa");                                                 // true coerces to "1"
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subj_ptr));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", subj_len));
    emitter.label("__rt_preg_grep_packed_subj_str_x");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", v_lo));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subj_ptr));
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", v_hi));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subj_len));
    emitter.instruction("jmp __rt_preg_grep_packed_subj_done_x");
    emitter.label("__rt_preg_grep_packed_subj_int_x");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", v_lo));
    emitter.bl_c("__rt_itoa");                                                 // rax=ptr, rdx=len
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subj_ptr));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", subj_len));
    emitter.label("__rt_preg_grep_packed_subj_done_x");
    // keep the boxed cell itself as a tag-7 Mixed value
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", cell));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", v_lo));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", v_hi));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 7", tag));
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", idx));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", key_lo));      // int key
    emitter.instruction("mov r9, -1");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", key_hi));      // int-key sentinel
    emitter.instruction(&format!("add QWORD PTR [rsp + {}], 1", idx));
    emitter.instruction("jmp __rt_preg_grep_packed_match_x");
    // -- 8-byte raw scalar slots: treat every element as an integer --
    emitter.label("__rt_preg_grep_packed_raw_x");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", src));
    emitter.instruction("add r10, 24");
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", idx));
    emitter.instruction("shl rcx, 3");
    emitter.instruction("add r10, rcx");
    emitter.instruction("mov r12, QWORD PTR [r10]");                           // raw scalar
    emitter.instruction("mov rax, r12");
    emitter.bl_c("__rt_itoa");                                                 // rax=ptr, rdx=len
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", subj_ptr));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rdx", subj_len));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r12", v_lo));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", v_hi));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", tag));          // keep as int
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", idx));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", key_lo));
    emitter.instruction("mov r9, -1");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", key_hi));
    emitter.instruction(&format!("add QWORD PTR [rsp + {}], 1", idx));
    emitter.instruction("jmp __rt_preg_grep_packed_match_x");
    // -- 16-byte string slots: slot = src + 24 + i*16 --
    emitter.label("__rt_preg_grep_packed_str_x");
    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", src));
    emitter.instruction("add r10, 24");
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {}]", idx));
    emitter.instruction("shl rcx, 4");                                          // i*16
    emitter.instruction("add r10, rcx");
    emitter.instruction("mov r12, QWORD PTR [r10]");                           // value ptr
    emitter.instruction("mov r13, QWORD PTR [r10 + 8]");                       // value len
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r12", subj_ptr));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r13", subj_len));
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", idx));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", key_lo));      // int key
    emitter.instruction("mov r9, -1");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r9", key_hi));      // int-key sentinel
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r12", v_lo));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r13", v_hi));
    emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 1", tag));
    emitter.instruction(&format!("add QWORD PTR [rsp + {}], 1", idx));
    emitter.label("__rt_preg_grep_packed_match_x");
    match_and_maybe_keep(emitter, "__rt_preg_grep_packed_loop_x", "p");
    emitter.label("__rt_preg_grep_packed_done_x");
    epilogue(emitter);
    emitter.label("__rt_preg_grep_packed_fail_x");
    emitter.instruction("xor eax, eax");
    emitter.instruction(&format!("add rsp, {}", stack_size));
    emitter.instruction("pop rbp");
    emitter.instruction("ret");

    // -- mixed dispatch variant --
    emitter.blank();
    emitter.comment("--- runtime: preg_grep (mixed dispatch) ---");
    emitter.label_global("__rt_preg_grep_mixed");
    emitter.instruction("push rbp");
    emitter.instruction("mov rbp, rsp");
    emitter.instruction("sub rsp, 48");
    emitter.instruction(&format!("mov QWORD PTR [rsp + 24], rcx", ));           // save flags
    emitter.instruction("mov QWORD PTR [rsp + 0], rdi");                        // save pattern ptr
    emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                        // save pattern len
    emitter.instruction("mov r9, QWORD PTR [rdx]");                             // boxed tag
    emitter.instruction("mov rdx, QWORD PTR [rdx + 8]");                        // unbox payload
    emitter.instruction("test rdx, rdx");
    emitter.instruction("jz __rt_preg_grep_mixed_bad_x");
    emitter.instruction("cmp r9, 4");
    emitter.instruction("je __rt_preg_grep_mixed_packed_x");
    emitter.instruction("cmp r9, 5");
    emitter.instruction("jne __rt_preg_grep_mixed_bad_x");
    emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");
    emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");
    emitter.instruction("mov rcx, QWORD PTR [rsp + 24]");
    emitter.bl_c("__rt_preg_grep_hash");
    emitter.instruction("jmp __rt_preg_grep_mixed_box_x");
    emitter.label("__rt_preg_grep_mixed_packed_x");
    emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");
    emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");
    emitter.instruction("mov rcx, QWORD PTR [rsp + 24]");
    emitter.bl_c("__rt_preg_grep_packed");
    emitter.label("__rt_preg_grep_mixed_box_x");
    emitter.instruction("test rax, rax");
    emitter.instruction("jz __rt_preg_grep_mixed_zero_x");                      // compile failure → boxed false
    emitter.instruction("mov QWORD PTR [rsp + 16], rax");                       // raw result
    emitter.instruction("mov rdi, rax");                                        // payload lo
    emitter.instruction("xor esi, esi");                                        // payload hi
    emitter.instruction("mov rax, 5");                                          // tag 5 = assoc array (rax = tag)
    emitter.bl_c("__rt_mixed_from_value");                                      // rax = boxed result
    emitter.instruction("mov QWORD PTR [rsp + 8], rax");                        // boxed result
    emitter.instruction("mov rax, QWORD PTR [rsp + 8]");
    emitter.label("__rt_preg_grep_mixed_ret_x");
    emitter.instruction("add rsp, 48");
    emitter.instruction("pop rbp");
    emitter.instruction("ret");
    emitter.label("__rt_preg_grep_mixed_zero_x");
    emitter.instruction("mov rax, 3");                                          // tag 3 = bool (rax = tag)
    emitter.instruction("xor edi, edi");                                        // false payload lo
    emitter.instruction("xor esi, esi");                                        // payload hi
    emitter.bl_c("__rt_mixed_from_value");                                      // compile failure → boxed false
    emitter.instruction("add rsp, 48");
    emitter.instruction("pop rbp");
    emitter.instruction("ret");
    emitter.label("__rt_preg_grep_mixed_bad_x");
    emitter.instruction("mov rax, 3");                                          // tag 3 = bool (rax = tag)
    emitter.instruction("xor edi, edi");                                        // false payload lo
    emitter.instruction("xor esi, esi");                                        // payload hi
    emitter.bl_c("__rt_mixed_from_value");                                      // return boxed false like php-src
    emitter.instruction("add rsp, 48");
    emitter.instruction("pop rbp");
    emitter.instruction("ret");

    // -- preg_filter wrappers: clear the invert bit, tail-call the grep variant --
    emitter.blank();
    emitter.comment("--- runtime: preg_filter (invert cleared) ---");
    emitter.label_global("__rt_preg_filter_hash");
    emitter.instruction("and rcx, -2");
    emitter.instruction("jmp __rt_preg_grep_hash");
    emitter.label_global("__rt_preg_filter_packed");
    emitter.instruction("and rcx, -2");
    emitter.instruction("jmp __rt_preg_grep_packed");
    emitter.label_global("__rt_preg_filter_mixed");
    emitter.instruction("and rcx, -2");
    emitter.instruction("jmp __rt_preg_grep_mixed");
}
