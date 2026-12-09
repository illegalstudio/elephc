//! Purpose:
//! Checks a boxed argument a descriptor invoker binds to a declared scalar parameter (including
//! nullable `?int`/`?float`/`?string`/`?bool` unions), raising PHP's `TypeError` instead of
//! applying the lenient cast the invoker would otherwise use (`null` to `""`, `"12abc"` to `12`,
//! an array to `1`), and producing the declared storage shape (`TaggedScalar` or boxed `Mixed`).
//!
//! Called from:
//! - `owned_value_args::coerce()`, for the parameter `InvokerEmitContext::select_literal_parameter`
//!   selected, when the source is a boxed `mixed`/union value.
//!
//! Key details:
//! - Calls through a callable value (`call_user_func*()`, a callable held in a variable, a
//!   callback a builtin such as `array_map()` invokes) bind their arguments here. Invoker bodies
//!   are shared per signature, so the callee name comes from the descriptor, like the literal
//!   parameter guard's, and the message has no "called in" suffix (PHP's spelling for a callback
//!   a builtin invokes).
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
    invoker_numeric_status_reg, refuse_invoker_argument_static, refuse_invoker_argument_loaded,
    INVOKER_FLOAT_PARAM_HELPER, INVOKER_INT_PARAM_HELPER,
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
    let declared = crate::types::param_binding::runtime_scalar_guard_param(sig, index)?;
    Some(ScalarParameter { index, name: sig.params[index].0.clone(), declared: declared.clone() })
}

/// Checks the borrowed boxed argument in the integer result register against `parameter`.
///
/// Returns the pushed type and whether a fresh boxed `Mixed` owner was created (`true` means the
/// argument owner recorded from the stack already owns the fresh box), or `None` when the
/// argument is left in place for the ordinary cast (`string`/`bool` exact parameters).
pub(super) fn emit_guard(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    guards: &InvokerScalarGuards,
    parameter: &ScalarParameter,
) -> Option<(PhpType, bool)> {
    if let Some(target) = nullable_scalar_member(&parameter.declared) {
        return emit_nullable_guard(emitter, ctx, data, guards, parameter, &target);
    }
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
    converted.map(|ty| (ty, false))
}

/// Returns the single scalar member of a nullable scalar union (`?float`, `?int`, `?string`,
/// `?bool`), or `None` for an exact type or a multi-member scalar union.
fn nullable_scalar_member(declared: &PhpType) -> Option<PhpType> {
    let PhpType::Union(members) = declared else { return None; };
    let mut scalar = None;
    let mut nullable = false;
    for member in members {
        match member {
            PhpType::Void => nullable = true,
            PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool => {
                if scalar.is_some() {
                    return None;
                }
                scalar = Some(member.clone());
            }
            _ => return None,
        }
    }
    if nullable { scalar } else { None }
}

/// Checks and converts one boxed argument bound to an exact single-member nullable scalar union.
///
/// `?int` uses the compact `TaggedScalar` storage; `?float`, `?string` and `?bool` use boxed
/// `Mixed` cells. A null argument stays null, strict mode applies PHP's exact-tag rule (plus the
/// int-to-float widening), and coercive mode uses PHP's scalar conversion rules.
fn emit_nullable_guard(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    guards: &InvokerScalarGuards,
    parameter: &ScalarParameter,
    target: &PhpType,
) -> Option<(PhpType, bool)> {
    let numeric = matches!(target, PhpType::Int | PhpType::Float);
    if guards.strict_only && numeric {
        return None;
    }
    let repr = parameter.declared.codegen_repr();
    if !matches!(repr, PhpType::TaggedScalar | PhpType::Mixed) {
        return None;
    }
    let result = abi::int_result_reg(emitter);
    let payload = crate::codegen_support::mixed_unbox_payload_reg(emitter.target);
    let strict = ctx.next_label("nullable_scalar_strict");
    let accept = ctx.next_label("nullable_scalar_accept");
    let refuse = ctx.next_label("scalar_param_refuse");
    let null_value = ctx.next_label("nullable_scalar_null");
    let convert_string = ctx.next_label("nullable_scalar_string");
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
    // -- coercive path: null stays null, everything else follows PHP's weak scalar rules --
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    branch_tag(emitter, 8, &null_value);
    match target {
        PhpType::Int | PhpType::Float => {
            abi::emit_load_temporary_stack_slot(emitter, result, 0);
            abi::emit_call_label(
                emitter,
                if *target == PhpType::Float { INVOKER_FLOAT_PARAM_HELPER } else { INVOKER_INT_PARAM_HELPER },
            );
            let status = invoker_numeric_status_reg(emitter.target.arch);
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction(&format!("cbnz {status}, {refuse}"));   // the helper refused the value
                }
                Arch::X86_64 => {
                    emitter.instruction(&format!("test {status}, {status}"));   // did the helper refuse the value?
                    emitter.instruction(&format!("jnz {refuse}"));              // the helper refused the value
                }
            }
            emit_nullable_accept_value(emitter, target, &repr, &accept);
        }
        PhpType::Bool => {
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("cmp x0, #3");                          // tags 0..3 are accepted scalar values
                    emitter.instruction(&format!("b.hi {refuse}"));             // every other tag is refused
                }
                Arch::X86_64 => {
                    emitter.instruction("cmp rax, 3");                          // tags 0..3 are accepted scalar values
                    emitter.instruction(&format!("ja {refuse}"));               // every other tag is refused
                }
            }
            abi::emit_load_temporary_stack_slot(emitter, result, 0);
            abi::emit_call_label(emitter, "__rt_mixed_cast_bool");
            emit_nullable_accept_value(emitter, target, &repr, &accept);
        }
        PhpType::Str => {
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("cmp x0, #3");                          // tags 0..3 are accepted scalar values
                    emitter.instruction(&format!("b.ls {convert_string}"));     // every scalar converts to a string
                }
                Arch::X86_64 => {
                    emitter.instruction("cmp rax, 3");                          // tags 0..3 are accepted scalar values
                    emitter.instruction(&format!("jbe {convert_string}"));      // every scalar converts to a string
                }
            }
            if guards.stringable.is_some() || guards.eval_bridge {
                // -- coercive string: a Stringable object binds too --
                match emitter.target.arch {
                    Arch::AArch64 => {
                        emitter.instruction("cmp x0, #6");                      // is the argument an object?
                        emitter.instruction(&format!("b.ne {refuse}"));         // every other non-scalar is refused
                    }
                    Arch::X86_64 => {
                        emitter.instruction("cmp rax, 6");                      // is the argument an object?
                        emitter.instruction(&format!("jne {refuse}"));          // every other non-scalar is refused
                    }
                }
                if let Some((id, kind)) = guards.stringable {
                    abi::emit_load_temporary_stack_slot(emitter, abi::int_arg_reg_name(emitter.target, 0), 0);
                    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), id as i64);
                    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), kind);
                    abi::emit_call_label(emitter, "__rt_mixed_instanceof");
                    emit_branch_if_result_nonzero(emitter, &convert_string);
                }
                if guards.eval_bridge {
                    // -- an eval()-declared class: ask the bridge, as the direct-call guard does --
                    let (target_name, target_len) = data.add_string(b"Stringable");
                    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), 0);
                    abi::emit_load_temporary_stack_slot(emitter, abi::int_arg_reg_name(emitter.target, 1), 0);
                    abi::emit_symbol_address(emitter, abi::int_arg_reg_name(emitter.target, 2), &target_name);
                    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 3), target_len as i64);
                    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 4), 0);
                    let symbol = emitter.target.extern_symbol("__elephc_eval_object_is_a");
                    abi::emit_call_label(emitter, &symbol);
                    emit_branch_if_result_nonzero(emitter, &convert_string);
                }
            }
            abi::emit_jump(emitter, &refuse);
        }
        _ => return None,
    }
    // -- strict path: null stays null, the exact scalar binds (int widens to float) --
    emitter.label(&strict);
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    branch_tag(emitter, 8, &null_value);
    match target {
        PhpType::Float => {
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("cmp x0, #2");                          // is the strict argument a float?
                    emitter.instruction("b.ne 1f");                             // otherwise only an int widens
                    emitter.instruction(&format!("fmov d0, {payload}"));        // load the float payload unchanged
                    emitter.instruction("b 2f");                                // both numeric arms box below
                    emitter.label("1");
                    emitter.instruction("cmp x0, #0");                          // is the strict argument an int?
                    emitter.instruction(&format!("b.ne {refuse}"));             // every other tag is refused
                    emitter.instruction(&format!("scvtf d0, {payload}"));       // widen the int to the float parameter
                    emitter.label("2");
                }
                Arch::X86_64 => {
                    emitter.instruction("cmp rax, 2");                          // is the strict argument a float?
                    emitter.instruction("jne 1f");                              // otherwise only an int widens
                    emitter.instruction(&format!("movq xmm0, {payload}"));      // load the float payload unchanged
                    emitter.instruction(&format!("jmp 2f"));                    // both numeric arms box below
                    emitter.label("1");
                    emitter.instruction("test rax, rax");                       // is the strict argument an int?
                    emitter.instruction(&format!("jnz {refuse}"));              // every other tag is refused
                    emitter.instruction(&format!("cvtsi2sd xmm0, {payload}"));  // widen the int to the float parameter
                    emitter.label("2");
                }
            }
            // The float lives in d0/xmm0; box it into the declared Mixed storage.
            emit_box_current_value_as_mixed(emitter, &PhpType::Float);
            abi::emit_jump(emitter, &accept);
        }
        PhpType::Int => {
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("cmp x0, #0");                          // is the strict argument an int?
                    emitter.instruction(&format!("b.ne {refuse}"));             // every other tag is refused
                    if repr == PhpType::TaggedScalar {
                        emitter.instruction(&format!("mov x0, {payload}"));     // bind the int payload
                        emitter.instruction("mov x1, #0");                      // runtime tag 0 = int in the tagged scalar pair
                    } else {
                        emitter.instruction(&format!("mov x0, {payload}"));     // bind the int payload
                        emit_box_current_value_as_mixed(emitter, &PhpType::Int);
                    }
                }
                Arch::X86_64 => {
                    emitter.instruction("test rax, rax");                       // is the strict argument an int?
                    emitter.instruction(&format!("jnz {refuse}"));              // every other tag is refused
                    emitter.instruction(&format!("mov rax, {payload}"));        // bind the int payload
                    if repr == PhpType::TaggedScalar {
                        emitter.instruction("mov rdx, 0");                      // runtime tag 0 = int in the tagged scalar pair
                    } else {
                        emit_box_current_value_as_mixed(emitter, &PhpType::Int);
                    }
                }
            }
            abi::emit_jump(emitter, &accept);
        }
        PhpType::Bool => {
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("cmp x0, #3");                          // strict bool accepts only the bool tag
                    emitter.instruction(&format!("b.ne {refuse}"));             // every other tag is refused
                    emitter.instruction(&format!("mov x0, {payload}"));         // bind the bool payload
                }
                Arch::X86_64 => {
                    emitter.instruction("cmp rax, 3");                          // strict bool accepts only the bool tag
                    emitter.instruction(&format!("jne {refuse}"));              // every other tag is refused
                    emitter.instruction(&format!("mov rax, {payload}"));        // bind the bool payload
                }
            }
            emit_nullable_accept_value(emitter, target, &repr, &accept);
        }
        PhpType::Str => {
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("cmp x0, #1");                          // strict string accepts only the string tag
                    emitter.instruction(&format!("b.eq {convert_string}"));     // a string binds unchanged
                }
                Arch::X86_64 => {
                    emitter.instruction("cmp rax, 1");                          // strict string accepts only the string tag
                    emitter.instruction(&format!("je {convert_string}"));       // a string binds unchanged
                }
            }
            abi::emit_jump(emitter, &refuse);
        }
        _ => return None,
    }
    // -- string conversion produces an owned buffer, boxed into Mixed storage --
    emitter.label(&convert_string);
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    let string_label = ctx.next_label("nullable_scalar_string_value");
    let persist_label = ctx.next_label("nullable_scalar_string_persist");
    abi::emit_owned_mixed_string(emitter, &string_label, &persist_label);
    emit_box_current_owned_value_as_mixed(emitter, &PhpType::Str);
    abi::emit_jump(emitter, &accept);
    // -- null produces the null representation of the declared storage --
    emitter.label(&null_value);
    if repr == PhpType::TaggedScalar {
        crate::codegen::sentinels::emit_tagged_scalar_null(emitter);
    } else {
        let tag_reg = abi::int_result_reg(emitter);
        let lo_reg = abi::secondary_scratch_reg(emitter);
        let hi_reg = abi::tertiary_scratch_reg(emitter);
        abi::emit_load_int_immediate(emitter, tag_reg, crate::codegen::runtime_value_tag(&PhpType::Void) as i64);
        abi::emit_load_int_immediate(emitter, lo_reg, 0);
        abi::emit_load_int_immediate(emitter, hi_reg, 0);
        emit_box_runtime_payload_as_mixed(emitter, tag_reg, lo_reg, hi_reg);
    }
    abi::emit_jump(emitter, &accept);
    emit_refusal(emitter, ctx, data, guards, parameter, &refuse);
    emitter.label(&accept);
    abi::emit_release_temporary_stack(emitter, 16);
    if repr == PhpType::TaggedScalar {
        Some((PhpType::TaggedScalar, false))
    } else {
        Some((PhpType::Mixed, true))
    }
}

/// Boxes a converted non-string scalar (or tags a nullable int) into the declared storage shape.
fn emit_nullable_accept_value(
    emitter: &mut Emitter,
    target: &PhpType,
    repr: &PhpType,
    accept: &str,
) {
    if *repr == PhpType::TaggedScalar {
        if *target == PhpType::Int {
            // The numeric helper leaves the accepted int in x0 and its zero status (the int tag)
            // in the tag register, so the compact nullable-int pair is already in place.
            crate::codegen::sentinels::emit_tagged_scalar_from_int_result(emitter);
        }
        abi::emit_jump(emitter, accept);
        return;
    }
    if *target != PhpType::Bool {
        emit_box_current_value_as_mixed(emitter, target);
    } else {
        emit_box_current_value_as_mixed(emitter, &PhpType::Bool);
    }
    abi::emit_jump(emitter, accept);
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

/// Names the refused value's type and throws `TypeError` with the descriptor's callee name.
fn emit_refusal(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    guards: &InvokerScalarGuards,
    parameter: &ScalarParameter,
    refuse: &str,
) {
    let payload = crate::codegen_support::mixed_unbox_payload_reg(emitter.target);
    // The shared table refusal names a call site for user callees; an internal method's refusal
    // (`strict_only`) ends at `given`, so it builds its own message below.
    if guards.callee.is_none()
        && !guards.strict_only
        && (matches!(parameter.declared, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
            || crate::codegen::lower_inst::nullable_scalar_type_name(&parameter.declared).is_some())
    {
        // The message prefix sits in the invoker's name table, so the body holds no parameter
        // name and signatures differing only in names keep sharing one body.
        emitter.label(refuse);
        abi::emit_load_temporary_stack_slot(emitter, abi::int_result_reg(emitter), 0);
        abi::emit_call_label(emitter, "__rt_mixed_unbox");
        abi::emit_load_int_immediate(
            emitter,
            super::invoker_table_reg(emitter.target.arch),
            parameter.index as i64,
        );
        abi::emit_call_label(emitter, crate::codegen::lower_inst::DECLARED_PARAMETER_REFUSAL);
        return;
    }
    let prefix = format!(
        "{}(): Argument #{} (${}) must be of type {}, ",
        guards.callee.as_deref().unwrap_or(""),
        parameter.index + 1,
        parameter.name,
        crate::types::diagnostic_names::php_type_name(&parameter.declared),
    );
    // A static callee name is already in the prefix; otherwise the descriptor supplies it.
    let descriptor = guards.callee.is_none().then_some(INVOKER_DESCRIPTOR_OFFSET);
    let boolean = ctx.next_label("scalar_param_bool");
    let object = ctx.next_label("scalar_param_object");
    let arms = crate::codegen::lower_inst::RUNTIME_TAGS
        .iter()
        .filter(|(tag, _)| *tag != 3 && *tag != 6)
        .map(|(tag, name)| (*tag, *name, ctx.next_label("scalar_param_tag")))
        .collect::<Vec<_>>();
    // -- refused: dispatch on the value's tag to PHP's type name --
    emitter.label(refuse);
    abi::emit_load_temporary_stack_slot(emitter, abi::int_result_reg(emitter), 0);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    branch_tag(emitter, 3, &boolean);
    branch_tag(emitter, 6, &object);
    for (tag, _, label) in &arms {
        branch_tag(emitter, i64::from(*tag), label);
    }
    refuse_invoker_argument_static(emitter, data, descriptor, !guards.strict_only, &prefix, "mixed");
    for (_, name, label) in &arms {
        emitter.label(label);
        refuse_invoker_argument_static(emitter, data, descriptor, !guards.strict_only, &prefix, name);
    }
    // -- an object is named by its runtime class --
    emitter.label(&object);
    let fallback = data.add_string(b"object");
    let fallback_label = ctx.next_label("scalar_param_object_fallback");
    let done_label = ctx.next_label("scalar_param_object_done");
    crate::codegen::lower_inst::emit_invoker_class_name_lookup(
        emitter, payload, &fallback, &fallback_label, &done_label,
    );
    refuse_invoker_argument_loaded(emitter, data, descriptor, !guards.strict_only, &prefix);
    // -- a boolean is named by its value --
    emitter.label(&boolean);
    abi::emit_reg_move(emitter, abi::int_result_reg(emitter), payload);
    let falsy = ctx.next_label("scalar_param_false");
    abi::emit_branch_if_int_result_zero(emitter, &falsy);
    refuse_invoker_argument_static(emitter, data, descriptor, !guards.strict_only, &prefix, "true");
    emitter.label(&falsy);
    refuse_invoker_argument_static(emitter, data, descriptor, !guards.strict_only, &prefix, "false");
}

/// Branches to `label` when the unboxed tag in the integer result register equals `tag`.
fn branch_tag(emitter: &mut Emitter, tag: i64, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp x0, #{tag}"));                    // compare the refused value's tag
            emitter.instruction(&format!("b.eq {label}"));                      // name this value category
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp rax, {tag}"));                    // compare the refused value's tag
            emitter.instruction(&format!("je {label}"));                        // name this value category
        }
    }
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
