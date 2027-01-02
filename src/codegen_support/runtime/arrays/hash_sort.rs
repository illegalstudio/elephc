//! Purpose:
//! Coordinates target-specific hash-table link sort emitters used by PHP's stable
//! key- and value-preserving array sorts.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Sorting relinks the insertion-order chain without moving hash buckets or payloads.
//! - Both targets use the same stable bottom-up merge-sort contract and `O(n log n)`
//!   comparison bound.
//! - A user comparator can throw mid-pass, and so can a value comparison (`__toString()`, a
//!   too deeply nested container). Both kinds of entry allocate the order buffer each pass is
//!   staged in, install an exception boundary around the engine, and free the buffer on both
//!   the normal and the exceptional exit before rethrowing.
//! - `uksort()` over `mixed` keys boxes both keys per comparison. The boxes are recorded in two
//!   slots of the entry's own frame so the exception boundary can release them when the
//!   comparator throws. AArch64 reaches the slots through the callee-saved `x21`. On x86_64,
//!   compiled frames restore `rbx` and `r12`, but compiled code and runtime helpers can clobber
//!   `r13`-`r15`, so the entry passes the slot address to the engine as a fourth argument, and
//!   the engine and the comparison keep it in their own frames. The user-sort entries' reliance
//!   on `r13` for the capture environment is a known pre-existing issue shared with `uasort()`
//!   and `usort()`, to be fixed separately.
//!   Being frame-local, the slots follow their sort across nested sorts and fiber switches.

mod aarch64;
mod user_compare;
mod x86_64;
mod zend_schedule;

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::sentinels::NULL_SENTINEL;
use crate::codegen_support::try_handlers::{
    TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET, TRY_HANDLER_SLOT_SIZE,
};

/// Mode word selecting an ascending key sort (`ksort`).
pub(super) const MODE_KEY_ASCENDING: i64 = 0;

/// Mode word selecting a descending key sort (`krsort`).
pub(super) const MODE_KEY_DESCENDING: i64 = 1;

/// Mode word selecting an ascending value sort (`asort`).
pub(super) const MODE_VALUE_ASCENDING: i64 = 2;

/// Mode word selecting a descending value sort (`arsort`).
pub(super) const MODE_VALUE_DESCENDING: i64 = 3;

/// Bit position at which a resolved key-comparator selector rides in the mode word.
///
/// Bits 0 and 1 already carry the direction and the key/value choice, so the selector starts
/// clear of both. It is a resolved selector rather than PHP's raw `$flags`: the entry stub
/// collapses every accepted spelling (including combinations PHP ignores, such as `999`) into
/// one small number, so the comparison step never has to reason about the raw word again.
pub(super) const KEY_COMPARATOR_SHIFT: i64 = 8;

/// Selector for PHP's default `SORT_REGULAR` key ordering.
pub(super) const KEY_COMPARATOR_REGULAR: i64 = 0;

/// Selector for `SORT_NUMERIC` key ordering.
pub(super) const KEY_COMPARATOR_NUMERIC: i64 = 1;

/// Selector for `SORT_STRING` key ordering.
pub(super) const KEY_COMPARATOR_STRING: i64 = 2;

/// Selector for `SORT_STRING | SORT_FLAG_CASE` key ordering.
pub(super) const KEY_COMPARATOR_STRING_CI: i64 = 3;

/// Selector for `SORT_LOCALE_STRING` key ordering.
pub(super) const KEY_COMPARATOR_LOCALE: i64 = 4;

/// Selector for `SORT_NATURAL` key ordering.
pub(super) const KEY_COMPARATOR_NATURAL: i64 = 5;

/// Selector for `SORT_NATURAL | SORT_FLAG_CASE` key ordering.
pub(super) const KEY_COMPARATOR_NATURAL_CI: i64 = 6;

/// Mode bit selecting a user comparator. Bit 0 stays clear so the engine does not
/// reverse the callback's own order. Bit 1 selects values (`uasort`) rather than keys (`uksort`).
pub(super) const MODE_USER_KEY: i64 = 4;

/// Mode word for `uasort()`: user comparator over entry values, ascending as the callback reports.
pub(super) const MODE_USER_VALUE: i64 = 6;

/// Mode bit asking a user key comparator for boxed keys instead of raw key words.
///
/// A hash whose keys are statically `mixed` holds integer and string keys side by side, so its
/// comparator takes `mixed` parameters. Each comparison boxes both keys with
/// `__rt_mixed_from_value` (an integer key as an int, a string key as a copied string), passes
/// the boxes borrowed, and releases them once the comparator returns.
pub(super) const MODE_USER_BOXED_KEYS: i64 = 16;

/// Mode word for `uksort()` over a hash with `mixed` keys.
pub(super) const MODE_USER_KEY_BOXED: i64 = MODE_USER_KEY | MODE_USER_BOXED_KEYS;

/// Mode word for `asort($a, $flags)`: boxed values handed to a compiled PHP comparator.
pub(super) const MODE_FLAGGED_VALUE: i64 = MODE_USER_VALUE | MODE_USER_BOXED_KEYS | MODE_FLAGS_ARGUMENT;

/// Mode bit of a flagged value sort, whose third comparator argument is PHP's `$flags` word.
///
/// The x86_64 entry keeps that word in its own frame, because compiled comparator code can
/// clobber the register a capture environment travels in.
pub(super) const MODE_FLAGS_ARGUMENT: i64 = 64;

/// The case-folded selectors sit directly above their base. That is what lets the key-sort
/// entry stub add `SORT_FLAG_CASE` into the selector instead of branching on it.
const _: () = assert!(KEY_COMPARATOR_STRING_CI == KEY_COMPARATOR_STRING + 1);
const _: () = assert!(KEY_COMPARATOR_NATURAL_CI == KEY_COMPARATOR_NATURAL + 1);

/// Emits every hash link-order sort helper for the active target.
pub fn emit_hash_sort(emitter: &mut Emitter) {
    super::hash_key_compare::emit_hash_key_compare(emitter);
    super::key_compare_flags::emit_key_compare_flags(emitter);
    match emitter.target.arch {
        Arch::X86_64 => x86_64::emit(emitter),
        Arch::AArch64 => aarch64::emit(emitter),
    }
    zend_schedule::emit(emitter);
    user_compare::emit(emitter);
    emit_guarded_entry(emitter);
}

/// Emits `__rt_hash_sort_compare_guarded`, the engine's entry into the entry comparison.
///
/// A value comparison can run PHP, so it goes through `__rt_sort_guarded_compare` and the sort
/// finishes after a throw. Key and user comparisons go straight to the comparison itself.
fn emit_guarded_entry(emitter: &mut Emitter) {
    let mode = abi::int_arg_reg_name(emitter.target, 2);
    emitter.blank();
    emitter.label_global("__rt_hash_sort_compare_guarded");
    // -- pick the comparisons that can run PHP on values --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("tbnz {mode}, #6, 1f"));               // a $flags comparator converts values
            emitter.instruction(&format!("tbnz {mode}, #2, 2f"));               // a user comparator keeps its own rules
            emitter.instruction(&format!("tbnz {mode}, #1, 1f"));               // a value sort compares PHP values
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {mode}, 64"));                   // a $flags comparator converts values
            emitter.instruction("jnz 1f");                                      // so it needs the boundary
            emitter.instruction(&format!("test {mode}, 4"));                    // a user comparator keeps its own rules
            emitter.instruction("jnz 2f");                                      // compare without a boundary
            emitter.instruction(&format!("test {mode}, 2"));                    // a value sort compares PHP values
            emitter.instruction("jnz 1f");                                      // so it needs the boundary
        }
    }
    emitter.label("2");
    abi::emit_jump(emitter, "__rt_hash_sort_compare_entries");
    emitter.label("1");
    abi::emit_symbol_address(
        emitter,
        abi::int_arg_reg_name(emitter.target, 4),
        "__rt_hash_sort_compare_entries",
    );
    abi::emit_jump(emitter, "__rt_sort_guarded_compare");
}

/// Mode bit making a native value sort stage each pass in an order buffer, as user sorts do,
/// so a comparison that throws leaves a complete chain behind.
pub(super) const MODE_STAGED: i64 = 32;

/// Returns the value-sort entry points, whose mode word is fully known at emit time.
pub(super) fn value_entry_points() -> [(&'static str, i64, &'static str); 2] {
    [
        ("__rt_hash_asort", MODE_VALUE_ASCENDING, "sort a hash by value ascending"),
        ("__rt_hash_arsort", MODE_VALUE_DESCENDING, "sort a hash by value descending"),
    ]
}

/// Returns the flagged value-sort entry points, which take a comparator and PHP's `$flags`.
pub(super) fn flagged_entry_points() -> [(&'static str, i64, &'static str); 2] {
    [
        ("__rt_hash_asort_flagged", MODE_FLAGGED_VALUE, "sort a hash by value under $flags"),
        ("__rt_hash_arsort_flagged", MODE_FLAGGED_VALUE | 1, "reverse sort a hash by value under $flags"),
    ]
}

/// Returns the key-sort entry points, which fold a runtime PHP `$flags` word into their mode.
pub(super) fn key_entry_points() -> [(&'static str, i64, &'static str); 2] {
    [
        ("__rt_hash_ksort", MODE_KEY_ASCENDING, "sort a hash by key ascending"),
        ("__rt_hash_krsort", MODE_KEY_DESCENDING, "sort a hash by key descending"),
    ]
}

/// Frame of a staged sort entry: the try handler plus nine bookkeeping words.
const USER_FRAME: usize = TRY_HANDLER_SLOT_SIZE + 96;
/// Frame offset of the try handler the entry installs around the engine.
const USER_HANDLER: usize = USER_FRAME - 16;
/// Frame offset of the hash table being sorted.
const USER_TABLE: usize = 8;
/// Frame offset of the order buffer the engine stages each pass in.
const USER_BUFFER: usize = 16;
/// Frame offset of the exception that was active when the sort began.
const USER_PREVIOUS: usize = 24;
/// Frame offset of the exception a comparator threw.
const USER_PENDING: usize = 32;
/// Frame offset of the caller's value of the comparator register.
const USER_SAVED_CALLBACK: usize = 40;
/// Frame offset of the caller's value of the capture-environment register.
const USER_SAVED_ENVIRONMENT: usize = 48;
/// Frame offsets of a boxed-key sort's two in-flight key boxes, left then right. The left slot
/// is the lower address: the box register holds its address and the right box sits 8 bytes above.
const USER_BOXES: [usize; 2] = [64, 56];
/// Frame offset of the caller's value of the box register.
const USER_SAVED_BOX_REG: usize = 72;
/// Frame offset of a flagged sort's `$flags` word, two words below the box slots' address.
const USER_FLAGS: usize = 80;

/// Emits a staged sort entry that runs the shared engine under an exception boundary.
///
/// Native value sorts use it too and ignore the comparator arguments.
///
/// Input: first argument the hash, second the comparator, third the optional capture
/// environment. The comparator and environment live in callee-saved registers (`r12`/`r13`,
/// `x19`/`x20`) across every comparison and are restored before returning. A boxed-key entry
/// also points `x21` at its in-flight box slots on AArch64, and passes their address as the
/// engine's fourth argument on x86_64. The entry allocates
/// one order word per live entry and passes it to the engine in the third argument. If the
/// comparator throws, the boundary frees that buffer, chains any exception that was already
/// active, and rethrows; the table keeps the links of its last completed pass.
pub(super) fn emit_user_sort_entry(emitter: &mut Emitter, label: &str, mode: i64, description: &str) {
    let result = abi::int_result_reg(emitter);
    let table = abi::int_arg_reg_name(emitter.target, 0);
    let mode_reg = abi::int_arg_reg_name(emitter.target, 1);
    let buffer = abi::int_arg_reg_name(emitter.target, 2);
    let (callback_reg, environment_reg, older) = match emitter.target.arch {
        Arch::X86_64 => ("r12", "r13", "rdi"),
        Arch::AArch64 => ("x19", "x20", "x1"),
    };
    let box_reg = boxed_keys_reg(emitter);
    let boxes_arg = abi::int_arg_reg_name(emitter.target, 3);
    let caught = format!("{label}_caught");
    emitter.blank();
    emitter.comment(&format!("--- runtime: {label} ({description}) ---"));
    emitter.label_global(label);
    // A null or sentinel-null table has no header to size the buffer from and nothing to sort.
    match emitter.target.arch {
        Arch::X86_64 => {
            emitter.instruction("test rdi, rdi");                               // null tables have no links to reorder
            emitter.instruction(&format!("jz {label}_empty"));                  // return before reading a missing header
            abi::emit_load_int_immediate(emitter, "r10", NULL_SENTINEL);
            emitter.instruction("cmp rdi, r10");                                // test the in-band null-container sentinel
            emitter.instruction(&format!("je {label}_empty"));                  // sentinel-null tables have no header either
        }
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz x0, {label}_empty"));             // null tables have no links to reorder
            abi::emit_load_int_immediate(emitter, "x9", NULL_SENTINEL);
            emitter.instruction("cmp x0, x9");                                  // test the in-band null-container sentinel
            emitter.instruction(&format!("b.eq {label}_empty"));                // sentinel-null tables have no header either
        }
    }
    abi::emit_frame_prologue(emitter, USER_FRAME);
    abi::store_at_offset(emitter, callback_reg, USER_SAVED_CALLBACK);
    abi::store_at_offset(emitter, environment_reg, USER_SAVED_ENVIRONMENT);
    abi::store_at_offset(emitter, table, USER_TABLE);
    if mode & MODE_FLAGS_ARGUMENT != 0 {
        let flags = abi::int_arg_reg_name(emitter.target, 2);
        abi::store_at_offset(emitter, flags, USER_FLAGS);
    }
    let boxed = mode & MODE_USER_BOXED_KEYS != 0;
    if boxed {
        // The comparison records its in-flight key boxes in this frame, through the box register.
        if let Some(box_reg) = box_reg {
            abi::store_at_offset(emitter, box_reg, USER_SAVED_BOX_REG);
            abi::emit_frame_slot_address(emitter, box_reg, USER_BOXES[0]);
        }
        abi::emit_load_int_immediate(emitter, result, 0);
        for slot in USER_BOXES {
            abi::store_at_offset(emitter, result, slot);
        }
        abi::load_at_offset(emitter, table, USER_TABLE);
    }
    match emitter.target.arch {
        Arch::X86_64 => {
            // -- size the order buffer from the live entry count --
            emitter.instruction("mov r12, rsi");                                // r12 = user comparator, live across every comparison
            emitter.instruction("mov r13, rdx");                                // r13 = optional capture environment, or zero
            emitter.instruction("mov rdi, QWORD PTR [rdi]");                    // one order word per live entry
            emitter.instruction("add rdi, 3");                                  // plus the array-shaped header a Zend-schedule sort fills
            emitter.instruction("shl rdi, 3");                                  // convert the word count to bytes
        }
        Arch::AArch64 => {
            emitter.instruction("mov x19, x1");                                 // x19 = user comparator, live across every comparison
            emitter.instruction("mov x20, x2");                                 // x20 = optional capture environment, or zero
            emitter.instruction("ldr x0, [x0]");                                // one order word per live entry
            emitter.instruction("add x0, x0, #3");                              // plus the array-shaped header a Zend-schedule sort fills
            emitter.instruction("lsl x0, x0, #3");                              // convert the word count to bytes
        }
    }
    emitter.bl_c("malloc");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_heap_allocation_failed");
    abi::store_at_offset(emitter, result, USER_BUFFER);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::store_at_offset(emitter, result, USER_PENDING);
    for (symbol, offset) in [
        ("_exc_value", USER_PREVIOUS),
        ("_exc_handler_top", USER_HANDLER),
        ("_exc_call_frame_top", USER_HANDLER - 8),
        ("_rt_diag_suppression", USER_HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::store_at_offset(emitter, result, offset);
    }
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::emit_frame_slot_address(emitter, result, USER_HANDLER);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_handler_top", 0);
    abi::emit_frame_slot_address(emitter, table, USER_HANDLER - TRY_HANDLER_JMP_BUF_OFFSET);
    emitter.save_exception_handler();                                           // a throwing comparator resumes here with a nonzero result
    abi::emit_branch_if_int_result_nonzero(emitter, &caught);
    abi::load_at_offset(emitter, table, USER_TABLE);
    abi::emit_load_int_immediate(emitter, mode_reg, mode);
    abi::load_at_offset(emitter, buffer, USER_BUFFER);
    if boxed && box_reg.is_none() {
        // No register survives the comparator here: hand the engine the box slots' address.
        abi::emit_frame_slot_address(emitter, boxes_arg, USER_BOXES[0]);
    }
    abi::emit_call_label(emitter, "__rt_hash_sort_links");
    abi::load_at_offset(emitter, result, USER_PREVIOUS);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    restore_user_boundary(emitter);
    if let (true, Some(box_reg)) = (boxed, box_reg) {
        abi::load_at_offset(emitter, box_reg, USER_SAVED_BOX_REG);
    }
    abi::load_at_offset(emitter, table, USER_BUFFER);
    emitter.bl_c("free");
    abi::load_at_offset(emitter, callback_reg, USER_SAVED_CALLBACK);
    abi::load_at_offset(emitter, environment_reg, USER_SAVED_ENVIRONMENT);
    abi::emit_frame_restore(emitter, USER_FRAME);
    emitter.label(&format!("{label}_empty"));
    abi::emit_return(emitter);

    emitter.label(&caught);
    abi::emit_load_symbol_to_reg(emitter, result, "_exc_value", 0);
    abi::store_at_offset(emitter, result, USER_PENDING);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    if boxed {
        // The comparator threw while both key boxes were live: release them here.
        for slot in USER_BOXES {
            abi::load_at_offset(emitter, result, slot);
            abi::emit_call_label(emitter, "__rt_decref_mixed");
        }
        if let Some(box_reg) = box_reg {
            abi::load_at_offset(emitter, box_reg, USER_SAVED_BOX_REG);
        }
    }
    abi::load_at_offset(emitter, table, USER_BUFFER);
    emitter.bl_c("free");
    abi::load_at_offset(emitter, result, USER_PENDING);
    abi::load_at_offset(emitter, older, USER_PREVIOUS);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    abi::load_at_offset(emitter, result, USER_PENDING);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    restore_user_boundary(emitter);
    abi::load_at_offset(emitter, callback_reg, USER_SAVED_CALLBACK);
    abi::load_at_offset(emitter, environment_reg, USER_SAVED_ENVIRONMENT);
    abi::emit_frame_restore(emitter, USER_FRAME);
    abi::emit_jump(emitter, "__rt_throw_current");
}

/// Returns the callee-saved register through which a boxed-key comparison reaches its entry's
/// in-flight box slots, if the target has one that survives compiled PHP code.
///
/// AArch64 uses `x21`: callee-saved, so it survives the comparator, and saved per context by
/// fiber switches. On x86_64, compiled frames restore only `rbx` and `r12` (the comparator), and
/// compiled code and runtime helpers can clobber `r13`-`r15`, so there the slot address travels
/// as the engine's fourth argument instead.
fn boxed_keys_reg(emitter: &Emitter) -> Option<&'static str> {
    match emitter.target.arch {
        Arch::X86_64 => None,
        Arch::AArch64 => Some("x21"),
    }
}

/// Restores the enclosing try handler and warning-suppression depth saved by a user-sort entry.
fn restore_user_boundary(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    for (symbol, offset) in [
        ("_exc_handler_top", USER_HANDLER),
        ("_rt_diag_suppression", USER_HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::load_at_offset(emitter, result, offset);
        abi::emit_store_reg_to_symbol(emitter, result, symbol, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Returns the trimmed lines from `start` up to the next runtime banner.
    fn section<'a>(asm: &'a str, start: &str) -> Vec<&'a str> {
        let begin = asm.find(start).unwrap_or_else(|| panic!("missing {start}"));
        let rest = &asm[begin + start.len()..];
        let end = rest.find("--- runtime:").unwrap_or(rest.len());
        rest[..end].lines().map(str::trim).collect()
    }

    /// Returns the index of the first line equal to `instruction`, failing with `what` otherwise.
    fn line_of(lines: &[&str], instruction: &str, what: &str) -> usize {
        lines
            .iter()
            .position(|line| *line == instruction)
            .unwrap_or_else(|| panic!("{what}: missing `{instruction}`"))
    }

    /// Every target's user sort owns its order buffer: it frees it after a normal sort, and
    /// before it chains and rethrows an exception a comparator threw. The shared engine neither
    /// allocates nor frees, so a longjmp out of a comparator cannot skip the release.
    #[test]
    fn user_sorts_free_the_order_buffer_before_rethrowing_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_hash_sort(&mut emitter);
            let asm = emitter.output();
            let (call, jump) = match target.arch {
                Arch::AArch64 => ("bl", "b"),
                Arch::X86_64 => ("call", "jmp"),
            };
            let call_free = format!("{call} {}", target.extern_symbol("free"));
            let call_malloc = format!("{call} {}", target.extern_symbol("malloc"));
            let engine = section(&asm, "__rt_hash_sort_links:\n");
            assert!(!engine.contains(&call_free.as_str()), "{name}: the engine must not free");
            assert!(!engine.contains(&call_malloc.as_str()), "{name}: the engine must not allocate");
            for label in [
                "__rt_hash_asort",
                "__rt_hash_arsort",
                "__rt_hash_asort_flagged",
                "__rt_hash_arsort_flagged",
                "__rt_hash_uasort",
                "__rt_hash_uksort",
                "__rt_hash_uksort_boxed",
            ] {
                let what = format!("{name} {label}");
                let entry = section(&asm, &format!("{label}:\n"));
                let caught_label = format!("{label}_caught:");
                let caught = line_of(&entry, &caught_label, &what);
                let malloc = line_of(&entry, &call_malloc, &what);
                let boundary = entry
                    .iter()
                    .position(|line| line.contains(&target.extern_symbol("_setjmp")))
                    .unwrap_or_else(|| panic!("{what}: missing setjmp"));
                let sort = line_of(&entry, &format!("{call} __rt_hash_sort_links"), &what);
                let normal_free = line_of(&entry, &call_free, &what);
                assert!(malloc < boundary && boundary < sort && sort < normal_free, "{what}");
                assert!(normal_free < caught, "{what}: the normal exit frees the buffer");
                let unwind = &entry[caught..];
                let free = line_of(unwind, &call_free, &what);
                let chain = line_of(unwind, &format!("{call} __rt_exception_chain"), &what);
                let rethrow = line_of(unwind, &format!("{jump} __rt_throw_current"), &what);
                assert!(free < chain && chain < rethrow, "{what}: free before chaining and rethrowing");
            }
        }
    }
}
