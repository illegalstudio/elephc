//! Purpose:
//! Applies the declared types of every property holding a reference that `eval()` created to
//! compiled writes through that reference.
//!
//! Called from:
//! - Compiled stores through boxed `Mixed` reference cells and globals, in programs that link
//!   the eval bridge.
//!
//! Key details:
//! - `eval()` binds a variable by giving its cell the property's persistent reference, so the
//!   written cell is not the one that carries the declared type. The reference is the key.
//! - One compiled property is checked through its own cell or its static row, several of them
//!   and properties of evaluated classes through Magician.
//! - The selected converter runs right after the lookup, before any PHP code, so its target can
//!   travel in `_reference_eval_target`.

use super::type_sources::{add, branch_compare, branch_zero, immediate, load_header, scratch};
use super::*;

const TARGET: &str = "_reference_eval_target";
const COERCER_WORD: &str = "_reference_eval_coercer_word";
/// Bytes of one typed static property row.
const STATIC_ROW_BYTES: i64 = 48;

/// Emits the constraint lookup, its two converters and the complete write conversion.
pub(in crate::codegen_support::runtime) fn emit(emitter: &mut Emitter) {
    emit_mixed_coercer(emitter);
    emit_guard_coercer(emitter);
    emit_eval_coercer(emitter);
    emit_eval_write(emitter);
}

/// Emits `__rt_reference_mixed_coercer(address) -> descriptor`.
///
/// `address` is the cell, symbol or frame slot holding a boxed `Mixed` value. Returns the address
/// of a word holding the converter of what is written there, or zero when nothing constrains it.
fn emit_mixed_coercer(emitter: &mut Emitter) {
    const ADDRESS: usize = 8;
    const WRAPPER: usize = 16;
    const ROW: usize = 24;
    let direct = "__rt_reference_mixed_coercer_direct";
    let typed = "__rt_reference_mixed_coercer_typed";
    let evaluated = "__rt_reference_mixed_coercer_eval";
    let guard = "__rt_reference_mixed_coercer_guard";
    let publish = "__rt_reference_mixed_coercer_publish";
    let none = "__rt_reference_mixed_coercer_none";
    let done = "__rt_reference_mixed_coercer_done";
    let (a, b, _) = scratch(emitter);
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    let arg = |index| abi::int_arg_reg_name(target, index);
    let probe = target.extern_symbol("__elephc_eval_value_reference_cell_constrains");
    emitter.blank();
    emitter.label_global("__rt_reference_mixed_coercer");
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, arg(0), ADDRESS);
    // -- does the place hold a persistent reference? --
    abi::emit_load_from_address(emitter, result, arg(0), 0);
    abi::store_at_offset(emitter, result, WRAPPER);
    abi::emit_call_label(emitter, "__rt_gc_candidate_live");
    abi::emit_branch_if_int_result_zero(emitter, direct);
    load_header(emitter, a, result);
    isolate_heap_kind(emitter, a);
    branch_compare(emitter, a, &immediate(emitter, 5), false, direct);
    abi::emit_load_from_address(emitter, a, result, 0);
    branch_compare(emitter, a, &immediate(emitter, 7), false, direct);
    abi::emit_load_from_address(emitter, a, result, 16);
    branch_compare(emitter, a, &immediate(emitter, 1), false, direct);
    // -- ask eval which properties it bound to that reference --
    abi::load_at_offset(emitter, arg(0), WRAPPER);
    let constraint = target.extern_symbol("__elephc_eval_reference_constraint_v1");
    abi::emit_call_label(emitter, &constraint);
    branch_compare(emitter, result, &immediate(emitter, 1), true, evaluated);
    abi::store_at_offset(emitter, result, ROW);
    // A cell that carries a live type of its own answers for itself.
    abi::load_at_offset(emitter, arg(0), ADDRESS);
    abi::emit_load_int_immediate(emitter, arg(1), 0);
    abi::emit_call_label(emitter, &probe);
    abi::emit_branch_if_int_result_nonzero(emitter, direct);
    abi::load_at_offset(emitter, result, ROW);
    abi::emit_branch_if_int_result_nonzero(emitter, typed);
    // -- a typed static property may hold the reference --
    abi::load_at_offset(emitter, b, WRAPPER);
    emit_static_row_search(emitter, "__rt_reference_mixed_coercer_held", true, direct);
    emitter.label(typed);
    abi::store_at_offset(emitter, result, ADDRESS);

    emitter.label(direct);
    abi::load_at_offset(emitter, arg(0), ADDRESS);
    abi::emit_call_label(emitter, "__rt_property_reference_union_coercer");
    abi::emit_branch_if_int_result_nonzero(emitter, done);
    // -- a single declared type is checked by the store guard --
    abi::load_at_offset(emitter, arg(0), ADDRESS);
    abi::emit_load_int_immediate(emitter, arg(1), 0);
    abi::emit_call_label(emitter, &probe);
    abi::emit_branch_if_int_result_nonzero(emitter, guard);
    abi::load_at_offset(emitter, b, ADDRESS);
    emit_static_row_search(emitter, "__rt_reference_mixed_coercer_named", false, none);
    emitter.label(guard);
    abi::load_at_offset(emitter, a, ADDRESS);
    abi::emit_store_reg_to_symbol(emitter, a, TARGET, 0);
    abi::emit_local_symbol_address(emitter, a, "__rt_reference_guard_coercer");
    abi::emit_jump(emitter, publish);

    emitter.label(evaluated);
    abi::load_at_offset(emitter, a, WRAPPER);
    abi::emit_store_reg_to_symbol(emitter, a, TARGET, 0);
    abi::emit_local_symbol_address(emitter, a, "__rt_reference_eval_coercer");
    emitter.label(publish);
    abi::emit_store_reg_to_symbol(emitter, a, COERCER_WORD, 0);
    abi::emit_symbol_address(emitter, result, COERCER_WORD);
    abi::emit_jump(emitter, done);
    emitter.label(none);
    abi::emit_load_int_immediate(emitter, result, 0);
    emitter.label(done);
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Searches the typed static property rows for the second scratch register's word.
///
/// Compares it with each property's storage address, or with its content when `content` is set.
/// Falls through with the matching storage address in the result register, or jumps to `missing`.
fn emit_static_row_search(emitter: &mut Emitter, prefix: &str, content: bool, missing: &str) {
    let (a, b, c) = scratch(emitter);
    let result = abi::int_result_reg(emitter);
    let (row, left) = match emitter.target.arch {
        Arch::AArch64 => ("x12", "x13"),
        Arch::X86_64 => ("rcx", "rsi"),
    };
    let walk = format!("{prefix}_row");
    let next = format!("{prefix}_next");
    let found = format!("{prefix}_found");
    abi::emit_symbol_address(emitter, a, "_static_ref_guard_count");
    abi::emit_load_from_address(emitter, left, a, 0);
    abi::emit_symbol_address(emitter, row, "_static_ref_guard_rows");
    emitter.label(&walk);
    branch_zero(emitter, left, missing);
    abi::emit_load_from_address(emitter, result, row, 0);
    if content {
        abi::emit_load_from_address(emitter, c, result, 0);
        branch_compare(emitter, c, b, true, &found);
    } else {
        branch_compare(emitter, result, b, true, &found);
    }
    emitter.label(&next);
    add(emitter, row, &immediate(emitter, STATIC_ROW_BYTES));
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("sub {left}, {left}, #1")), // count the row
        Arch::X86_64 => emitter.instruction(&format!("sub {left}, 1")),         // count the row
    }
    abi::emit_jump(emitter, &walk);
    emitter.label(&found);
}

/// Reduces a uniform heap header word to the allocation's kind.
fn isolate_heap_kind(emitter: &mut Emitter, header: &str) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("and {header}, {header}, #0xff")), // keep the heap kind
        Arch::X86_64 => emitter.instruction(&format!("and {header}, 0xff")),    // keep the heap kind
    }
}

/// Emits `__rt_reference_guard_coercer(context, original) -> owned box`, which applies the store
/// guard of the selected cell or static property and keeps an accepted value unchanged.
fn emit_guard_coercer(emitter: &mut Emitter) {
    const ORIGINAL: usize = 8;
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_reference_guard_coercer");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 1), ORIGINAL);
    abi::emit_load_symbol_to_reg(emitter, abi::int_arg_reg_name(target, 0), TARGET, 0);
    abi::emit_call_label(emitter, "__rt_property_reference_store_guard");
    abi::load_at_offset(emitter, result, ORIGINAL);
    abi::emit_call_label(emitter, "__rt_incref");
    abi::load_at_offset(emitter, result, ORIGINAL);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Emits `__rt_reference_eval_coercer(context, original) -> owned box`, which lets Magician
/// convert the value for every holder of the selected reference, or raises its `TypeError`.
fn emit_eval_coercer(emitter: &mut Emitter) {
    const OUTPUT: usize = 8;
    let failed = "__rt_reference_eval_coercer_failed";
    let fatal = "__rt_reference_eval_coercer_fatal";
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    let arg = |index| abi::int_arg_reg_name(target, index);
    emitter.blank();
    emitter.label_global("__rt_reference_eval_coercer");
    abi::emit_frame_prologue(emitter, 32);
    abi::emit_store_zero_to_local_slot(emitter, OUTPUT);
    // Context bit zero is the writing file's `strict_types`.
    abi::emit_load_from_address(emitter, arg(2), arg(0), 0);
    abi::emit_frame_slot_address(emitter, arg(3), OUTPUT);
    abi::emit_load_symbol_to_reg(emitter, arg(0), TARGET, 0);
    let coerce = target.extern_symbol("__elephc_eval_reference_coerce_v1");
    abi::emit_call_label(emitter, &coerce);
    match target.arch {
        Arch::AArch64 => emitter.instruction("sxtw x0, w0"),                    // widen the C status
        Arch::X86_64 => emitter.instruction("movsxd rax, eax"),                 // widen the C status
    }
    abi::emit_branch_if_int_result_nonzero(emitter, failed);
    abi::load_at_offset(emitter, result, OUTPUT);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
    emitter.label(failed);
    abi::load_at_offset(emitter, result, OUTPUT);
    abi::emit_branch_if_int_result_zero(emitter, fatal);
    abi::emit_call_label(emitter, "__rt_throwable_take_boxed");
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_jump(emitter, "__rt_throw_current");
    // No holder can express its declared type: continuing would store an unchecked value.
    emitter.label(fatal);
    abi::emit_runtime_exit(emitter, 255);
}

/// Emits `__rt_reference_eval_write(address, boxed, strict) -> owned box`.
///
/// Consumes `boxed` and returns what the boxed place at `address` must store instead, or throws
/// before the place changes.
fn emit_eval_write(emitter: &mut Emitter) {
    const ADDRESS: usize = 8;
    const SOURCE: usize = 16;
    const PENDING: usize = 24;
    /// Caller flags; the contained Throwable is the next higher word, `PENDING`.
    const CONTEXT: usize = 32;
    const CANDIDATE: usize = 40;
    const STATUS: usize = 48;
    let unchanged = "__rt_reference_eval_write_unchanged";
    let thrown = "__rt_reference_eval_write_thrown";
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    let arg = |index| abi::int_arg_reg_name(target, index);
    emitter.blank();
    emitter.label_global("__rt_reference_eval_write");
    abi::emit_frame_prologue(emitter, 64);
    for (index, offset) in [ADDRESS, SOURCE, CONTEXT].into_iter().enumerate() {
        abi::store_at_offset(emitter, arg(index), offset);
    }
    abi::emit_store_zero_to_local_slot(emitter, PENDING);
    abi::emit_call_label(emitter, "__rt_reference_mixed_coercer");
    abi::emit_branch_if_int_result_zero(emitter, unchanged);
    abi::emit_reg_move(emitter, arg(1), result);
    abi::emit_frame_slot_address(emitter, arg(0), CONTEXT);
    abi::load_at_offset(emitter, arg(2), SOURCE);
    abi::emit_frame_slot_address(emitter, arg(3), CANDIDATE);
    abi::emit_call_label(emitter, "__rt_reference_validation_coerce");
    abi::store_at_offset(emitter, result, STATUS);
    abi::load_at_offset(emitter, result, SOURCE);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::load_at_offset(emitter, result, STATUS);
    abi::emit_branch_if_int_result_nonzero(emitter, thrown);
    abi::load_at_offset(emitter, result, CANDIDATE);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
    emitter.label(unchanged);
    abi::load_at_offset(emitter, result, SOURCE);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
    // -- raise the refusal, chaining any exception already in flight --
    emitter.label(thrown);
    let older = match target.arch { Arch::AArch64 => "x1", Arch::X86_64 => "rdi" };
    abi::emit_load_symbol_to_reg(emitter, older, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_jump(emitter, "__rt_throw_current");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target authenticates the reference before asking eval, and contains refusals.
    #[test]
    fn eval_reference_constraints_authenticate_before_the_lookup_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit(&mut emitter);
            let assembly = emitter.output();
            let lookup = assembly.find(&target.extern_symbol("__elephc_eval_reference_constraint_v1")).unwrap();
            assert!(assembly.find("__rt_gc_candidate_live").unwrap() < lookup, "{name}");
            let write = assembly.split_once("__rt_reference_eval_write:\n").unwrap().1;
            assert!(write.find("__rt_reference_validation_coerce").unwrap()
                < write.find("__rt_throw_current").unwrap(), "{name}: release the source before raising");
        }
    }
}
