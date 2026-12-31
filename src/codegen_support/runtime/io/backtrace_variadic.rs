//! Purpose:
//! Emits the formatter that lists a declared variadic parameter's arguments in a stack trace.
//!
//! Called from:
//! - Per-function AOT backtrace frame readers emitted by `crate::codegen`.
//!
//! Key details:
//! - A variadic array is packed for positional arguments and a hash once a name is collected.
//! - By-reference variadics hold tag 11 markers whose high word names the cell's storage layout.
//! - Every value is borrowed: one stack Mixed cell is passed to `__rt_backtrace_print_arg`.

use crate::codegen_support::callable_invoker_args::{
    INVOKER_ARG_REF_CELL_TAG, INVOKER_ARG_TAGGED_SCALAR_SOURCE,
};
use crate::codegen_support::runtime::arrays::gc_candidates::op;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch, sentinels};

/// Flag that prints PHP's `SensitiveParameterValue` spelling in place of positional values.
pub(crate) const VARIADIC_SENSITIVE: i64 = 1;
/// Flag that lists only string-keyed entries, when positional ones are already printed.
pub(crate) const VARIADIC_NAMED_ONLY: i64 = 2;
/// Flag marking the first argument as a boxed Mixed value that holds the array.
pub(crate) const VARIADIC_BOXED: i64 = 4;

// The top 16 bytes hold the saved frame linkage, so every slot below ends at FRAME_SIZE - 16.
const FRAME_SIZE: usize = 96;
const ARRAY: usize = 0;
const COUNT: usize = 8;
const SCALAR_TAG: usize = 16;
const FLAGS: usize = 24;
const CURSOR: usize = 32;
const KEY_LO: usize = 40;
const KEY_HI: usize = 48;
const CELL: usize = 56;

/// Emits `__rt_backtrace_print_variadic`.
///
/// Arguments: borrowed array or hash, number of arguments already printed, the static element tag
/// for packed arrays whose header only says "inline scalar" (0 when unknown), and the flags.
/// Returns the updated number of printed arguments in the integer result register.
pub(crate) fn emit_backtrace_print_variadic(e: &mut Emitter) {
    let result = abi::int_result_reg(e);
    let array = abi::int_arg_reg_name(e.target, 0);
    e.blank();
    e.comment("--- runtime: backtrace_print_variadic ---");
    e.label_global("__rt_backtrace_print_variadic");
    abi::emit_frame_prologue(e, FRAME_SIZE);
    for (index, slot) in [ARRAY, COUNT, SCALAR_TAG, FLAGS].into_iter().enumerate() {
        abi::emit_store_to_sp(e, abi::int_arg_reg_name(e.target, index), slot);
    }
    unbox_array(e);
    abi::emit_load_temporary_stack_slot(e, array, ARRAY);
    sentinels::emit_branch_if_null_container(e, array, result_scratch(e), "__rt_bt_variadic_done");
    // An `iterable` slot may have been reassigned to an object, whose fields are not arguments.
    abi::emit_load_temporary_stack_slot(e, result, ARRAY);
    abi::emit_call_label(e, "__rt_heap_kind");
    op(e, "cmp x0, #4", "cmp rax, 4", "does the slot now hold an object?");
    op(e, "b.eq __rt_bt_variadic_done", "je __rt_bt_variadic_done", "only an array still lists arguments");
    abi::emit_load_int_immediate(e, result, 0);
    abi::emit_store_to_sp(e, result, CURSOR);

    e.label("__rt_bt_variadic_loop");
    abi::emit_load_temporary_stack_slot(e, array, ARRAY);
    abi::emit_load_temporary_stack_slot(e, abi::int_arg_reg_name(e.target, 1), CURSOR);
    abi::emit_call_label(e, "__rt_array_iter_next");
    op(e, "cmn x0, #1", "cmp rax, -1", "minus one signals the end of the collected arguments");
    op(e, "b.eq __rt_bt_variadic_done", "je __rt_bt_variadic_done", "every collected argument has been listed");
    abi::emit_store_to_sp(e, result, CURSOR);
    let entry = match e.target.arch {
        Arch::AArch64 => ["x1", "x2", "x3", "x4", "x5"],
        Arch::X86_64 => ["rcx", "rdx", "r8", "r9", "r10"],
    };
    for (register, slot) in entry.into_iter().zip([KEY_LO, KEY_HI, CELL, CELL + 8, CELL + 16]) {
        abi::emit_store_to_sp(e, register, slot);
    }

    // -- a function that collects every argument already listed the positional ones --
    op(e, &format!("ldr x9, [sp, #{FLAGS}]"), &format!("test QWORD PTR [rsp + {FLAGS}], {VARIADIC_NAMED_ONLY}"), "read which entries this frame still has to list");
    if e.target.arch == Arch::AArch64 {
        e.instruction(&format!("tst x9, #{VARIADIC_NAMED_ONLY}"));              // does the frame only need its named arguments?
    }
    op(e, "b.eq __rt_bt_variadic_listed", "jz __rt_bt_variadic_listed", "list positional and named arguments alike");
    branch_if_int_key(e, "__rt_bt_variadic_loop");
    e.label("__rt_bt_variadic_listed");

    // -- separate the argument from the previous one and print its name --
    abi::emit_load_temporary_stack_slot(e, result, COUNT);
    abi::emit_branch_if_int_result_zero(e, "__rt_bt_variadic_first");
    write_symbol(e, "_bt_arg_separator", 2);
    e.label("__rt_bt_variadic_first");
    branch_if_int_key(e, "__rt_bt_variadic_value");
    abi::emit_load_temporary_stack_slot(e, abi::int_arg_reg_name(e.target, 0), KEY_LO);
    abi::emit_load_temporary_stack_slot(e, abi::int_arg_reg_name(e.target, 1), KEY_HI);
    abi::emit_call_label(e, "__rt_stdout_write");
    write_symbol(e, "_bt_arg_name_end", 2);
    // PHP applies `#[SensitiveParameter]` to positional variadic arguments only.
    abi::emit_jump(e, "__rt_bt_variadic_visible");

    // -- print the value, or the wrapper PHP substitutes for a sensitive one --
    e.label("__rt_bt_variadic_value");
    op(e, &format!("ldr x9, [sp, #{FLAGS}]"), &format!("test QWORD PTR [rsp + {FLAGS}], {VARIADIC_SENSITIVE}"), "read whether the parameter hides its values");
    if e.target.arch == Arch::AArch64 {
        e.instruction(&format!("tst x9, #{VARIADIC_SENSITIVE}"));               // is the parameter marked #[SensitiveParameter]?
    }
    op(e, "b.eq __rt_bt_variadic_visible", "jz __rt_bt_variadic_visible", "ordinary parameters print their value");
    write_symbol(e, "_bt_arg_sensitive", 31);
    abi::emit_jump(e, "__rt_bt_variadic_printed");
    e.label("__rt_bt_variadic_visible");
    resolve_value(e);
    abi::emit_call_label(e, "__rt_backtrace_print_arg");

    e.label("__rt_bt_variadic_printed");
    abi::emit_load_temporary_stack_slot(e, result, COUNT);
    op(e, "add x0, x0, #1", "add rax, 1", "count one more listed argument");
    abi::emit_store_to_sp(e, result, COUNT);
    abi::emit_jump(e, "__rt_bt_variadic_loop");

    e.label("__rt_bt_variadic_done");
    abi::emit_load_temporary_stack_slot(e, result, COUNT);
    abi::emit_frame_restore(e, FRAME_SIZE);
    abi::emit_return(e);
}

/// Replaces a boxed argument array by its payload, leaving when the parameter was reassigned.
fn unbox_array(e: &mut Emitter) {
    op(e, &format!("ldr x9, [sp, #{FLAGS}]"), &format!("test QWORD PTR [rsp + {FLAGS}], {VARIADIC_BOXED}"), "read how the frame stores its variadic parameter");
    if e.target.arch == Arch::AArch64 {
        e.instruction(&format!("tst x9, #{VARIADIC_BOXED}"));                   // does the parameter's slot hold a box?
    }
    op(e, "b.eq __rt_bt_variadic_unboxed", "jz __rt_bt_variadic_unboxed", "a typed slot already holds the array pointer");
    abi::emit_load_temporary_stack_slot(e, abi::int_result_reg(e), ARRAY);
    abi::emit_call_label(e, "__rt_mixed_unbox");
    op(e, "sub x9, x0, #4", "lea r10, [rax - 4]", "fold the packed and hash tags into zero and one");
    op(e, "cmp x9, #1", "cmp r10, 1", "only an array still lists arguments");
    op(e, "b.hi __rt_bt_variadic_done", "ja __rt_bt_variadic_done", "the function reassigned the parameter to another type");
    let payload = crate::codegen_support::mixed_unbox_payload_reg(e.target);
    abi::emit_store_to_sp(e, payload, ARRAY);
    e.label("__rt_bt_variadic_unboxed");
}

/// Returns a scratch register that aliases neither the arguments nor the array pointer.
fn result_scratch(e: &Emitter) -> &'static str {
    if e.target.arch == Arch::AArch64 { "x9" } else { "r10" }
}

/// Branches when the current entry has an integer key, whose high word is negative.
fn branch_if_int_key(e: &mut Emitter, label: &str) {
    op(e, &format!("ldr x9, [sp, #{KEY_HI}]"), &format!("cmp QWORD PTR [rsp + {KEY_HI}], 0"), "string keys carry their byte length in the high word");
    op(e, &format!("tbnz x9, #63, {label}"), &format!("jl {label}"), "a negative high word marks a positional argument");
}

/// Writes `length` bytes of a fixed runtime string through the capture-aware output path.
fn write_symbol(e: &mut Emitter, symbol: &str, length: i64) {
    abi::emit_symbol_address(e, abi::int_arg_reg_name(e.target, 0), symbol);
    abi::emit_load_int_immediate(e, abi::int_arg_reg_name(e.target, 1), length);
    abi::emit_call_label(e, "__rt_stdout_write");
}

/// Leaves the borrowed box of the current entry's PHP value in the integer result register.
///
/// Follows reference cells, so the box printed is the aliased value and never a marker.
fn resolve_value(e: &mut Emitter) {
    let result = abi::int_result_reg(e);
    let (tag, storage) = match e.target.arch {
        Arch::AArch64 => ("x9", "x10"),
        Arch::X86_64 => ("r10", "r11"),
    };
    // -- inline scalar slots share header type 0: the declared type tells them apart --
    abi::emit_load_temporary_stack_slot(e, tag, CELL);
    abi::emit_branch_if_zero_wide(e, tag, "__rt_bt_variadic_scalar");
    abi::emit_load_temporary_stack_slot(e, storage, CELL + 8);
    sentinels::emit_normalize_pointer_word_tag(e, tag, storage, result, "__rt_bt_variadic_tagged");
    abi::emit_store_to_sp(e, tag, CELL);
    // -- a hash entry in a reference set points at a cell that owns a boxed value --
    op(e, &format!("cmp x9, #{INVOKER_ARG_REF_CELL_TAG}"), &format!("cmp r10, {INVOKER_ARG_REF_CELL_TAG}"), "is this entry a PHP reference?");
    op(e, "b.eq __rt_bt_variadic_boxed_cell", "je __rt_bt_variadic_boxed_cell", "print the value the reference aliases");
    abi::emit_jump(e, "__rt_bt_variadic_cell_ready");

    e.label("__rt_bt_variadic_scalar");
    abi::emit_load_temporary_stack_slot(e, tag, SCALAR_TAG);
    abi::emit_store_to_sp(e, tag, CELL);
    e.label("__rt_bt_variadic_cell_ready");
    abi::emit_temporary_stack_address(e, result, CELL);

    // -- peel boxes until a concrete value or a caller-reference marker appears --
    e.label("__rt_bt_variadic_peel");
    abi::emit_branch_if_int_result_zero(e, "__rt_bt_variadic_resolved");
    abi::emit_load_from_address(e, tag, result, 0);
    abi::emit_load_from_address(e, storage, result, 8);
    op(e, "cmp x9, #7", "cmp r10, 7", "a nested box hands over to its child");
    op(e, "b.ne __rt_bt_variadic_marker", "jne __rt_bt_variadic_marker", "examine a concrete tag");
    abi::emit_reg_move(e, result, storage);
    abi::emit_jump(e, "__rt_bt_variadic_peel");
    e.label("__rt_bt_variadic_marker");
    op(e, &format!("cmp x9, #{INVOKER_ARG_REF_CELL_TAG}"), &format!("cmp r10, {INVOKER_ARG_REF_CELL_TAG}"), "by-reference variadics store markers for the caller's variables");
    op(e, "b.ne __rt_bt_variadic_resolved", "jne __rt_bt_variadic_resolved", "print an ordinary value from its own box");
    abi::emit_load_from_address(e, tag, result, 16);
    abi::emit_store_to_sp(e, storage, CELL + 8);

    // -- the marker's source layout selects how the caller's storage is read --
    op(e, "cmp x9, #7", "cmp r10, 7", "does the caller's storage hold a box?");
    op(e, "b.eq __rt_bt_variadic_boxed_cell", "je __rt_bt_variadic_boxed_cell", "print the boxed value");
    op(e, &format!("cmp x9, #{INVOKER_ARG_TAGGED_SCALAR_SOURCE}"), &format!("cmp r10, {INVOKER_ARG_TAGGED_SCALAR_SOURCE}"), "is it an inline nullable integer?");
    op(e, "b.eq __rt_bt_variadic_nullable", "je __rt_bt_variadic_nullable", "its own tag follows the payload");
    abi::emit_store_to_sp(e, tag, CELL);
    abi::emit_branch_if_zero_wide(e, tag, "__rt_bt_variadic_untyped");
    e.label("__rt_bt_variadic_typed");
    abi::emit_load_temporary_stack_slot(e, storage, CELL + 8);
    abi::emit_load_from_address(e, tag, storage, 0);
    abi::emit_store_to_sp(e, tag, CELL + 8);
    abi::emit_load_temporary_stack_slot(e, tag, CELL);
    // Only a string owns a second word; other layouts leave the unused one to the formatter.
    op(e, "cmp x9, #1", "cmp r10, 1", "is the aliased value a string?");
    op(e, "b.ne __rt_bt_variadic_cell_final", "jne __rt_bt_variadic_cell_final", "single-word payloads are complete");
    abi::emit_load_from_address(e, storage, storage, 8);
    abi::emit_store_to_sp(e, storage, CELL + 16);
    abi::emit_jump(e, "__rt_bt_variadic_cell_final");

    // -- boxing a hash reference drops its layout: the managed cell itself still records it --
    e.label("__rt_bt_variadic_untyped");
    abi::emit_reg_move(e, result, storage);
    abi::emit_call_label(e, "__rt_reference_cell_owner");
    abi::emit_branch_if_int_result_zero(e, "__rt_bt_variadic_typed");
    op(e, "ldrb w9, [x0, #-7]", "movzx r10d, BYTE PTR [rax - 7]", "read the payload descriptor above the heap kind");
    op(e, "and w9, w9, #0x7f", "and r10d, 0x7f", "discard the collector bit");
    op(e, "cmp w9, #7", "cmp r10d, 7", "does the managed cell own a box?");
    op(e, "b.ne __rt_bt_variadic_typed", "jne __rt_bt_variadic_typed", "read the inline integer instead");
    e.label("__rt_bt_variadic_boxed_cell");
    abi::emit_load_temporary_stack_slot(e, storage, CELL + 8);
    abi::emit_load_from_address(e, result, storage, 0);
    abi::emit_jump(e, "__rt_bt_variadic_peel");

    e.label("__rt_bt_variadic_nullable");
    abi::emit_load_from_address(e, tag, storage, 8);
    abi::emit_store_to_sp(e, tag, CELL);
    abi::emit_load_from_address(e, tag, storage, 0);
    abi::emit_store_to_sp(e, tag, CELL + 8);
    e.label("__rt_bt_variadic_cell_final");
    abi::emit_temporary_stack_address(e, result, CELL);
    e.label("__rt_bt_variadic_resolved");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target borrows the arguments and walks packed and named collections alike.
    #[test]
    fn variadic_arguments_are_listed_without_taking_ownership_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_backtrace_print_variadic(&mut emitter);
            let asm = emitter.output();
            for helper in ["__rt_array_iter_next", "__rt_reference_cell_owner", "__rt_backtrace_print_arg"] {
                assert!(asm.contains(helper), "{name}: {helper}");
            }
            for forbidden in ["__rt_heap_alloc", "__rt_incref", "__rt_decref", "__rt_mixed_from_value"] {
                assert!(!asm.contains(forbidden), "{name}: {forbidden}");
            }
        }
    }
}
