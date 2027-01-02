//! Purpose:
//! Lets a value sort finish after a comparison throws, as PHP's `zend_sort()` does, and
//! raises the exception once the sorted array has been stored.
//!
//! Called from:
//! - `__rt_float_sort_compare` and `__rt_hash_sort_compare_guarded`, which compare through
//!   `__rt_sort_guarded_compare`.
//! - The `sort()`, `rsort()`, `asort()` and `arsort()` lowerings, which call
//!   `__rt_sort_rethrow` after their write-back.
//!
//! Key details:
//! - Each comparison of values that can run PHP has its own exception boundary. The first
//!   exception is kept in `_rt_sort_pending` and the same pair is compared again with
//!   `_rt_compare_skip_to_string` set.
//! - From then on no `__toString()` and no error handler runs: the handler is detached and
//!   diagnostics are suppressed for the duration of each remaining comparison.
//! - A second exception, such as a comparison nested too deeply, is released and the pair
//!   counts as equal.
//! - Raw float payloads and pairs of scalar values cannot run PHP and are compared directly,
//!   so only comparisons involving an object or a container pay for a boundary.

use crate::codegen_support::try_handlers::{
    EXCEPTION_GUARD_SLOT_SIZE, TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET,
    TRY_HANDLER_SLOT_SIZE,
};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Frame of the guarded comparison: the try handler plus seven bookkeeping words.
const FRAME: usize = TRY_HANDLER_SLOT_SIZE + 80;
/// Frame offset of the try handler installed around the comparator.
const HANDLER: usize = FRAME - 16;
/// Frame offset of the left operand.
const LEFT: usize = 8;
/// Frame offset of the right operand.
const RIGHT: usize = 16;
/// Frame offsets of the third and fourth comparator arguments, which some comparators ignore.
const EXTRA: [usize; 2] = [24, 32];
/// Frame offset of the comparator address.
const COMPARATOR: usize = 40;
/// Frame offset of the exception that was active before the comparison.
const PREVIOUS: usize = 48;
/// Frame offset of the error handler detached after a throw.
const ERROR_HANDLER: usize = 56;

/// Emits `__rt_sort_guarded_compare`, `__rt_sort_release_source` and `__rt_sort_rethrow`
/// for the active target.
pub fn emit_sort_throw(emitter: &mut Emitter) {
    emit_guarded_compare(emitter);
    emit_release_source(emitter);
    emit_rethrow(emitter);
}

/// Frame of the source release: the array, the kept exception, the skip flag and the frame linkage.
const RELEASE_FRAME: usize = 48;

/// Emits `__rt_sort_release_source`, which drops the reference a sort held on its source, taken
/// in the result register.
///
/// That release can destroy elements, and a throwing destructor never comes back to
/// `__rt_sort_rethrow`. The sort state is therefore moved out of the globals while it runs, with
/// the kept exception guarded, and restored only when the release returns.
fn emit_release_source(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.comment("--- runtime: sort_release_source ---");
    emitter.label_global("__rt_sort_release_source");
    abi::emit_frame_prologue(emitter, RELEASE_FRAME);
    abi::store_at_offset(emitter, result, 8);
    for (symbol, offset) in [("_rt_sort_pending", 16), ("_rt_compare_skip_to_string", 24)] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::store_at_offset(emitter, result, offset);
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
    abi::emit_reserve_temporary_stack(emitter, EXCEPTION_GUARD_SLOT_SIZE);
    abi::load_at_offset(emitter, result, 16);
    abi::emit_guard_owned_at_stack(emitter, result, "__rt_exception_release_owned", 0);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::emit_unguard_owned_at_stack(emitter, 0);
    abi::emit_release_temporary_stack(emitter, EXCEPTION_GUARD_SLOT_SIZE);
    for (symbol, offset) in [("_rt_sort_pending", 16), ("_rt_compare_skip_to_string", 24)] {
        abi::load_at_offset(emitter, result, offset);
        abi::emit_store_reg_to_symbol(emitter, result, symbol, 0);
    }
    abi::emit_frame_restore(emitter, RELEASE_FRAME);
    abi::emit_return(emitter);
}

/// Emits the guarded comparison: the comparator's arguments arrive in the first four argument
/// registers and its address in the fifth; the order returns in the result register.
fn emit_guarded_compare(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let scratch = abi::temp_int_reg(emitter.target);
    let left = abi::int_arg_reg_name(emitter.target, 0);
    let right = abi::int_arg_reg_name(emitter.target, 1);
    let extra = [2, 3].map(|index| abi::int_arg_reg_name(emitter.target, index));
    let comparator = abi::int_arg_reg_name(emitter.target, 4);
    emitter.blank();
    emitter.comment("--- runtime: sort_guarded_compare ---");
    emitter.label_global("__rt_sort_guarded_compare");
    // -- raw float payloads run no PHP, so they need no boundary --
    for symbol in ["__rt_float_compare_slots", "__rt_float_compare_slots_desc"] {
        abi::emit_symbol_address(emitter, scratch, symbol);
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cmp {comparator}, {scratch}"));   // is this the raw float ordering?
                emitter.instruction("b.ne 1f");                                 // otherwise try the next one
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("cmp {comparator}, {scratch}"));   // is this the raw float ordering?
                emitter.instruction("jne 1f");                                  // otherwise try the next one
            }
        }
        abi::emit_jump(emitter, symbol);
        emitter.label("1");
    }
    // -- scalar operands run no PHP either, which keeps ordinary sorts as fast as before --
    for (symbol, operands) in [
        ("__rt_php_compare_slots", Operands::Cells),
        ("__rt_php_compare_slots_desc", Operands::Cells),
        ("__rt_hash_compare_slots", Operands::Entries),
        ("__rt_hash_compare_slots_desc", Operands::Entries),
        ("__rt_hash_sort_compare_entries", Operands::Entries),
    ] {
        emit_scalar_shortcut(emitter, symbol, operands);
    }
    abi::emit_frame_prologue(emitter, FRAME);
    abi::store_at_offset(emitter, left, LEFT);
    abi::store_at_offset(emitter, right, RIGHT);
    for (register, offset) in extra.into_iter().zip(EXTRA) {
        abi::store_at_offset(emitter, register, offset);
    }
    abi::store_at_offset(emitter, comparator, COMPARATOR);
    abi::emit_load_symbol_to_reg(emitter, result, "_exc_value", 0);
    abi::store_at_offset(emitter, result, PREVIOUS);
    emitter.label("__rt_sort_guarded_attempt");
    // -- after a throw, detach the error handler and silence diagnostics --
    abi::emit_load_symbol_to_reg(emitter, result, "_rt_compare_skip_to_string", 0);
    abi::store_at_offset(emitter, result, ERROR_HANDLER);
    for (symbol, offset) in [
        ("_exc_handler_top", HANDLER),
        ("_exc_call_frame_top", HANDLER - 8),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::store_at_offset(emitter, result, offset);
    }
    abi::load_at_offset(emitter, result, ERROR_HANDLER);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_sort_guarded_armed");
    abi::emit_load_symbol_to_reg(emitter, result, "_php_error_handler_callable", 0);
    abi::store_at_offset(emitter, result, ERROR_HANDLER);
    abi::emit_store_zero_to_symbol(emitter, "_php_error_handler_callable", 0);
    abi::emit_load_symbol_to_reg(emitter, result, "_rt_diag_suppression", 0);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("add {result}, {result}, #1")), // enter one suppression level
        Arch::X86_64 => emitter.instruction(&format!("add {result}, 1")),       // enter one suppression level
    }
    abi::emit_store_reg_to_symbol(emitter, result, "_rt_diag_suppression", 0);
    emitter.label("__rt_sort_guarded_armed");
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::emit_frame_slot_address(emitter, result, HANDLER);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_handler_top", 0);
    abi::emit_frame_slot_address(emitter, left, HANDLER - TRY_HANDLER_JMP_BUF_OFFSET);
    emitter.save_exception_handler();                                           // a throwing comparison resumes here with a nonzero result
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_sort_guarded_caught");
    abi::load_at_offset(emitter, left, LEFT);
    abi::load_at_offset(emitter, right, RIGHT);
    for (register, offset) in extra.into_iter().zip(EXTRA) {
        abi::load_at_offset(emitter, register, offset);
    }
    abi::load_at_offset(emitter, scratch, COMPARATOR);
    abi::emit_call_reg(emitter, scratch);
    abi::store_at_offset(emitter, result, LEFT);
    restore_boundary(emitter);
    abi::load_at_offset(emitter, result, PREVIOUS);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::load_at_offset(emitter, result, LEFT);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);

    // -- keep the first exception and compare the same pair again without user code --
    emitter.label("__rt_sort_guarded_caught");
    restore_boundary(emitter);
    abi::emit_load_symbol_to_reg(emitter, result, "_rt_compare_skip_to_string", 0);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_sort_guarded_again");
    abi::emit_load_symbol_to_reg(emitter, result, "_exc_value", 0);
    abi::emit_store_reg_to_symbol(emitter, result, "_rt_sort_pending", 0);
    abi::emit_load_int_immediate(emitter, result, 1);
    abi::emit_store_reg_to_symbol(emitter, result, "_rt_compare_skip_to_string", 0);
    abi::emit_jump(emitter, "__rt_sort_guarded_attempt");
    emitter.label("__rt_sort_guarded_again");
    abi::emit_load_symbol_to_reg(emitter, result, "_exc_value", 0);
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::load_at_offset(emitter, result, PREVIOUS);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// What a comparator's first two arguments point to.
#[derive(Clone, Copy)]
enum Operands {
    /// Boxed `Mixed` cells: the value tag sits at offset 0.
    Cells,
    /// Hash entries: the value tag sits at offset 40 and the value at offset 24.
    Entries,
}

/// Runtime tags whose comparison runs no PHP: int, string, float, bool and null.
const SCALAR_TAGS: u64 = 1 << 0 | 1 << 1 | 1 << 2 | 1 << 3 | 1 << 8;

/// Tail-calls `symbol` without a boundary when it is the comparator and both values are scalars.
///
/// Only scratch registers are written, so the comparator receives its arguments unchanged.
fn emit_scalar_shortcut(emitter: &mut Emitter, symbol: &str, operands: Operands) {
    let comparator = abi::int_arg_reg_name(emitter.target, 4);
    let (tag, scratch) = match emitter.target.arch {
        Arch::AArch64 => ("x9", "x10"),
        Arch::X86_64 => ("r10", "r11"),
    };
    abi::emit_symbol_address(emitter, scratch, symbol);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {comparator}, {scratch}"));       // is this the comparator the shortcut knows?
            emitter.instruction("b.ne 3f");                                     // otherwise try the next one
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {comparator}, {scratch}"));       // is this the comparator the shortcut knows?
            emitter.instruction("jne 3f");                                      // otherwise try the next one
        }
    }
    for index in 0..2 {
        let operand = abi::int_arg_reg_name(emitter.target, index);
        match (emitter.target.arch, operands) {
            (Arch::AArch64, Operands::Cells) => {
                emitter.instruction(&format!("ldr {tag}, [{operand}]"));        // read the cell's value tag
            }
            (Arch::X86_64, Operands::Cells) => {
                emitter.instruction(&format!("mov {tag}, QWORD PTR [{operand}]")); // read the cell's value tag
            }
            (Arch::AArch64, Operands::Entries) => {
                emitter.instruction(&format!("ldr {tag}, [{operand}, #40]"));   // read the entry's value tag
                emitter.instruction(&format!("cmp {tag}, #7"));                 // is the value a boxed cell?
                emitter.instruction("b.ne 4f");                                 // otherwise the tag describes it
                emitter.instruction(&format!("ldr {tag}, [{operand}, #24]"));   // follow the entry to its cell
                emitter.instruction(&format!("ldr {tag}, [{tag}]"));            // read the cell's value tag
                emitter.label("4");
            }
            (Arch::X86_64, Operands::Entries) => {
                emitter.instruction(&format!("mov {tag}, QWORD PTR [{operand} + 40]")); // read the entry's value tag
                emitter.instruction(&format!("cmp {tag}, 7"));                  // is the value a boxed cell?
                emitter.instruction("jne 4f");                                  // otherwise the tag describes it
                emitter.instruction(&format!("mov {tag}, QWORD PTR [{operand} + 24]")); // follow the entry to its cell
                emitter.instruction(&format!("mov {tag}, QWORD PTR [{tag}]"));  // read the cell's value tag
                emitter.label("4");
            }
        }
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cmp {tag}, #9"));                 // tags past the table can run PHP
                emitter.instruction("b.hs 3f");                                 // so they keep the boundary
                emitter.instruction(&format!("mov {scratch}, #{SCALAR_TAGS}")); // one bit per scalar tag
                emitter.instruction(&format!("lsr {scratch}, {scratch}, {tag}")); // bring this tag's bit down
                emitter.instruction(&format!("tbz {scratch}, #0, 3f"));         // objects and containers can run PHP
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("cmp {tag}, 9"));                  // tags past the table can run PHP
                emitter.instruction("jae 3f");                                  // so they keep the boundary
                emitter.instruction(&format!("mov {scratch}, {SCALAR_TAGS}"));  // one bit per scalar tag
                emitter.instruction(&format!("bt {scratch}, {tag}"));           // is this tag's bit set?
                emitter.instruction("jnc 3f");                                  // objects and containers can run PHP
            }
        }
    }
    abi::emit_jump(emitter, symbol);
    emitter.label("3");
}

/// Restores the enclosing handler, diagnostic depth and detached error handler.
fn restore_boundary(emitter: &mut Emitter) {
    let scratch = abi::temp_int_reg(emitter.target);
    for (symbol, offset) in [
        ("_exc_handler_top", HANDLER),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::load_at_offset(emitter, scratch, offset);
        abi::emit_store_reg_to_symbol(emitter, scratch, symbol, 0);
    }
    // -- the slot holds the detached handler only when the throw flag was set --
    abi::emit_load_symbol_to_reg(emitter, scratch, "_rt_compare_skip_to_string", 0);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("cbz {scratch}, 2f")),    // nothing was detached
        Arch::X86_64 => {
            emitter.instruction(&format!("test {scratch}, {scratch}"));         // was the handler detached?
            emitter.instruction("jz 2f");                                       // nothing was detached
        }
    }
    abi::load_at_offset(emitter, scratch, ERROR_HANDLER);
    abi::emit_store_reg_to_symbol(emitter, scratch, "_php_error_handler_callable", 0);
    emitter.label("2");
}

/// Emits `__rt_sort_rethrow`, which raises the exception a finished sort kept, if any.
fn emit_rethrow(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.comment("--- runtime: sort_rethrow ---");
    emitter.label_global("__rt_sort_rethrow");
    abi::emit_load_symbol_to_reg(emitter, result, "_rt_sort_pending", 0);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_sort_rethrow_pending");
    abi::emit_return(emitter);
    emitter.label("__rt_sort_rethrow_pending");
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(emitter, "_rt_sort_pending", 0);
    abi::emit_store_zero_to_symbol(emitter, "_rt_compare_skip_to_string", 0);
    abi::emit_jump(emitter, "__rt_throw_current");
}
