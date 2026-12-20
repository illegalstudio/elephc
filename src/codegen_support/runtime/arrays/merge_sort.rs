//! Purpose:
//! Emits `__rt_merge_sort`, the one stable `O(n log n)` slot permuter behind `sort()`,
//! `rsort()` and `usort()` for indexed arrays whose payload slots are 8 or 16 bytes wide.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::managed` through `arrays::emit_merge_sort`.
//! - The `__rt_sort_int`, `__rt_rsort_int`, `__rt_sort_str`, `__rt_rsort_str`, `__rt_usort`
//!   and `__rt_usort_str` entry stubs, which only choose a comparison thunk and tail-call here.
//!
//! Key details:
//! - Contract: `__rt_merge_sort(base, nbytes, esize, thunk, userfn, env)`, with `base` the first
//!   payload slot, `nbytes` the byte length of the whole payload, `esize` 8 or 16 and `thunk`
//!   the address of `thunk(pa, pb, userfn, env) -> int`, where `pa`/`pb` point at two slots and
//!   a result above zero means the left slot must move behind the right one.
//! - The sort is a bottom-up merge sort, so it needs no recursion (the runtime has a bounded
//!   stack) and never performs more than `n * ceil(log2 n)` comparisons whatever the input is.
//!   A merge only moves the right slot ahead when the thunk reports `> 0`, which makes every
//!   sort stable like PHP 8's, and `<= 0` for equal elements keeps their original order.
//! - The array is only read until the last step: the merge passes ping-pong between two
//!   scratch buffers, and the sorted result is copied back in one non-calling loop. A user
//!   comparator that throws therefore leaves the array holding every element exactly once, in
//!   its original order, as in PHP, and a comparator that answers inconsistently can only
//!   produce some permutation of the slots, never a duplicated, lost or out-of-bounds one.
//! - The scratch is `malloc`ed outside the PHP heap, so it is charged against `memory_limit`
//!   through the bridge accounting (`elephc_memory_charge` / `elephc_memory_release`, see
//!   `bridge_memory.rs`) BEFORE it is allocated: an over-limit sort dies with PHP's "Allowed
//!   memory size" fatal, and `memory_get_usage()` counts the live buffers, also from inside a
//!   user comparator. The sort runs under an exception boundary (the same try handler a
//!   hash user sort installs), so a throwing comparator frees the buffers and releases the
//!   charge before the exception is chained and rethrown. `exit()` ends the process, and the
//!   `--web` request reset zeroes the bridge charge.
//! - Slots are copied as plain words, so string payload ownership stays with the array and no
//!   refcount traffic happens. Every piece of loop state lives in the frame because the thunk
//!   is free to clobber all caller-saved registers.

use super::float_sort::asm::{Asm, Cond};
use super::bridge_memory::{CHARGE_SYMBOL, RELEASE_SYMBOL};
use crate::codegen_support::platform::Arch;
use crate::codegen_support::try_handlers::{
    TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET, TRY_HANDLER_SLOT_SIZE,
};
use crate::codegen_support::{abi, emit::Emitter};

/// Frame size: the sorter's private slots below the try handler it installs around the passes.
const FRAME: usize = TRY_HANDLER_SLOT_SIZE + 192;
/// Frame offset of the try handler.
const HANDLER: usize = FRAME - 16;
/// Frame offset of the exception that was active when the sort began.
const PREVIOUS: usize = 152;
/// Frame offset of the exception a comparator threw.
const PENDING: usize = 160;

const BASE: usize = 8;
const NBYTES: usize = 16;
const ESIZE: usize = 24;
const THUNK: usize = 32;
const USERFN: usize = 40;
const ENV: usize = 48;
const ALLOC: usize = 56;
const TMP1: usize = 64;
const TMP2: usize = 72;
const SRC: usize = 80;
const DST: usize = 88;
const WIDTH: usize = 96;
const LO: usize = 104;
const MID: usize = 112;
const HI: usize = 120;
const LEFT: usize = 128;
const RIGHT: usize = 136;
const OUT: usize = 144;

/// Emits `__rt_merge_sort` for the active target.
pub fn emit_merge_sort(emitter: &mut Emitter) {
    let mut a = Asm { emitter };
    a.emitter.blank();
    a.emitter.label_global("__rt_merge_sort");
    abi::emit_frame_prologue(a.emitter, FRAME);
    // -- keep every argument in the frame: the thunk clobbers the caller-saved registers --
    a.save(BASE, 0);
    a.save(NBYTES, 1);
    a.save(ESIZE, 2);
    a.save(THUNK, 3);
    a.save(USERFN, 4);
    a.save(ENV, 5);
    a.cmp(1, 2, Cond::Le, "__rt_merge_sort_done");
    // -- charge the two scratch buffers against memory_limit before allocating them --
    a.load(0, NBYTES);
    a.shift(0, 1, true);
    a.emitter.bl_c(CHARGE_SYMBOL);                                              // over the limit this dies with PHP's "Allowed memory size" fatal
    a.cmp_result(Cond::Ne, "__rt_merge_sort_charged");
    a.jump("__rt_heap_allocation_failed");
    a.label("__rt_merge_sort_charged");
    // -- two scratch buffers of the payload size, so the array itself stays untouched --
    a.load(0, NBYTES);
    a.shift(0, 1, true);
    a.emitter.bl_c("malloc");                                                   // allocate both ping-pong scratch buffers outside the PHP heap
    a.save_result(ALLOC);
    a.cmp_result(Cond::Ne, "__rt_merge_sort_allocated");
    a.jump("__rt_heap_allocation_failed");
    a.label("__rt_merge_sort_allocated");
    emit_boundary_enter(&mut a);
    a.load(0, ALLOC);
    a.save(TMP1, 0);
    a.load(1, NBYTES);
    a.combine(0, 1, false);
    a.save(TMP2, 0);
    a.load(0, BASE);
    a.save(SRC, 0);
    a.load(0, TMP1);
    a.save(DST, 0);
    a.load(0, ESIZE);
    a.save(WIDTH, 0);
    emit_passes(&mut a);
    emit_copy_back(&mut a);
    // -- normal exit: leave the boundary, free the scratch and give its charge back --
    a.load(0, PREVIOUS);
    abi::emit_store_reg_to_symbol(a.emitter, a.reg(0), "_exc_value", 0);
    restore_boundary(&mut a);
    emit_release_scratch(&mut a);
    a.label("__rt_merge_sort_done");
    abi::emit_frame_restore(a.emitter, FRAME);
    abi::emit_return(a.emitter);

    // -- a comparator threw: release the scratch, chain the exception and rethrow it --
    a.label("__rt_merge_sort_caught");
    let result = abi::int_result_reg(a.emitter);
    abi::emit_load_symbol_to_reg(a.emitter, result, "_exc_value", 0);
    abi::store_at_offset(a.emitter, result, PENDING);
    abi::emit_store_zero_to_symbol(a.emitter, "_exc_value", 0);
    emit_release_scratch(&mut a);
    let result = abi::int_result_reg(a.emitter);
    let older = match a.emitter.target.arch {
        Arch::X86_64 => "rdi",
        Arch::AArch64 => "x1",
    };
    abi::load_at_offset(a.emitter, result, PENDING);
    abi::load_at_offset(a.emitter, older, PREVIOUS);
    abi::emit_call_label(a.emitter, "__rt_exception_chain");
    abi::load_at_offset(a.emitter, result, PENDING);
    abi::emit_store_reg_to_symbol(a.emitter, result, "_exc_value", 0);
    restore_boundary(&mut a);
    abi::emit_frame_restore(a.emitter, FRAME);
    abi::emit_jump(a.emitter, "__rt_throw_current");
}

/// Frees the scratch buffers and releases their memory-limit charge (`2 * nbytes`).
fn emit_release_scratch(a: &mut Asm<'_>) {
    a.load(0, ALLOC);
    a.emitter.bl_c("free");                                                     // release the scratch buffers
    a.load(0, NBYTES);
    a.shift(0, 1, true);
    a.emitter.bl_c(RELEASE_SYMBOL);                                             // give the charged bytes back to the PHP heap budget
}

/// Installs the exception boundary around the passes: a throwing comparator resumes at
/// `__rt_merge_sort_caught` with a nonzero setjmp result. Mirrors the hash user sorts' entry.
fn emit_boundary_enter(a: &mut Asm<'_>) {
    let result = abi::int_result_reg(a.emitter);
    let table = a.reg(0);
    abi::emit_load_int_immediate(a.emitter, result, 0);
    abi::store_at_offset(a.emitter, result, PENDING);
    for (symbol, offset) in [
        ("_exc_value", PREVIOUS),
        ("_exc_handler_top", HANDLER),
        ("_exc_call_frame_top", HANDLER - 8),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::emit_load_symbol_to_reg(a.emitter, result, symbol, 0);
        abi::store_at_offset(a.emitter, result, offset);
    }
    abi::emit_store_zero_to_symbol(a.emitter, "_exc_value", 0);
    abi::emit_frame_slot_address(a.emitter, result, HANDLER);
    abi::emit_store_reg_to_symbol(a.emitter, result, "_exc_handler_top", 0);
    abi::emit_frame_slot_address(a.emitter, table, HANDLER - TRY_HANDLER_JMP_BUF_OFFSET);
    a.emitter.save_exception_handler();                                         // a throwing comparator resumes here with a nonzero result
    abi::emit_branch_if_int_result_nonzero(a.emitter, "__rt_merge_sort_caught");
}

/// Restores the enclosing try handler and warning-suppression depth saved on entry.
fn restore_boundary(a: &mut Asm<'_>) {
    let result = abi::int_result_reg(a.emitter);
    for (symbol, offset) in [
        ("_exc_handler_top", HANDLER),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::load_at_offset(a.emitter, result, offset);
        abi::emit_store_reg_to_symbol(a.emitter, result, symbol, 0);
    }
}

/// Emits the pass loop: every pass merges adjacent runs of `width` bytes from `src` into `dst`.
fn emit_passes(a: &mut Asm<'_>) {
    a.label("__rt_merge_sort_pass");
    a.load(0, WIDTH);
    a.load(1, NBYTES);
    a.cmp(0, 1, Cond::Ge, "__rt_merge_sort_copy_back");
    a.imm(0, 0);
    a.save(LO, 0);

    // -- one pair of runs: [lo, mid) and [mid, hi), both clipped to the payload --
    a.label("__rt_merge_sort_chunk");
    a.load(0, LO);
    a.load(1, NBYTES);
    a.cmp(0, 1, Cond::Ge, "__rt_merge_sort_pass_end");
    a.load(2, WIDTH);
    a.combine(2, 0, false);
    a.cmp(2, 1, Cond::Le, "__rt_merge_sort_mid_ok");
    a.load(2, NBYTES);
    a.label("__rt_merge_sort_mid_ok");
    a.save(MID, 2);
    a.load(3, WIDTH);
    a.combine(3, 2, false);
    a.cmp(3, 1, Cond::Le, "__rt_merge_sort_hi_ok");
    a.load(3, NBYTES);
    a.label("__rt_merge_sort_hi_ok");
    a.save(HI, 3);
    a.save(LEFT, 0);
    a.save(RIGHT, 2);
    a.save(OUT, 0);

    // -- runs that already follow each other in order are copied across without merging --
    a.load(0, MID);
    a.load(1, HI);
    a.cmp(0, 1, Cond::Ge, "__rt_merge_sort_merge");
    a.load(2, ESIZE);
    a.combine(0, 2, true);
    a.load(1, SRC);
    a.combine(0, 1, false);
    a.load(2, MID);
    a.combine(1, 2, false);
    a.load(2, USERFN);
    a.load(3, ENV);
    a.load(4, THUNK);
    let thunk = a.reg(4);
    abi::emit_call_reg(a.emitter, thunk);
    a.cmp_result(Cond::Gt, "__rt_merge_sort_merge");
    a.load(0, LO);
    a.save(OUT, 0);
    a.label("__rt_merge_sort_bulk");
    a.load(0, OUT);
    a.load(1, HI);
    a.cmp(0, 1, Cond::Ge, "__rt_merge_sort_chunk_next");
    a.load(2, SRC);
    a.combine(2, 0, false);
    a.read(3, 2, 0);
    a.load(2, DST);
    a.combine(2, 0, false);
    a.write(3, 2, 0);
    a.offset(0, 8);
    a.save(OUT, 0);
    a.jump("__rt_merge_sort_bulk");

    // -- merge loop: compare the two run heads, taking the right one only when strictly smaller --
    a.label("__rt_merge_sort_merge");
    a.load(0, LEFT);
    a.load(1, MID);
    a.cmp(0, 1, Cond::Ge, "__rt_merge_sort_left_done");
    a.load(1, RIGHT);
    a.load(2, HI);
    a.cmp(1, 2, Cond::Ge, "__rt_merge_sort_take_left");
    a.load(2, SRC);
    a.combine(0, 2, false);
    a.combine(1, 2, false);
    a.load(2, USERFN);
    a.load(3, ENV);
    a.load(4, THUNK);
    let thunk = a.reg(4);
    abi::emit_call_reg(a.emitter, thunk);
    a.cmp_result(Cond::Gt, "__rt_merge_sort_take_right");
    a.label("__rt_merge_sort_take_left");
    copy_slot(a, LEFT, "__rt_merge_sort_left_copy");
    a.jump("__rt_merge_sort_merge");
    a.label("__rt_merge_sort_take_right");
    copy_slot(a, RIGHT, "__rt_merge_sort_right_copy");
    a.jump("__rt_merge_sort_merge");

    // -- the left run is exhausted: drain the right one, or finish this pair of runs --
    a.label("__rt_merge_sort_left_done");
    a.load(1, RIGHT);
    a.load(2, HI);
    a.cmp(1, 2, Cond::Lt, "__rt_merge_sort_take_right");
    a.label("__rt_merge_sort_chunk_next");
    a.load(0, HI);
    a.save(LO, 0);
    a.jump("__rt_merge_sort_chunk");

    // -- the pass is complete: the freshly written buffer becomes the source of the next one --
    a.label("__rt_merge_sort_pass_end");
    a.load(0, DST);
    a.save(SRC, 0);
    a.load(1, TMP1);
    a.cmp(0, 1, Cond::Eq, "__rt_merge_sort_dst_tmp2");
    a.save(DST, 1);
    a.jump("__rt_merge_sort_widen");
    a.label("__rt_merge_sort_dst_tmp2");
    a.load(1, TMP2);
    a.save(DST, 1);
    a.label("__rt_merge_sort_widen");
    a.load(0, WIDTH);
    a.shift(0, 1, true);
    a.save(WIDTH, 0);
    a.jump("__rt_merge_sort_pass");
}

/// Copies one slot from `src + cursor` to `dst + out`, then advances both byte cursors.
///
/// `cursor` is the frame slot of the run cursor (`LEFT` or `RIGHT`); `skip` names the label
/// jumped to when the slot is 8 bytes wide so the second word is not copied.
fn copy_slot(a: &mut Asm<'_>, cursor: usize, skip: &str) {
    a.load(0, DST);
    a.load(1, OUT);
    a.combine(0, 1, false);
    a.load(1, SRC);
    a.load(2, cursor);
    a.combine(1, 2, false);
    a.read(3, 1, 0);
    a.write(3, 0, 0);
    a.load(3, ESIZE);
    a.cmp_imm(3, 16, Cond::Ne, skip);
    a.read(3, 1, 8);
    a.write(3, 0, 8);
    a.label(skip);
    a.load(3, ESIZE);
    a.load(1, cursor);
    a.combine(1, 3, false);
    a.save(cursor, 1);
    a.load(1, OUT);
    a.combine(1, 3, false);
    a.save(OUT, 1);
}

/// Emits the final non-calling loop that moves the sorted scratch buffer back into the array.
fn emit_copy_back(a: &mut Asm<'_>) {
    a.label("__rt_merge_sort_copy_back");
    a.imm(0, 0);
    a.save(OUT, 0);
    a.label("__rt_merge_sort_copy_loop");
    a.load(0, OUT);
    a.load(1, NBYTES);
    a.cmp(0, 1, Cond::Ge, "__rt_merge_sort_copy_end");
    a.load(2, SRC);
    a.combine(2, 0, false);
    a.read(3, 2, 0);
    a.load(2, BASE);
    a.combine(2, 0, false);
    a.write(3, 2, 0);
    a.offset(0, 8);
    a.save(OUT, 0);
    a.jump("__rt_merge_sort_copy_loop");
    a.label("__rt_merge_sort_copy_end");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// On every target the scratch is charged before `malloc`, and both the normal exit and the
    /// exception exit free it and release the charge before returning or rethrowing.
    #[test]
    fn merge_sort_charges_the_scratch_and_releases_it_on_every_exit() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_merge_sort(&mut emitter);
            let asm = emitter.output();
            let lines: Vec<&str> = asm.lines().map(str::trim).collect();
            let pos = |needle: &str, from: usize| {
                from + lines[from..].iter().position(|l| l.ends_with(needle)).unwrap_or_else(|| panic!("{name}: missing {needle}"))
            };
            let charge = target.extern_symbol(CHARGE_SYMBOL);
            let release = target.extern_symbol(RELEASE_SYMBOL);
            let c = pos(&format!(" {charge}"), 0);
            let m = pos(&format!(" {}", target.extern_symbol("malloc")), 0);
            assert!(c < m, "{name}: charge before malloc");
            let caught = pos("__rt_merge_sort_caught:", 0);
            let normal_release = pos(&format!(" {release}"), m);
            assert!(normal_release < caught, "{name}: the normal exit releases the charge");
            let caught_release = pos(&format!(" {release}"), caught);
            let chain = pos(" __rt_exception_chain", caught);
            let rethrow = pos(" __rt_throw_current", caught);
            assert!(caught_release < chain && chain < rethrow, "{name}: release before chaining and rethrowing");
        }
    }

    /// The sorter and every entry stub assemble for each supported target, allocate and release
    /// their scratch space, never call themselves (the runtime stack is bounded), and every
    /// entry stub tail-calls it with a comparison thunk of the matching slot width.
    #[test]
    fn merge_sort_and_its_entry_stubs_emit_on_every_supported_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_merge_sort(&mut emitter);
            let sorter = emitter.output();
            assert!(sorter.contains("__rt_merge_sort:"), "{name}");
            assert!(sorter.contains(&target.extern_symbol("malloc")), "{name}");
            assert!(sorter.contains(&target.extern_symbol("free")), "{name}");
            assert!(sorter.contains("__rt_heap_allocation_failed"), "{name}");
            let recursive: Vec<&str> = sorter
                .lines()
                .map(str::trim)
                .filter(|line| (line.starts_with("bl ") || line.starts_with("call ")) && line.ends_with(" __rt_merge_sort"))
                .collect();
            assert!(recursive.is_empty(), "{name}: the sorter must not recurse: {recursive:?}");

            let mut emitter = Emitter::new(target);
            crate::codegen_support::runtime::arrays::emit_sort_int(&mut emitter, false);
            crate::codegen_support::runtime::arrays::emit_sort_int(&mut emitter, true);
            crate::codegen_support::runtime::arrays::emit_sort_str(&mut emitter, false);
            crate::codegen_support::runtime::arrays::emit_sort_str(&mut emitter, true);
            crate::codegen_support::runtime::arrays::emit_usort(&mut emitter);
            crate::codegen_support::runtime::arrays::emit_usort_str(&mut emitter);
            let stubs = emitter.output();
            for label in ["__rt_sort_int:", "__rt_rsort_int:", "__rt_sort_str:", "__rt_rsort_str:",
                          "__rt_usort:", "__rt_usort_str:", "__rt_msort_cmp_int_asc:", "__rt_msort_cmp_int_desc:",
                          "__rt_msort_cmp_str_asc:", "__rt_msort_cmp_str_desc:", "__rt_msort_cmp_user:",
                          "__rt_msort_cmp_user_str:"] {
                assert!(stubs.contains(label), "{name}: {label}");
            }
            let tail_calls = stubs
                .lines()
                .filter(|line| matches!(line.trim(), "b __rt_merge_sort" | "jmp __rt_merge_sort"))
                .count();
            assert_eq!(tail_calls, 6, "{name}: one tail-call per entry stub");
        }
    }
}
