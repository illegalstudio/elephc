//! Purpose:
//! Validates boxed false/null parameters before callable invokers erase their source type.
//! Builds catchable argument diagnostics from the selected descriptor and runtime value.
//!
//! Called from:
//! - `crate::codegen::runtime_callable_invoker::owned_value_args::coerce()`.
//! - The invoker's scalar-parameter guard, which shares the descriptor-named refusal.
//!
//! Key details:
//! - The argument is borrowed; its invoker owns any temporary box and exception cleanup.
//! - A successful check returns the canonical zero word for false or null.
//! - Descriptor names remain dynamic because invoker bodies can share a signature.

use elephc_memoir::values::throwable_storage;
use crate::codegen_support::data_section::DataSection;
use crate::codegen_support::emit::Emitter;

use crate::codegen::context::FunctionContext;

use super::{abi, Arch};

/// Validates the boxed result and raises TypeError before the callable entry can run.
pub(in crate::codegen) fn emit_boxed_literal_parameter_guard(
    emitter: &mut Emitter,
    data: &mut DataSection,
    descriptor_offset: usize,
    parameter: (usize, &str),
    null_only: bool,
    label_prefix: &str,
) {
    let accepted = format!("{label_prefix}_accepted");
    let boolean = format!("{label_prefix}_boolean");
    let tag_reg = abi::int_result_reg(emitter);
    let payload = crate::codegen_support::mixed_unbox_payload_reg(emitter.target);
    let null_tag = crate::codegen_support::sentinels::TAGGED_SCALAR_TAG_NULL;
    let prefix = format!(
        "(): Argument #{} (${}) must be of type {}, ",
        parameter.0 + 1, parameter.1, if null_only { "null" } else { "false" },
    );

    // -- inspect the original boxed value before a literal ABI conversion --
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    if null_only {
        branch_tag(emitter, tag_reg, null_tag, &accepted);
    }
    branch_tag(emitter, tag_reg, elephc_memoir::ValueTag::BOOL, &boolean);
    let refusals = super::objects::RUNTIME_TAGS.iter()
        .filter(|(tag, _)| *tag != elephc_memoir::ValueTag::BOOL
            && (!null_only || *tag != null_tag))
        .map(|(tag, name)| (*tag, *name, format!("{label_prefix}_tag_{tag}")))
        .collect::<Vec<_>>();
    for (tag, _, label) in &refusals {
        branch_tag(emitter, tag_reg, *tag, label);
    }
    refuse_static(emitter, data, descriptor_offset, &prefix, "mixed");

    for (tag, name, label) in refusals {
        emitter.label(&label);
        if tag == elephc_memoir::ValueTag::OBJECT {
            let fallback = data.add_string(b"object");
            super::runtime_class_messages::emit_class_name_lookup(
                emitter, payload, &fallback,
                &format!("{label_prefix}_object_fallback"),
                &format!("{label_prefix}_object_done"),
            );
            refuse_loaded_type(emitter, data, descriptor_offset, &prefix);
        } else {
            refuse_static(emitter, data, descriptor_offset, &prefix, name);
        }
    }

    // -- boolean payload zero is accepted only by the false declaration --
    emitter.label(&boolean);
    abi::emit_reg_move(emitter, abi::int_result_reg(emitter), payload);
    if null_only {
        let false_value = format!("{label_prefix}_false");
        abi::emit_branch_if_int_result_zero(emitter, &false_value);
        refuse_static(emitter, data, descriptor_offset, &prefix, "true");
        emitter.label(&false_value);
        refuse_static(emitter, data, descriptor_offset, &prefix, "false");
    } else {
        abi::emit_branch_if_int_result_zero(emitter, &accepted);
        refuse_static(emitter, data, descriptor_offset, &prefix, "true");
    }
    emitter.label(&accepted);
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
}

/// Branches on a runtime Mixed tag without assuming the target's result register.
fn branch_tag(emitter: &mut Emitter, register: &str, tag: elephc_memoir::ValueTag, label: &str) {
    // -- compare the unboxed tag with this literal guard arm --
    elephc_memoir::emit_compare_value_tag(emitter, register, tag);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("b.eq {label}"));                      // select the matching value category
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("je {label}"));                        // select the matching value category
        }
    }
}

/// Throws a descriptor-named argument `TypeError` for a statically known PHP type name.
///
/// Shared with the invoker's scalar-parameter guard: `prefix` is the message after the callee
/// name (`"(): Argument #1 ($s) must be of type string, "`).
pub(in crate::codegen) fn refuse_invoker_argument_static(
    emitter: &mut Emitter,
    data: &mut DataSection,
    descriptor_offset: Option<usize>,
    prefix: &str,
    type_name: &str,
) {
    let (label, len) = data.add_string(type_name.as_bytes());
    let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
    abi::emit_symbol_address(emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(emitter, len_reg, len as i64);
    refuse_invoker_argument_loaded(emitter, data, descriptor_offset, prefix);
}

/// Throws a descriptor-named argument `TypeError` for the type name in the string result
/// registers (see [`refuse_invoker_argument_static`]).
///
/// Without a descriptor offset, `prefix` already starts with the callee name.
pub(in crate::codegen) fn refuse_invoker_argument_loaded(
    emitter: &mut Emitter,
    data: &mut DataSection,
    descriptor_offset: Option<usize>,
    prefix: &str,
) {
    match descriptor_offset {
        Some(offset) => refuse_loaded_type(emitter, data, offset, prefix),
        None => {
            let (right_ptr, right_len) = super::runtime_class_messages::concat_right_operand_regs(emitter);
            let (given, given_len) = data.add_string(b" given");
            // -- message: prefix . type name . " given", persisted, then thrown --
            abi::emit_symbol_address(emitter, right_ptr, &given);
            abi::emit_load_int_immediate(emitter, right_len, given_len as i64);
            abi::emit_call_label(emitter, "__rt_concat");
            let (prefix_label, prefix_len) = data.add_string(prefix.as_bytes());
            elephc_memoir::strings::concat_owners::emit_prepend_static(
                emitter,
                &prefix_label,
                prefix_len,
                right_ptr,
                right_len,
            );
            abi::emit_call_label(emitter, "__rt_str_persist");
            throw_type_error(emitter);
        }
    }
}

/// Loads an object's runtime class name into the string result registers (`fallback` for an
/// id outside the class table) without a `FunctionContext`.
pub(in crate::codegen) fn emit_invoker_class_name_lookup(
    emitter: &mut Emitter,
    object_reg: &str,
    fallback: &(String, usize),
    fallback_label: &str,
    done_label: &str,
) {
    super::runtime_class_messages::emit_class_name_lookup(
        emitter, object_reg, fallback, fallback_label, done_label,
    );
}

/// Starts an argument error with a statically known PHP type name.
fn refuse_static(
    emitter: &mut Emitter,
    data: &mut DataSection,
    descriptor_offset: usize,
    prefix: &str,
    type_name: &str,
) {
    let (label, len) = data.add_string(type_name.as_bytes());
    let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
    abi::emit_symbol_address(emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(emitter, len_reg, len as i64);
    refuse_loaded_type(emitter, data, descriptor_offset, prefix);
}

/// Combines the runtime type, parameter identity, and descriptor name into an owned diagnostic.
fn refuse_loaded_type(
    emitter: &mut Emitter,
    data: &mut DataSection,
    descriptor_offset: usize,
    prefix: &str,
) {
    let (ptr, len) = abi::string_result_regs(emitter);
    let (right_ptr, right_len) = super::runtime_class_messages::concat_right_operand_regs(emitter);
    let (given, given_len) = data.add_string(b" given");
    abi::emit_symbol_address(emitter, right_ptr, &given);
    abi::emit_load_int_immediate(emitter, right_len, given_len as i64);
    abi::emit_call_label(emitter, "__rt_concat");

    let (prefix_label, prefix_len) = data.add_string(prefix.as_bytes());
    elephc_memoir::strings::concat_owners::emit_prepend_static(
        emitter,
        &prefix_label,
        prefix_len,
        right_ptr,
        right_len,
    );
    let (anonymous, anonymous_len) = data.add_string(b"{closure}");
    elephc_memoir::strings::concat_owners::emit_replace_temporary_result(
        emitter,
        |emitter| {
            abi::emit_reg_move(emitter, right_ptr, ptr);
            abi::emit_reg_move(emitter, right_len, len);
            let descriptor = abi::symbol_scratch_reg(emitter);
            abi::load_at_offset(emitter, descriptor, descriptor_offset);
            crate::codegen_support::callable_descriptor::emit_load_name_pair_from_descriptor(
                emitter, ptr, len, descriptor,
            );
            let fallback_ptr = abi::symbol_scratch_reg(emitter);
            let fallback_len = abi::secondary_scratch_reg(emitter);
            abi::emit_symbol_address(emitter, fallback_ptr, &anonymous);
            abi::emit_load_int_immediate(emitter, fallback_len, anonymous_len as i64);
            // -- anonymous descriptors still identify their closure in argument errors --
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction(&format!("cmp {len}, #0"));             // does the descriptor have a PHP name?
                    emitter.instruction(&format!(
                        "csel {ptr}, {fallback_ptr}, {ptr}, eq"
                    ));                                                         // select the closure name when absent
                    emitter.instruction(&format!(
                        "csel {len}, {fallback_len}, {len}, eq"
                    ));                                                         // select the matching byte length
                }
                Arch::X86_64 => {
                    emitter.instruction(&format!("test {len}, {len}"));         // does the descriptor have a PHP name?
                    emitter.instruction(&format!("cmovz {ptr}, {fallback_ptr}")); // select the closure name when absent
                    emitter.instruction(&format!("cmovz {len}, {fallback_len}")); // select the matching byte length
                }
            }
            abi::emit_call_label(emitter, "__rt_concat");
        }
    );
    abi::emit_call_label(emitter, "__rt_str_persist");
    throw_type_error(emitter);
}

/// Transfers the persisted diagnostic to a compact TypeError and the standard unwinder.
fn throw_type_error(emitter: &mut Emitter) {
    let (ptr, len) = abi::string_result_regs(emitter);
    abi::emit_push_reg_pair(emitter, ptr, len);
    // -- construct a managed Throwable while preserving the diagnostic --
    match emitter.target.arch {
        Arch::AArch64 => {
            throwable_storage::emit_allocate(emitter);
            abi::emit_load_symbol_to_reg(emitter, "x9", "_spl_type_error_class_id", 0);
            elephc_memoir::values::object_storage::emit_store_class_id(emitter, "x9", "x0");
            abi::emit_pop_reg_pair(emitter, ptr, len);
            throwable_storage::emit_store_message_pair(emitter, "x0", "x1", "x2");
            throwable_storage::emit_default_fields(emitter, "x0");
            elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_publish(emitter, "x0");
            emitter.instruction("b __rt_throw_current");                        // unwind argument owners before the PHP catch
        }
        Arch::X86_64 => {
            throwable_storage::emit_allocate_cold(emitter, "eax");
            abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_type_error_class_id", 0);
            elephc_memoir::values::object_storage::emit_store_class_id(emitter, "r10", "rax");
            let diagnostic_ptr = abi::symbol_scratch_reg(emitter);
            let diagnostic_len = abi::secondary_scratch_reg(emitter);
            abi::emit_pop_reg_pair(emitter, diagnostic_ptr, diagnostic_len);
            throwable_storage::emit_message_pair(emitter, diagnostic_ptr, diagnostic_len);
            throwable_storage::emit_default_fields(emitter, "rax");
            elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_publish(emitter, "rax");
            emitter.instruction("jmp __rt_throw_current");                      // unwind argument owners before the PHP catch
        }
    }
}

/// Label of the module helper every descriptor invoker jumps to for a refused scalar argument.
///
/// Contract: the boxed argument pointer in the integer result register, the message prefix
/// pointer and length in the second and third integer argument registers, and the descriptor
/// pointer in the fourth (zero when the prefix already starts with the callee name). The helper
/// never returns: it builds PHP's `TypeError` and unwinds through `__rt_throw_current`.
pub(in crate::codegen) const INVOKER_REFUSE_ARGUMENT_HELPER: &str = "__elephc_invoker_refuse_argument";

/// Emits, once per module, the refusal every guarded invoker parameter shares.
///
/// The type-name ladder, the `" given"` / prefix / descriptor-name concatenations and the
/// `TypeError` construction used to be written out for every scalar parameter of every invoker
/// (about 700 lines each, 30% of an eval program's assembly). They depend only on the refused
/// value and on three operands the invoker passes, so one routine serves them all.
pub(in crate::codegen) fn emit_invoker_refuse_argument_helper(ctx: &mut FunctionContext<'_>) {
    if ctx.shared.invoker_refuse_argument_helper {
        return;
    }
    ctx.shared.invoker_refuse_argument_helper = true;
    let boolean = ctx.next_label("invoker_refuse_bool");
    let object = ctx.next_label("invoker_refuse_object");
    let falsy = ctx.next_label("invoker_refuse_false");
    let named = ctx.next_label("invoker_refuse_named");
    let finish = ctx.next_label("invoker_refuse_finish");
    let fallback_label = ctx.next_label("invoker_refuse_object_fallback");
    let done_label = ctx.next_label("invoker_refuse_object_done");
    let arms = super::objects::RUNTIME_TAGS
        .iter()
        .filter(|(tag, _)| *tag != super::objects::BOOL_TAG && *tag != super::objects::OBJECT_TAG)
        .map(|(tag, name)| (*tag, *name, ctx.next_label("invoker_refuse_tag")))
        .collect::<Vec<_>>();
    let scope = ctx.emitter.begin_out_of_line();
    let emitter = &mut *ctx.emitter;
    let data = &mut *ctx.data;
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    let payload = crate::codegen_support::mixed_unbox_payload_reg(target);
    let (prefix_ptr, prefix_len, descriptor_arg) = (
        abi::int_arg_reg_name(target, 1),
        abi::int_arg_reg_name(target, 2),
        abi::int_arg_reg_name(target, 3),
    );
    let (ptr, len) = abi::string_result_regs(emitter);
    let (right_ptr, right_len) = super::runtime_class_messages::concat_right_operand_regs(emitter);
    emitter.blank();
    emitter.comment("invoker scalar argument refusal");
    emitter.raw(".align 2");
    emitter.label_global(INVOKER_REFUSE_ARGUMENT_HELPER);
    // -- keep the message operands across the unbox call: prefix pair above descriptor pair --
    abi::emit_push_reg_pair(emitter, prefix_ptr, prefix_len);
    abi::emit_push_reg_pair(emitter, descriptor_arg, descriptor_arg);
    // -- dispatch on the refused value's tag to PHP's type name --
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    branch_tag(emitter, result, i64::from(super::objects::BOOL_TAG), &boolean);
    branch_tag(emitter, result, i64::from(super::objects::OBJECT_TAG), &object);
    for (tag, _, label) in &arms {
        branch_tag(emitter, result, i64::from(*tag), label);
    }
    load_type_name(emitter, data, "mixed");
    abi::emit_jump(emitter, &named);
    for (_, name, label) in &arms {
        emitter.label(label);
        load_type_name(emitter, data, name);
        abi::emit_jump(emitter, &named);
    }
    // -- an object is named by its runtime class --
    emitter.label(&object);
    let fallback = data.add_string(b"object");
    super::runtime_class_messages::emit_class_name_lookup(
        emitter, payload, &fallback, &fallback_label, &done_label,
    );
    abi::emit_jump(emitter, &named);
    // -- a boolean is named by its value --
    emitter.label(&boolean);
    abi::emit_reg_move(emitter, result, payload);
    abi::emit_branch_if_int_result_zero(emitter, &falsy);
    load_type_name(emitter, data, "true");
    abi::emit_jump(emitter, &named);
    emitter.label(&falsy);
    load_type_name(emitter, data, "false");
    // -- message: [descriptor name] . prefix . type name . " given" --
    emitter.label(&named);
    let (given, given_len) = data.add_string(b" given");
    abi::emit_symbol_address(emitter, right_ptr, &given);
    abi::emit_load_int_immediate(emitter, right_len, given_len as i64);
    abi::emit_call_label(emitter, "__rt_concat");
    abi::emit_reg_move(emitter, right_ptr, ptr);
    abi::emit_reg_move(emitter, right_len, len);
    abi::emit_load_temporary_stack_slot(emitter, ptr, 16);
    abi::emit_load_temporary_stack_slot(emitter, len, 24);
    abi::emit_call_label(emitter, "__rt_concat");
    let descriptor = abi::symbol_scratch_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, descriptor, 0);
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz {descriptor}, {finish}"));        // a static callee name is already in the prefix
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {descriptor}, {descriptor}"));   // does the descriptor name the callee?
            emitter.instruction(&format!("jz {finish}"));                       // a static callee name is already in the prefix
        }
    }
    abi::emit_reg_move(emitter, right_ptr, ptr);
    abi::emit_reg_move(emitter, right_len, len);
    abi::emit_load_from_address(
        emitter, ptr, descriptor,
        crate::codegen_support::callable_descriptor::CALLABLE_DESC_NAME_OFFSET,
    );
    abi::emit_load_from_address(
        emitter, len, descriptor,
        crate::codegen_support::callable_descriptor::CALLABLE_DESC_NAME_LENGTH_OFFSET,
    );
    let (anonymous, anonymous_len) = data.add_string(b"{closure}");
    elephc_memoir::strings::concat_owners::emit_replace_temporary_result(emitter, |emitter| {
        abi::emit_reg_move(emitter, right_ptr, ptr);
        abi::emit_reg_move(emitter, right_len, len);
        crate::codegen_support::callable_descriptor::emit_load_name_pair_from_descriptor(
            emitter, ptr, len, descriptor,
        );
        let fallback_ptr = abi::symbol_scratch_reg(emitter);
        let fallback_len = abi::secondary_scratch_reg(emitter);
        abi::emit_symbol_address(emitter, fallback_ptr, &anonymous);
        abi::emit_load_int_immediate(emitter, fallback_len, anonymous_len as i64);
        // -- anonymous descriptors still identify their closure in argument errors --
        match target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cmp {len}, #0"));                 // does the descriptor have a PHP name?
                emitter.instruction(&format!(
                    "csel {ptr}, {fallback_ptr}, {ptr}, eq"
                ));                                                             // select the closure name when absent
                emitter.instruction(&format!(
                    "csel {len}, {fallback_len}, {len}, eq"
                ));                                                             // select the matching byte length
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("test {len}, {len}"));             // does the descriptor have a PHP name?
                emitter.instruction(&format!("cmovz {ptr}, {fallback_ptr}"));   // select the closure name when absent
                emitter.instruction(&format!("cmovz {len}, {fallback_len}"));   // select the matching byte length
            }
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {len}, {len}"));                 // does the descriptor have a PHP name?
            emitter.instruction(&format!("cmovz {ptr}, {fallback_ptr}"));       // select the closure name when absent
            emitter.instruction(&format!("cmovz {len}, {fallback_len}"));       // select the matching byte length
        }
    }
    abi::emit_call_label(emitter, "__rt_concat");
    emitter.label(&finish);
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::emit_release_temporary_stack(emitter, 32);
    throw_type_error(emitter);
    ctx.emitter.end_out_of_line(scope);
}

/// Loads a static PHP type name into the string result registers.
fn load_type_name(emitter: &mut Emitter, data: &mut DataSection, name: &str) {
    let (label, len) = data.add_string(name.as_bytes());
    let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
    abi::emit_symbol_address(emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(emitter, len_reg, len as i64);
}
