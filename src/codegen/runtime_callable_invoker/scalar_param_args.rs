//! Purpose:
//! Checks a boxed argument a descriptor invoker binds to a declared non-nullable `int`, `float`,
//! `string` or `bool` parameter, raising PHP's `TypeError` instead of applying the lenient cast
//! the invoker would otherwise use (`null` to `""`, `"12abc"` to `12`, an array to `1`).
//!
//! Called from:
//! - `owned_value_args::coerce()`, for the parameter `InvokerEmitContext::select_literal_parameter`
//!   selected, when the source is a boxed `mixed`/union value.
//!
//! Key details:
//! - Calls through a callable value (`call_user_func*()`, a callable held in a variable, a
//!   callback a builtin such as `array_map()` invokes) bind their arguments here. Invoker bodies
//!   are shared per signature, so the callee name comes from the descriptor, like the literal
//!   parameter guard's. The refusal routine appends PHP's "called in F on line N" when the
//!   invocation profile says the program's source makes the call; a callback a builtin invokes
//!   has no such suffix.
//! - Strictness follows the invocation profile word the caller passed: `-2` (strict global) and
//!   `-id-3` (strict class scope) select `strict_types=1`.
//! - `string`/`bool` leave the borrowed argument in the result register for the ordinary cast
//!   that follows. `int`/`float` call the module helpers `scalar_param_guard` emits with a
//!   `FunctionContext` (numeric strings, the precision deprecation, the range refusal) and leave
//!   the converted value instead.
//! - The argument is borrowed from the container; a refusal leaves every owner to the invoker's
//!   escape path, as the literal parameter guard does.

use super::*;
use crate::codegen::lower_inst::{
    invoker_numeric_status_reg, INVOKER_FLOAT_PARAM_HELPER, INVOKER_INT_PARAM_HELPER,
    INVOKER_REFUSE_ARGUMENT_HELPER,
};

/// Module facts the invoker needs to check scalar parameters.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::codegen) struct InvokerScalarGuards {
    /// `Stringable`'s metadata id and kind for `__rt_mixed_instanceof`, when the program has it.
    pub(in crate::codegen) stringable: Option<(u64, i64)>,
    /// Whether the program links the eval bridge: an `eval()`-declared class backs its objects
    /// with a native `stdClass`, so only the bridge knows it implements `Stringable`.
    pub(in crate::codegen) eval_bridge: bool,
    /// The callee name for the message when the descriptor's own name is not PHP's (a
    /// closure's `{closure:file:line}`); `None` reads the descriptor name at run time.
    pub(in crate::codegen) callee: Option<String>,
    /// The callee is a method of an internal `ext/uri` class: coercive callers bind as before
    /// (PHP coerces `null` with a deprecation) and only `strict_types=1` callers are checked.
    pub(in crate::codegen) strict_only: bool,
    /// The callee is a method of a class PHP implements internally: its `TypeError` ends at
    /// "given", without the caller's location.
    pub(in crate::codegen) internal_callee: bool,
    /// The class declaring a callee with bound parameters: a `callable` argument may name the
    /// methods only that class can call.
    pub(in crate::codegen) callable_scope: Option<String>,
    /// The parameters bound through the shared routine (every checked declared type but one
    /// plain scalar), by parameter index; the variadic's entry binds each of its elements.
    pub(in crate::codegen) bindings: Vec<Option<super::BoundParameter>>,
}

/// The parameter whose boxed argument is checked, selected per container entry.
#[derive(Clone, Debug)]
pub(super) struct ScalarParameter {
    pub(super) index: usize,
    pub(super) name: String,
    pub(super) declared: PhpType,
}

/// Returns the scalar parameter `index` a guarded invoker checks, if any.
pub(super) fn select(sig: &FunctionSig, index: usize) -> Option<ScalarParameter> {
    let declared = crate::types::param_binding::runtime_scalar_guard_param(sig, index)
        .filter(|declared| crate::types::param_binding::is_plain_scalar(declared))?;
    Some(ScalarParameter { index, name: sig.params[index].0.clone(), declared: declared.clone() })
}

/// Checks the borrowed boxed argument in the integer result register against `parameter`.
///
/// Returns the pushed type when the check also converted the value (`int`/`float`), or `None`
/// when the argument is left in place for the ordinary cast (`string`/`bool`).
pub(super) fn emit_guard(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    guards: &InvokerScalarGuards,
    parameter: &ScalarParameter,
) -> Option<PhpType> {
    // The internal URI methods declare no checked `int`/`float` parameter a program can reach;
    // such a parameter keeps the ordinary cast rather than a strict-only conversion path.
    if guards.strict_only && matches!(parameter.declared, PhpType::Int | PhpType::Float) {
        return None;
    }
    let result = abi::int_result_reg(emitter);
    let strict = ctx.next_label("scalar_param_strict");
    let accept = ctx.next_label("scalar_param_accept");
    let refuse = ctx.next_label("scalar_param_refuse");
    let scratch = abi::symbol_scratch_reg(emitter);
    // -- keep the borrowed argument cell and select the caller's strictness --
    abi::emit_push_reg(emitter, result);
    abi::load_at_offset(emitter, scratch, INVOKER_SCOPE_OFFSET);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("asr {scratch}, {scratch}, #2"));      // recover the weak/strict scope from the encoded profile
            emitter.instruction(&format!("cmn {scratch}, #2"));                 // strict callers pass -2 or -class_id-3
            emitter.instruction(&format!("b.le {strict}"));                     // a profile at or below -2 checks strictly
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("sar {scratch}, 2"));                  // recover the weak/strict scope from the encoded profile
            emitter.instruction(&format!("cmp {scratch}, -2"));                 // strict callers pass -2 or -class_id-3
            emitter.instruction(&format!("jle {strict}"));                      // a profile at or below -2 checks strictly
        }
    }
    let converted = match parameter.declared {
        PhpType::Int | PhpType::Float => {
            emit_numeric(emitter, parameter, &strict, &accept, &refuse);
            Some(parameter.declared.clone())
        }
        _ => {
            if guards.strict_only {
                // -- coercive caller of an internal method: bind as before --
                abi::emit_jump(emitter, &accept);
            }
            emit_string_or_bool(emitter, data, guards, parameter, &strict, &accept, &refuse);
            None
        }
    };
    emit_refusal(emitter, ctx, data, guards, parameter, &refuse);
    // -- accepted: drop the saved cell, keeping the converted value or the original argument --
    emitter.label(&accept);
    if converted.is_some() {
        abi::emit_release_temporary_stack(emitter, 16);
    } else {
        abi::emit_pop_reg(emitter, result);
    }
    converted
}

/// Emits the `int`/`float` checks: the coercive module helper, or the exact strict tags.
fn emit_numeric(
    emitter: &mut Emitter,
    parameter: &ScalarParameter,
    strict: &str,
    accept: &str,
    refuse: &str,
) {
    let result = abi::int_result_reg(emitter);
    let payload = crate::codegen_support::mixed_unbox_payload_reg(emitter.target);
    let float = parameter.declared == PhpType::Float;
    let status = invoker_numeric_status_reg(emitter.target.arch);
    // -- coercive: PHP's numeric binding rules, in the shared module helper --
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    abi::emit_call_label(emitter, if float { INVOKER_FLOAT_PARAM_HELPER } else { INVOKER_INT_PARAM_HELPER });
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbnz {status}, {refuse}"));           // the helper refused the value
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {status}, {status}"));           // did the helper refuse the value?
            emitter.instruction(&format!("jnz {refuse}"));                      // the helper refused the value
        }
    }
    abi::emit_jump(emitter, accept);
    // -- strict: only the declared tag binds, plus an int widened to float --
    emitter.label(strict);
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.target.arch {
        Arch::AArch64 => {
            if float {
                emitter.instruction("cmp x0, #2");                              // is the strict argument a float?
                emitter.instruction("b.ne 1f");                                 // otherwise only an int widens
                emitter.instruction(&format!("fmov d0, {payload}"));            // bind the float payload unchanged
                emitter.instruction(&format!("b {accept}"));                    // the float binds
                emitter.label("1");
                emitter.instruction("cmp x0, #0");                              // is the strict argument an int?
                emitter.instruction(&format!("b.ne {refuse}"));                 // every other tag is refused
                emitter.instruction(&format!("scvtf d0, {payload}"));           // widen the int to the float parameter
            } else {
                emitter.instruction("cmp x0, #0");                              // is the strict argument an int?
                emitter.instruction(&format!("b.ne {refuse}"));                 // every other tag is refused
                emitter.instruction(&format!("mov x0, {payload}"));             // bind the int payload
            }
        }
        Arch::X86_64 => {
            if float {
                emitter.instruction("cmp rax, 2");                              // is the strict argument a float?
                emitter.instruction("jne 1f");                                  // otherwise only an int widens
                emitter.instruction(&format!("movq xmm0, {payload}"));          // bind the float payload unchanged
                emitter.instruction(&format!("jmp {accept}"));                  // the float binds
                emitter.label("1");
                emitter.instruction("test rax, rax");                           // is the strict argument an int?
                emitter.instruction(&format!("jnz {refuse}"));                  // every other tag is refused
                emitter.instruction(&format!("cvtsi2sd xmm0, {payload}"));      // widen the int to the float parameter
            } else {
                emitter.instruction("test rax, rax");                           // is the strict argument an int?
                emitter.instruction(&format!("jnz {refuse}"));                  // every other tag is refused
                emitter.instruction(&format!("mov rax, {payload}"));            // bind the int payload
            }
        }
    }
    abi::emit_jump(emitter, accept);
}

/// Emits the `string`/`bool` checks: any scalar (and a `Stringable` for `string`) when
/// coercive, exactly the declared tag when strict.
fn emit_string_or_bool(
    emitter: &mut Emitter,
    data: &mut DataSection,
    guards: &InvokerScalarGuards,
    parameter: &ScalarParameter,
    strict: &str,
    accept: &str,
    refuse: &str,
) {
    let result = abi::int_result_reg(emitter);
    let string = parameter.declared == PhpType::Str;
    // -- coercive: every scalar binds --
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #3");                                  // tags 0..3 are int, string, float and bool
            emitter.instruction(&format!("b.ls {accept}"));                     // every scalar binds coercively
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, 3");                                  // tags 0..3 are int, string, float and bool
            emitter.instruction(&format!("jbe {accept}"));                      // every scalar binds coercively
        }
    }
    if string && (guards.stringable.is_some() || guards.eval_bridge) {
        // -- coercive string: a Stringable object binds too --
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction("cmp x0, #6");                              // is the argument an object?
                emitter.instruction(&format!("b.ne {refuse}"));                 // every other non-scalar is refused
            }
            Arch::X86_64 => {
                emitter.instruction("cmp rax, 6");                              // is the argument an object?
                emitter.instruction(&format!("jne {refuse}"));                  // every other non-scalar is refused
            }
        }
        if let Some((id, kind)) = guards.stringable {
            abi::emit_load_temporary_stack_slot(emitter, abi::int_arg_reg_name(emitter.target, 0), 0);
            abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), id as i64);
            abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), kind);
            abi::emit_call_label(emitter, "__rt_mixed_instanceof");
            emit_branch_if_result_nonzero(emitter, accept);
        }
        if guards.eval_bridge {
            // -- an eval()-declared class: ask the bridge, as the direct-call guard does --
            let (target, target_len) = data.add_string(b"Stringable");
            abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), 0);
            abi::emit_load_temporary_stack_slot(emitter, abi::int_arg_reg_name(emitter.target, 1), 0);
            abi::emit_symbol_address(emitter, abi::int_arg_reg_name(emitter.target, 2), &target);
            abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 3), target_len as i64);
            abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 4), 0);
            let symbol = emitter.target.extern_symbol("__elephc_eval_object_is_a");
            abi::emit_call_label(emitter, &symbol);
            emit_branch_if_result_nonzero(emitter, accept);
        }
    }
    abi::emit_jump(emitter, refuse);
    // -- strict: exactly the declared scalar --
    let tag = if string { 1 } else { 3 };
    emitter.label(strict);
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp x0, #{tag}"));                    // strict mode accepts only the declared scalar tag
            emitter.instruction(&format!("b.eq {accept}"));                     // the exact scalar binds
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp rax, {tag}"));                    // strict mode accepts only the declared scalar tag
            emitter.instruction(&format!("je {accept}"));                       // the exact scalar binds
        }
    }
    abi::emit_jump(emitter, refuse);
}

/// Hands the refused argument to the module's shared refusal routine, which names its type and
/// throws `TypeError` with the descriptor's callee name.
///
/// Only the message prefix (parameter position, name and declared type) is per parameter; the
/// tag ladder, class-name lookup, concatenations and exception construction are one routine
/// (`emit_invoker_refuse_argument_helper`), reached by a tail jump so the stack is exactly as
/// the inline sequence left it.
fn emit_refusal(
    emitter: &mut Emitter,
    ctx: &InvokerEmitContext,
    data: &mut DataSection,
    guards: &InvokerScalarGuards,
    parameter: &ScalarParameter,
    refuse: &str,
) {
    let prefix = format!(
        "{}(): Argument #{} (${}) must be of type {}, ",
        guards.callee.as_deref().unwrap_or(""),
        parameter.index + 1,
        parameter.name,
        crate::types::diagnostic_names::php_type_name(&parameter.declared),
    );
    let target = emitter.target;
    let (prefix_label, prefix_len) = data.add_string(prefix.as_bytes());
    // -- refused: the boxed argument, the message prefix and the descriptor go to the routine --
    emitter.label(refuse);
    abi::emit_load_temporary_stack_slot(emitter, abi::int_result_reg(emitter), 0);
    abi::emit_symbol_address(emitter, abi::int_arg_reg_name(target, 1), &prefix_label);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 2), prefix_len as i64);
    // A static callee name is already in the prefix; otherwise the descriptor supplies it.
    if guards.callee.is_none() {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 3), INVOKER_DESCRIPTOR_OFFSET);
    } else {
        abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 3), 0);
    }
    // The position is spelled in the prefix; only the caller-location switch remains.
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 4), 0);
    super::bound_param_args::emit_site_word(emitter, ctx, abi::int_arg_reg_name(target, 4));
    abi::emit_jump(emitter, INVOKER_REFUSE_ARGUMENT_HELPER);
}

/// Branches to `accept` when the integer result register holds a non-zero match.
fn emit_branch_if_result_nonzero(emitter: &mut Emitter, accept: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbnz x0, {accept}"));                 // a Stringable object binds to string
        }
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // did the Stringable match succeed?
            emitter.instruction(&format!("jnz {accept}"));                      // a Stringable object binds to string
        }
    }
}
