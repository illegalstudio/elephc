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
//! - A user comparator can throw mid-pass. Its entry allocates the order buffer each pass is
//!   staged in, installs an exception boundary around the engine, and frees the buffer on both
//!   the normal and the exceptional exit before rethrowing.
//! - `uksort()` over `mixed` keys and `uasort()` over `mixed` values box both operands per
//!   comparison: a hash entry stores its value under its own tag, so its payload word is not a
//!   `Mixed` cell the comparator could read. The boxes are recorded in two
//!   slots of the entry's own frame so the exception boundary can release them when the
//!   comparator throws. AArch64 reaches the slots through the callee-saved `x21`, and keeps the
//!   comparator and its capture environment in `x19` and `x20`.
//! - On x86_64, compiled frames restore `rbx` and `r12`, but compiled code and runtime helpers
//!   can clobber `r13`-`r15`. The entry therefore keeps the box slots, the comparator and the
//!   environment in one block of its frame and passes the block's address to the engine as a
//!   fourth argument. The engine and the comparison keep that address in their own frames, and
//!   every comparator call reloads from the block.
//! - Being frame-local, the slots follow their sort across nested sorts and fiber switches.

mod aarch64;
mod x86_64;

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

/// Mode bit asking a user comparator for boxed operands instead of raw entry words.
///
/// A hash whose keys or values are statically `mixed` holds differently tagged operands side by
/// side, so its comparator takes `mixed` parameters. Each comparison reads both operands with
/// `__rt_hash_sort_triple`, boxes them with `__rt_mixed_from_value` (which copies a string and
/// retains a container), passes the boxes borrowed, and releases them once the comparator returns.
pub(super) const MODE_USER_BOXED: i64 = 16;

/// Mode word for `uksort()` over a hash with `mixed` keys.
pub(super) const MODE_USER_KEY_BOXED: i64 = MODE_USER_KEY | MODE_USER_BOXED;

/// Mode word for `uasort()` over a hash with `mixed` values.
pub(super) const MODE_USER_VALUE_BOXED: i64 = MODE_USER_VALUE | MODE_USER_BOXED;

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
}

/// Returns the value-sort entry points, whose mode word is fully known at emit time.
pub(super) fn value_entry_points() -> [(&'static str, i64, &'static str); 2] {
    [
        ("__rt_hash_asort", MODE_VALUE_ASCENDING, "sort a hash by value ascending"),
        ("__rt_hash_arsort", MODE_VALUE_DESCENDING, "sort a hash by value descending"),
    ]
}

/// Returns the key-sort entry points, which fold a runtime PHP `$flags` word into their mode.
pub(super) fn key_entry_points() -> [(&'static str, i64, &'static str); 2] {
    [
        ("__rt_hash_ksort", MODE_KEY_ASCENDING, "sort a hash by key ascending"),
        ("__rt_hash_krsort", MODE_KEY_DESCENDING, "sort a hash by key descending"),
    ]
}

/// Frame of a user-comparator entry: the try handler plus nine bookkeeping words.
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
/// Frame offset of the comparator on x86_64, or of the caller's `x19` on AArch64.
const USER_CALLBACK: usize = 48;
/// Frame offset of the capture environment on x86_64, or of the caller's `x20` on AArch64.
const USER_ENVIRONMENT: usize = 40;
/// Frame offsets of a boxed sort's two in-flight operand boxes, left then right. The left slot
/// is the lower address: the box register holds its address and the right box sits 8 bytes above.
const USER_BOXES: [usize; 2] = [64, 56];
/// Frame offset of the block x86_64 comparisons read: left box, right box, comparator and capture
/// environment, in four ascending words.
const USER_BLOCK: usize = USER_BOXES[0];
const _: () = assert!(
    USER_BOXES[1] == USER_BLOCK - 8
        && USER_CALLBACK == USER_BLOCK - 16
        && USER_ENVIRONMENT == USER_BLOCK - 24
);
/// Frame offset of the caller's value of the box register.
const USER_SAVED_BOX_REG: usize = 72;

/// Emits a user-sort entry that runs the shared engine under an exception boundary.
///
/// Input: first argument the hash, second the comparator, third the optional capture
/// environment. On AArch64 the comparator and environment live in the callee-saved `x19`/`x20`
/// across every comparison and are restored before returning, and a boxed entry points `x21` at
/// its in-flight box slots. On x86_64 the entry stores all of them in its frame and passes the
/// address of that block (`USER_BLOCK`) as the engine's fourth argument. The entry allocates
/// one order word per live entry and passes it to the engine in the third argument. If the
/// comparator throws, the boundary frees that buffer, chains any exception that was already
/// active, and rethrows; the table keeps the links of its last completed pass.
pub(super) fn emit_user_sort_entry(emitter: &mut Emitter, label: &str, mode: i64, description: &str) {
    let result = abi::int_result_reg(emitter);
    let table = abi::int_arg_reg_name(emitter.target, 0);
    let mode_reg = abi::int_arg_reg_name(emitter.target, 1);
    let buffer = abi::int_arg_reg_name(emitter.target, 2);
    let older = match emitter.target.arch {
        Arch::X86_64 => "rdi",
        Arch::AArch64 => "x1",
    };
    let kept = kept_comparator_regs(emitter);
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
    // The caller's values of the kept registers on AArch64, the comparator itself on x86_64.
    let (callback, environment) = kept.map_or(("rsi", "rdx"), |regs| (regs.callback, regs.environment));
    abi::store_at_offset(emitter, callback, USER_CALLBACK);
    abi::store_at_offset(emitter, environment, USER_ENVIRONMENT);
    abi::store_at_offset(emitter, table, USER_TABLE);
    let boxed = mode & MODE_USER_BOXED != 0;
    if boxed {
        // The comparison records its in-flight operand boxes in this frame, through the box register.
        if let Some(regs) = kept {
            abi::store_at_offset(emitter, regs.boxes, USER_SAVED_BOX_REG);
            abi::emit_frame_slot_address(emitter, regs.boxes, USER_BOXES[0]);
        }
        abi::emit_load_int_immediate(emitter, result, 0);
        for slot in USER_BOXES {
            abi::store_at_offset(emitter, result, slot);
        }
        abi::load_at_offset(emitter, table, USER_TABLE);
    }
    match emitter.target.arch {
        Arch::X86_64 => {
            emitter.instruction("mov rdi, QWORD PTR [rdi]");                    // one order word per live entry
            emitter.instruction("add rdi, 1");                                  // plus one so an empty table still gets a buffer
            emitter.instruction("shl rdi, 3");                                  // convert the word count to bytes
        }
        Arch::AArch64 => {
            emitter.instruction("mov x19, x1");                                 // x19 = user comparator, live across every comparison
            emitter.instruction("mov x20, x2");                                 // x20 = optional capture environment, or zero
            emitter.instruction("ldr x0, [x0]");                                // one order word per live entry
            emitter.instruction("add x0, x0, #1");                              // plus one so an empty table still gets a buffer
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
    if kept.is_none() {
        // No register survives the comparator here: hand the engine the block's address.
        let block = abi::int_arg_reg_name(emitter.target, 3);
        abi::emit_frame_slot_address(emitter, block, USER_BLOCK);
    }
    abi::emit_call_label(emitter, "__rt_hash_sort_links");
    abi::load_at_offset(emitter, result, USER_PREVIOUS);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    restore_user_boundary(emitter);
    abi::load_at_offset(emitter, table, USER_BUFFER);
    emitter.bl_c("free");
    restore_kept_comparator_regs(emitter, boxed);
    abi::emit_frame_restore(emitter, USER_FRAME);
    emitter.label(&format!("{label}_empty"));
    abi::emit_return(emitter);

    emitter.label(&caught);
    abi::emit_load_symbol_to_reg(emitter, result, "_exc_value", 0);
    abi::store_at_offset(emitter, result, USER_PENDING);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    if boxed {
        // The comparator threw while both operand boxes were live: release them here.
        for slot in USER_BOXES {
            abi::load_at_offset(emitter, result, slot);
            abi::emit_call_label(emitter, "__rt_decref_mixed");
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
    restore_kept_comparator_regs(emitter, boxed);
    abi::emit_frame_restore(emitter, USER_FRAME);
    abi::emit_jump(emitter, "__rt_throw_current");
}

/// Callee-saved registers that hold a sort's comparator state across every comparison.
#[derive(Clone, Copy)]
struct KeptComparatorRegs {
    /// The comparator's address.
    callback: &'static str,
    /// The capture environment, or zero.
    environment: &'static str,
    /// The address of the in-flight operand boxes, in a boxed sort.
    boxes: &'static str,
}

/// Returns the registers that survive a comparator, if the target has enough of them.
///
/// AArch64 uses `x19`-`x21`: callee-saved, and saved per context by fiber switches. On x86_64,
/// compiled code and runtime helpers can clobber `r13`-`r15`, so the state stays in the entry's
/// frame and each comparison reads it through the block address the engine passes along.
fn kept_comparator_regs(emitter: &Emitter) -> Option<KeptComparatorRegs> {
    match emitter.target.arch {
        Arch::X86_64 => None,
        Arch::AArch64 => {
            Some(KeptComparatorRegs { callback: "x19", environment: "x20", boxes: "x21" })
        }
    }
}

/// Gives the caller back the registers a user-sort entry kept its comparator state in.
fn restore_kept_comparator_regs(emitter: &mut Emitter, boxed: bool) {
    let Some(regs) = kept_comparator_regs(emitter) else {
        return;
    };
    abi::load_at_offset(emitter, regs.callback, USER_CALLBACK);
    abi::load_at_offset(emitter, regs.environment, USER_ENVIRONMENT);
    if boxed {
        abi::load_at_offset(emitter, regs.boxes, USER_SAVED_BOX_REG);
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
                "__rt_hash_uasort",
                "__rt_hash_uasort_boxed",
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

    /// On x86_64, compiled code and runtime helpers can clobber `r13`-`r15`. The user sorts keep
    /// the comparator and its captures in the entry's frame, hand the block's address down as the
    /// fourth argument, and load both from it for every call, so no register has to survive one.
    #[test]
    fn x86_64_user_sorts_reload_the_comparator_for_every_call() {
        let mut emitter = Emitter::new(Target::parse("linux-x86_64").unwrap());
        emit_hash_sort(&mut emitter);
        let asm = emitter.output();
        for label in [
            "__rt_hash_uasort",
            "__rt_hash_uasort_boxed",
            "__rt_hash_uksort",
            "__rt_hash_uksort_boxed",
        ] {
            let entry = section(&asm, &format!("{label}:\n"));
            let comparator = line_of(&entry, &format!("mov QWORD PTR [rbp - {USER_CALLBACK}], rsi"), label);
            let captures = line_of(&entry, &format!("mov QWORD PTR [rbp - {USER_ENVIRONMENT}], rdx"), label);
            let block = line_of(&entry, &format!("lea rcx, [rbp - {USER_BLOCK}]"), label);
            let sort = line_of(&entry, "call __rt_hash_sort_links", label);
            assert!(comparator < block && captures < block && block < sort, "{label}");
        }
        let lines: Vec<_> = asm.lines().map(str::trim).collect();
        let calls: Vec<_> = (0..lines.len())
            .filter(|&index| lines[index].starts_with("call QWORD PTR [rcx + 16]"))
            .collect();
        assert_eq!(calls.len(), 2, "the raw and the boxed comparison each call the comparator");
        for call in calls {
            assert!(
                lines[call - 4..call].contains(&"mov rdx, QWORD PTR [rcx + 24]"),
                "each call passes the captures it just loaded"
            );
        }
        for register in ["r12", "r13", "r14", "r15"] {
            assert!(
                !lines.iter().any(|line| line.contains(&format!("call {register}"))
                    || line.contains(&format!("test {register}"))),
                "{register} must not hold comparator state"
            );
        }
    }
}
