//! Purpose:
//! Emits the shared descriptor-invoker arity diagnostic helper.
//!
//! Called from:
//! - `crate::codegen::runtime_callable_invoker` when an indexed or associative argument
//!   container reaches a builtin descriptor with a missing or surplus argument.
//!
//! Key details:
//! - Non-builtin descriptors keep the generic invoker error message; builtin descriptors
//!   reproduce php-src's `<name>() expects ... N argument(s), G given` ArgumentCountError.
//! - The message is composed once in a module-level helper so every signature-specific invoker
//!   only emits a descriptor-kind branch and the call.

use super::*;
use crate::codegen_support::callable_descriptor::{
    CALLABLE_DESC_KIND_BUILTIN, CALLABLE_DESC_KIND_MASK,
};
use crate::codegen_support::sentinels::{
    emit_throwable_creation_line_from_call_site, x86_64_heap_kind_word,
};

/// Module label of the shared builtin-arity diagnostic helper.
pub(super) const ARITY_ERROR_HELPER: &str = "__elephc_invoker_arity_error";

/// Source of the actual argument count passed to a diagnosed invoker error.
#[derive(Clone, Copy)]
pub(super) enum GivenCount<'a> {
    /// The count is already materialized in a register (indexed containers).
    Register(&'a str),
    /// The hash header's first word holds the entry count (associative containers).
    Hash(&'a str),
}

/// Emits the missing-argument diagnostic for a descriptor invocation.
///
/// Builtin descriptors report php-src's builtin ArgumentCountError through the shared helper;
/// other descriptors keep the generic invoker message.
pub(super) fn emit_missing_argument_error(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    given: GivenCount<'_>,
    min: usize,
    max: Option<usize>,
) {
    let generic = ctx.next_label("invoker_arity_generic");
    emit_builtin_kind_branch(emitter, &generic);
    emit_given_count(emitter, given);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), min as i64);
    abi::emit_load_int_immediate(
        emitter,
        abi::int_arg_reg_name(emitter.target, 3),
        max.map_or(-1, |value| value as i64),
    );
    abi::emit_call_label(emitter, ARITY_ERROR_HELPER);
    emitter.label(&generic);
    super::emit_call_user_func_array_missing_arg_error(emitter, data);
}

/// Emits a builtin-only check that rejects surplus positional arguments.
///
/// User functions ignore surplus arguments in PHP, so a non-builtin descriptor skips the check.
pub(super) fn emit_builtin_max_arity_check(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    given: GivenCount<'_>,
    min: usize,
    max: usize,
) {
    let skip = ctx.next_label("invoker_arity_max_ok");
    emit_builtin_kind_branch(emitter, &skip);
    emit_given_count(emitter, given);
    let arg3 = abi::int_arg_reg_name(emitter.target, 3);
    abi::emit_load_int_immediate(emitter, arg3, max as i64);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x1, x3");                                  // is the supplied count within the declared maximum?
            emitter.instruction(&format!("b.ls {skip}"));                       // surplus arguments are legal for non-builtins only
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rsi, rcx");                                // is the supplied count within the declared maximum?
            emitter.instruction(&format!("jbe {skip}"));                        // surplus arguments are legal for non-builtins only
        }
    }
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), min as i64);
    abi::emit_call_label(emitter, ARITY_ERROR_HELPER);
    emitter.label(&skip);
}

/// Loads the descriptor pointer into the first argument register and branches unless it is a
/// builtin descriptor.
fn emit_builtin_kind_branch(emitter: &mut Emitter, skip_label: &str) {
    let descriptor_arg = abi::int_arg_reg_name(emitter.target, 0);
    let mask = CALLABLE_DESC_KIND_MASK;
    let builtin = CALLABLE_DESC_KIND_BUILTIN;
    abi::load_at_offset(emitter, descriptor_arg, super::INVOKER_DESCRIPTOR_OFFSET);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x0]");                                // read the descriptor kind word
            emitter.instruction(&format!("and x9, x9, #{mask}"));               // isolate the descriptor kind bits
            emitter.instruction(&format!("cmp x9, #{builtin}"));                // is this a registry builtin descriptor?
            emitter.instruction(&format!("b.ne {skip_label}"));                 // leave non-builtins to their existing generic error
        }
        Arch::X86_64 => {
            emitter.instruction("mov r11, QWORD PTR [rdi]");                    // read the descriptor kind word
            emitter.instruction(&format!("and r11, {mask}"));                   // isolate the descriptor kind bits
            emitter.instruction(&format!("cmp r11, {builtin}"));                // is this a registry builtin descriptor?
            emitter.instruction(&format!("jne {skip_label}"));                  // leave non-builtins to their existing generic error
        }
    }
}

/// Loads the supplied argument count into the helper's second argument register.
fn emit_given_count(emitter: &mut Emitter, given: GivenCount<'_>) {
    let arg = abi::int_arg_reg_name(emitter.target, 1);
    match given {
        GivenCount::Register(register) => {
            if register != arg {
                abi::emit_reg_move(emitter, arg, register);
            }
        }
        GivenCount::Hash(hash_register) => {
            abi::emit_load_from_address(emitter, arg, hash_register, 0);
        }
    }
}

/// Emits the module-shared builtin arity error helper once.
pub(super) fn ensure_invoker_arity_error_helper(emitter: &mut Emitter, data: &mut DataSection) {
    if !data.claim_shared_helper(ARITY_ERROR_HELPER) {
        return;
    }
    let scope = emitter.begin_out_of_line();
    emitter.blank();
    emitter.comment("shared invoker builtin arity ArgumentCountError");
    emitter.raw(".align 2");
    emitter.label_global(ARITY_ERROR_HELPER);
    match emitter.target.arch {
        Arch::AArch64 => emit_arity_error_helper_aarch64(emitter, data),
        Arch::X86_64 => emit_arity_error_helper_x86_64(emitter, data),
    }
    emitter.end_out_of_line(scope);
}

/// Emits the AArch64 builtin arity error helper.
///
/// Inputs: `x0` descriptor, `x1` supplied count, `x2` minimum, `x3` maximum (-1 when variadic).
fn emit_arity_error_helper_aarch64(emitter: &mut Emitter, data: &mut DataSection) {
    let expects = data.add_string(b"() expects ");
    let exactly = data.add_string(b"exactly");
    let at_least = data.add_string(b"at least");
    let at_most = data.add_string(b"at most");
    let singular = data.add_string(b"argument");
    let plural = data.add_string(b"arguments");
    let space = data.add_string(b" ");
    let comma = data.add_string(b", ");
    let given_suffix = data.add_string(b" given");

    emitter.instruction("sub sp, sp, #96");                                     // reserve message, inputs, relation, bound, and old-pointer slots
    emitter.instruction("stp x29, x30, [sp, #80]");                             // preserve the caller frame and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #16]");                                   // stash the descriptor pointer across concatenations
    emitter.instruction("str x1, [sp, #24]");                                   // stash the supplied argument count
    emitter.instruction("str x2, [sp, #32]");                                   // stash the minimum required count
    emitter.instruction("str x3, [sp, #40]");                                   // stash the maximum count
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the descriptor pointer
    emitter.instruction("ldr x1, [x9, #16]");                                   // load the descriptor name pointer
    emitter.instruction("ldr x2, [x9, #24]");                                   // load the descriptor name length
    emitter.instruction("stp x1, x2, [sp, #0]");                                // seed the message with the callable name

    // -- choose the relation and numeric bound from the supplied count and arity limits --
    emitter.instruction("ldr x4, [sp, #24]");                                   // load the supplied count
    emitter.instruction("ldr x5, [sp, #32]");                                   // load the minimum
    emitter.instruction("ldr x6, [sp, #40]");                                   // load the maximum
    emitter.instruction("cmn x6, #1");                                          // is the maximum the variadic sentinel (-1)?
    emitter.instruction("b.eq __elephc_invoker_arity_at_least");                // variadic arity reports at least the minimum
    emitter.instruction("cmp x5, x6");                                          // is the arity fixed to one count?
    emitter.instruction("b.eq __elephc_invoker_arity_exactly");                 // fixed arity always reports "exactly"
    emitter.instruction("cmp x4, x5");                                          // did too few arguments trigger the error?
    emitter.instruction("b.lt __elephc_invoker_arity_at_least");                // fewer than required reports "at least"
    emitter.instruction("mov x7, x6");                                          // too many arguments report the maximum bound
    abi::emit_symbol_address(emitter, "x1", &at_most.0);                        // select the "at most" relation text
    emitter.instruction(&format!("mov x2, #{}", at_most.1));                    // load its byte length
    emitter.instruction("b __elephc_invoker_arity_relation_ready");             // share relation storage setup
    emitter.label("__elephc_invoker_arity_exactly");
    emitter.instruction("mov x7, x5");                                          // fixed arity reports the only accepted count
    abi::emit_symbol_address(emitter, "x1", &exactly.0);                        // select the "exactly" relation text
    emitter.instruction(&format!("mov x2, #{}", exactly.1));                    // load its byte length
    emitter.instruction("b __elephc_invoker_arity_relation_ready");             // share relation storage setup
    emitter.label("__elephc_invoker_arity_at_least");
    emitter.instruction("mov x7, x5");                                          // missing arguments report the required minimum
    abi::emit_symbol_address(emitter, "x1", &at_least.0);                       // select the "at least" relation text
    emitter.instruction(&format!("mov x2, #{}", at_least.1));                   // load its byte length
    emitter.label("__elephc_invoker_arity_relation_ready");
    emitter.instruction("str x1, [sp, #48]");                                   // stash the relation pointer
    emitter.instruction("str x2, [sp, #56]");                                   // stash the relation length
    emitter.instruction("str x7, [sp, #64]");                                   // stash the selected bound

    // -- append the static pieces and numeric fields into one message --
    emit_append_static_aarch64(emitter, &expects);
    emit_append_slot_pair_aarch64(emitter);
    emit_append_static_aarch64(emitter, &space);
    emit_append_number_aarch64(emitter, 64);
    emit_append_static_aarch64(emitter, &space);
    emit_bound_noun_aarch64(emitter, &plural, &singular);
    emit_append_slot_pair_aarch64(emitter);
    emit_append_static_aarch64(emitter, &comma);
    emit_append_number_aarch64(emitter, 24);
    emit_append_static_aarch64(emitter, &given_suffix);
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // load the composed message pair
    emitter.instruction("bl __rt_str_persist");                                 // give the Throwable stable message ownership
    emitter.instruction("stp x1, x2, [sp, #0]");                                // retain the persisted message pair

    // -- build and publish the ArgumentCountError --
    emitter.instruction("mov x0, #56");                                         // canonical Throwable payload size
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the Error object payload
    emitter.instruction("mov x9, #6");                                          // heap kind 6 identifies a throwable object
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp the allocation as a runtime object
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the Error to its PHP object handle
    abi::emit_load_symbol_to_reg(emitter, "x9", "_spl_argument_count_error_class_id", 0);
    emitter.instruction("str x9, [x0]");                                        // stamp the per-program ArgumentCountError class id
    emitter.instruction("ldp x10, x11, [sp, #0]");                              // recover the persisted message pair
    emitter.instruction("str x10, [x0, #8]");                                   // message pointer
    emitter.instruction("str x11, [x0, #16]");                                  // message byte length
    emitter.instruction("str xzr, [x0, #24]");                                  // code = 0
    emit_throwable_creation_line_from_call_site(emitter, "x0");
    emitter.instruction("str xzr, [x0, #40]");                                  // previous = null
    abi::emit_store_reg_to_symbol(emitter, "x0", "_exc_value", 0);              // publish the Throwable for the unwinder
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame
    emitter.instruction("b __rt_throw_current");                                // unwind, or report the uncaught error like PHP
}

/// Appends one static byte fragment to the AArch64 helper's message pair.
fn emit_append_static_aarch64(emitter: &mut Emitter, fragment: &(String, usize)) {
    emitter.instruction("ldr x1, [sp, #0]");                                    // concat left operand pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // concat left operand length
    emitter.instruction("ldr x9, [sp, #0]");                                    // capture the old message pointer for release
    emitter.instruction("str x9, [sp, #72]");                                   // stash the old pointer across concat
    abi::emit_symbol_address(emitter, "x3", &fragment.0);                       // concat right operand pointer
    emitter.instruction(&format!("mov x4, #{}", fragment.1));                   // concat right operand length
    emitter.instruction("bl __rt_concat");                                      // append the static fragment
    emitter.instruction("stp x1, x2, [sp, #0]");                                // store the new message pair
    emitter.instruction("ldr x0, [sp, #72]");                                   // select the superseded message owner
    emitter.instruction("bl __rt_heap_free_safe");                              // release it without touching shared scratch
}

/// Appends the helper relation/noun pair stored at `[sp, #48]`.
fn emit_append_slot_pair_aarch64(emitter: &mut Emitter) {
    emitter.instruction("ldr x1, [sp, #0]");                                    // concat left operand pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // concat left operand length
    emitter.instruction("ldr x9, [sp, #0]");                                    // capture the old message pointer for release
    emitter.instruction("str x9, [sp, #72]");                                   // stash the old pointer across concat
    emitter.instruction("ldr x3, [sp, #48]");                                   // concat right operand pointer
    emitter.instruction("ldr x4, [sp, #56]");                                   // concat right operand length
    emitter.instruction("bl __rt_concat");                                      // append the selected word
    emitter.instruction("stp x1, x2, [sp, #0]");                                // store the new message pair
    emitter.instruction("ldr x0, [sp, #72]");                                   // select the superseded message owner
    emitter.instruction("bl __rt_heap_free_safe");                              // release it without touching shared scratch
}

/// Appends one decimal integer from `slot` to the AArch64 helper's message pair.
fn emit_append_number_aarch64(emitter: &mut Emitter, slot: usize) {
    emitter.instruction(&format!("ldr x0, [sp, #{slot}]"));                     // load the number to format
    emitter.instruction("bl __rt_itoa");                                        // format the number as decimal digits
    emitter.instruction("mov x3, x1");                                          // move the digit pointer to concat right pointer
    emitter.instruction("mov x4, x2");                                          // move the digit length to concat right length
    emitter.instruction("ldr x1, [sp, #0]");                                    // concat left operand pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // concat left operand length
    emitter.instruction("ldr x9, [sp, #0]");                                    // capture the old message pointer for release
    emitter.instruction("str x9, [sp, #72]");                                   // stash the old pointer across concat
    emitter.instruction("bl __rt_concat");                                      // append the formatted number
    emitter.instruction("stp x1, x2, [sp, #0]");                                // store the new message pair
    emitter.instruction("ldr x0, [sp, #72]");                                   // select the superseded message owner
    emitter.instruction("bl __rt_heap_free_safe");                              // release it without touching shared scratch
}

/// Selects the singular or plural argument noun for the AArch64 helper.
fn emit_bound_noun_aarch64(
    emitter: &mut Emitter,
    plural: &(String, usize),
    singular: &(String, usize),
) {
    emitter.instruction("ldr x9, [sp, #64]");                                   // load the selected argument bound
    emitter.instruction("cmp x9, #1");                                          // does the bound name exactly one argument?
    emitter.instruction("b.eq __elephc_invoker_arity_singular");                // singular wording for bound one
    abi::emit_symbol_address(emitter, "x10", &plural.0);                        // select the plural noun text
    emitter.instruction(&format!("mov x11, #{}", plural.1));                    // load its byte length
    emitter.instruction("b __elephc_invoker_arity_noun_ready");                 // share noun slot storage
    emitter.label("__elephc_invoker_arity_singular");
    abi::emit_symbol_address(emitter, "x10", &singular.0);                      // select the singular noun text
    emitter.instruction(&format!("mov x11, #{}", singular.1));                  // load its byte length
    emitter.label("__elephc_invoker_arity_noun_ready");
    emitter.instruction("str x10, [sp, #48]");                                  // stash the selected noun pointer
    emitter.instruction("str x11, [sp, #56]");                                  // stash the selected noun length
}

/// Emits the x86_64 builtin arity error helper.
///
/// Inputs: `rdi` descriptor, `rsi` supplied count, `rdx` minimum, `rcx` maximum (-1 when variadic).
fn emit_arity_error_helper_x86_64(emitter: &mut Emitter, data: &mut DataSection) {
    let expects = data.add_string(b"() expects ");
    let exactly = data.add_string(b"exactly");
    let at_least = data.add_string(b"at least");
    let at_most = data.add_string(b"at most");
    let singular = data.add_string(b"argument");
    let plural = data.add_string(b"arguments");
    let space = data.add_string(b" ");
    let comma = data.add_string(b", ");
    let given_suffix = data.add_string(b" given");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable helper frame base
    emitter.instruction("sub rsp, 96");                                         // reserve message, inputs, relation, bound, and old-pointer slots
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // stash the descriptor pointer across concatenations
    emitter.instruction("mov QWORD PTR [rbp - 32], rsi");                       // stash the supplied argument count
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // stash the minimum required count
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // stash the maximum count
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload the descriptor pointer
    emitter.instruction("mov rax, QWORD PTR [r11 + 16]");                       // load the descriptor name pointer
    emitter.instruction("mov rdx, QWORD PTR [r11 + 24]");                       // load the descriptor name length
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // seed the message pointer with the callable name
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // seed the message length with the callable name

    // -- choose the relation and numeric bound from the supplied count and arity limits --
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // load the supplied count
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // load the minimum
    emitter.instruction("mov r11, QWORD PTR [rbp - 48]");                       // load the maximum
    emitter.instruction("cmp r11, -1");                                         // is the maximum the variadic sentinel (-1)?
    emitter.instruction("je __elephc_invoker_arity_at_least_x86");              // variadic arity reports at least the minimum
    emitter.instruction("cmp r10, r11");                                        // is the arity fixed to one count?
    emitter.instruction("je __elephc_invoker_arity_exactly_x86");               // fixed arity always reports "exactly"
    emitter.instruction("cmp rax, r10");                                        // did too few arguments trigger the error?
    emitter.instruction("jl __elephc_invoker_arity_at_least_x86");              // fewer than required reports "at least"
    emitter.instruction("mov rcx, r11");                                        // too many arguments report the maximum bound
    abi::emit_symbol_address(emitter, "rax", &at_most.0);                       // select the "at most" relation text
    abi::emit_load_int_immediate(emitter, "rdx", at_most.1 as i64);             // load its byte length
    emitter.instruction("jmp __elephc_invoker_arity_relation_ready_x86");       // share relation storage setup
    emitter.label("__elephc_invoker_arity_exactly_x86");
    emitter.instruction("mov rcx, r10");                                        // fixed arity reports the only accepted count
    abi::emit_symbol_address(emitter, "rax", &exactly.0);                       // select the "exactly" relation text
    abi::emit_load_int_immediate(emitter, "rdx", exactly.1 as i64);             // load its byte length
    emitter.instruction("jmp __elephc_invoker_arity_relation_ready_x86");       // share relation storage setup
    emitter.label("__elephc_invoker_arity_at_least_x86");
    emitter.instruction("mov rcx, r10");                                        // missing arguments report the required minimum
    abi::emit_symbol_address(emitter, "rax", &at_least.0);                      // select the "at least" relation text
    abi::emit_load_int_immediate(emitter, "rdx", at_least.1 as i64);            // load its byte length
    emitter.label("__elephc_invoker_arity_relation_ready_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // stash the relation pointer
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // stash the relation length
    emitter.instruction("mov QWORD PTR [rbp - 72], rcx");                       // stash the selected bound

    // -- append the static pieces and numeric fields into one message --
    emit_append_static_x86_64(emitter, &expects);
    emit_append_slot_pair_x86_64(emitter);
    emit_append_static_x86_64(emitter, &space);
    emit_append_number_x86_64(emitter, 72);
    emit_append_static_x86_64(emitter, &space);
    emit_bound_noun_x86_64(emitter, &plural, &singular);
    emit_append_slot_pair_x86_64(emitter);
    emit_append_static_x86_64(emitter, &comma);
    emit_append_number_x86_64(emitter, 32);
    emit_append_static_x86_64(emitter, &given_suffix);
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // load the composed message pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // load the composed message length
    abi::emit_call_label(emitter, "__rt_str_persist");                          // give the Throwable stable message ownership
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // retain the persisted message pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // retain the persisted message length

    // -- build and publish the ArgumentCountError --
    emitter.instruction("mov rax, 56");                                         // canonical Throwable payload size
    abi::emit_call_label(emitter, "__rt_heap_alloc");                           // allocate the Error object payload (rax = payload)
    emitter.instruction(&format!("mov r10, 0x{:x}", x86_64_heap_kind_word(6))); // magic + kind 6 identifies a throwable object
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the uniform heap header
    abi::emit_call_label(emitter, "__rt_object_handle_acquire");                // bind the Error to its PHP object handle
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_argument_count_error_class_id", 0);
    emitter.instruction("mov QWORD PTR [rax], r10");                            // stamp the per-program ArgumentCountError class id
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // recover the persisted message pointer
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // recover the persisted message length
    emitter.instruction("mov QWORD PTR [rax + 8], r10");                        // message pointer
    emitter.instruction("mov QWORD PTR [rax + 16], r11");                       // message byte length
    emitter.instruction("mov QWORD PTR [rax + 24], 0");                         // code = 0
    emit_throwable_creation_line_from_call_site(emitter, "rax");
    emitter.instruction("mov QWORD PTR [rax + 40], 0");                         // previous = null
    abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);             // publish the Throwable for the unwinder
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_throw_current");                              // unwind, or report the uncaught error like PHP
}

/// Appends one static byte fragment to the x86_64 helper's message pair.
fn emit_append_static_x86_64(emitter: &mut Emitter, fragment: &(String, usize)) {
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // concat left operand pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // concat left operand length
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // capture the old message pointer for release
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // stash the old pointer across concat
    abi::emit_symbol_address(emitter, "rdi", &fragment.0);                      // concat right operand pointer
    abi::emit_load_int_immediate(emitter, "rsi", fragment.1 as i64);            // concat right operand length
    abi::emit_call_label(emitter, "__rt_concat");                               // append the static fragment
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // store the new message pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // store the new message length
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // select the superseded message owner
    abi::emit_call_label(emitter, "__rt_heap_free_safe");                       // release it without touching shared scratch
}

/// Appends the helper relation/noun pair stored at `[rbp - 56]`.
fn emit_append_slot_pair_x86_64(emitter: &mut Emitter) {
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // concat left operand pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // concat left operand length
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // capture the old message pointer for release
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // stash the old pointer across concat
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // concat right operand pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");                       // concat right operand length
    abi::emit_call_label(emitter, "__rt_concat");                               // append the selected word
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // store the new message pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // store the new message length
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // select the superseded message owner
    abi::emit_call_label(emitter, "__rt_heap_free_safe");                       // release it without touching shared scratch
}

/// Appends one decimal integer from `slot` (rbp-relative) to the x86_64 helper's message pair.
fn emit_append_number_x86_64(emitter: &mut Emitter, slot: usize) {
    emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {slot}]"));         // load the number to format
    abi::emit_call_label(emitter, "__rt_itoa");                                 // format the number as decimal digits
    emitter.instruction("mov rdi, rax");                                        // move the digit pointer to concat right pointer
    emitter.instruction("mov rsi, rdx");                                        // move the digit length to concat right length
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // concat left operand pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // concat left operand length
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // capture the old message pointer for release
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // stash the old pointer across concat
    abi::emit_call_label(emitter, "__rt_concat");                               // append the formatted number
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // store the new message pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // store the new message length
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // select the superseded message owner
    abi::emit_call_label(emitter, "__rt_heap_free_safe");                       // release it without touching shared scratch
}

/// Selects the singular or plural argument noun for the x86_64 helper.
fn emit_bound_noun_x86_64(
    emitter: &mut Emitter,
    plural: &(String, usize),
    singular: &(String, usize),
) {
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // load the selected argument bound
    emitter.instruction("cmp rax, 1");                                          // does the bound name exactly one argument?
    emitter.instruction("je __elephc_invoker_arity_singular_x86");              // singular wording for bound one
    abi::emit_symbol_address(emitter, "r10", &plural.0);                        // select the plural noun text
    abi::emit_load_int_immediate(emitter, "r11", plural.1 as i64);              // load its byte length
    emitter.instruction("jmp __elephc_invoker_arity_noun_ready_x86");           // share noun slot storage
    emitter.label("__elephc_invoker_arity_singular_x86");
    abi::emit_symbol_address(emitter, "r10", &singular.0);                      // select the singular noun text
    abi::emit_load_int_immediate(emitter, "r11", singular.1 as i64);            // load its byte length
    emitter.label("__elephc_invoker_arity_noun_ready_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // stash the selected noun pointer
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // stash the selected noun length
}
