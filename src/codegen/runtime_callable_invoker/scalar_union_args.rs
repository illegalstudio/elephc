//! Purpose:
//! Emits the module routines that bind a boxed argument to a union of scalars (`int|float`,
//! `?string`, `string|bool`) for a call through a runtime callable descriptor.
//!
//! Called from:
//! - `scalar_param_args::emit_guard()`, for a union parameter held as a Mixed cell.
//!
//! Key details:
//! - One routine exists per set of member types and serves every invoker of the module; the
//!   caller builds the `TypeError`, which names the callee and the parameter.
//! - PHP's order decides: an exact member is kept, then the coercive conversions are tried as
//!   int, float, string, bool. With both `int` and `float`, the spelling of a numeric string
//!   picks the member. `false` and `null` only match exactly.
//! - Under `strict_types=1` the one conversion left is an int to a `float` member.
//! - The argument is borrowed; the returned Mixed cell is a new owner, and 0 means refused.
//! - A conversion can throw (a deprecation handler, `__toString()`): nothing is owned here then.

use super::*;
use crate::codegen::lower_inst::{
    invoker_numeric_status_reg, INVOKER_FLOAT_PARAM_HELPER, INVOKER_INT_PARAM_HELPER,
};

/// Runtime tags of the scalar Mixed payloads a union member can name.
const TAG_INT: i64 = 0;
const TAG_STRING: i64 = 1;
const TAG_FLOAT: i64 = 2;
const TAG_BOOL: i64 = 3;
const TAG_NULL: i64 = 8;

/// Returns the register the routine takes its strictness flag in; the boxed argument travels in
/// the integer result register.
pub(super) fn strict_arg_reg(arch: Arch) -> &'static str {
    match arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    }
}

/// Returns the routine binding a boxed argument to `declared`, emitting it on first use.
pub(super) fn ensure_helper(
    emitter: &mut Emitter,
    data: &mut DataSection,
    guards: &InvokerScalarGuards,
    declared: &PhpType,
) -> String {
    let PhpType::Union(members) = declared else {
        unreachable!("only a union of scalars binds through a shared routine")
    };
    let has = |member: PhpType| members.contains(&member);
    let names = [
        (PhpType::Int, "int"), (PhpType::Float, "float"), (PhpType::Str, "string"),
        (PhpType::Bool, "bool"), (PhpType::False, "false"), (PhpType::Void, "null"),
    ]
    .into_iter()
    .filter(|(member, _)| has(member.clone()))
    .map(|(_, name)| name)
    .collect::<Vec<_>>();
    let label = format!("__elephc_invoker_union_{}", names.join("_"));
    if !data.claim_shared_helper(&label) {
        return label;
    }
    let scope = emitter.begin_out_of_line();
    let local = |name: &str| format!("{}{name}", local_label_prefix(&label, emitter.target));
    let (keep, strict, refuse, done) =
        (local("_keep"), local("_strict"), local("_refuse"), local("_done"));
    let (box_int, box_float) = (local("_box_int"), local("_box_float"));
    let not_bool = local("_not_bool");
    let (after_numeric, numeric_string) = (local("_after_numeric"), local("_numeric_string"));
    let (to_string, after_string) = (local("_to_string"), local("_after_string"));
    let (borrowed_string, persist_string) = (local("_borrowed_string"), local("_persist_string"));
    let to_bool = local("_to_bool");
    let result = abi::int_result_reg(emitter);
    let payload = crate::codegen_support::mixed_unbox_payload_reg(emitter.target);
    let numeric_status = invoker_numeric_status_reg(emitter.target.arch);

    emitter.blank();
    emitter.comment(&format!("invoker {} parameter binding", names.join("|")));
    emitter.raw(".align 2");
    emitter.label_global(&label);
    abi::emit_frame_prologue(emitter, 16);
    // -- slot 0 holds the borrowed argument, slot 16 the strictness flag --
    abi::emit_push_reg(emitter, strict_arg_reg(emitter.target.arch));
    abi::emit_push_reg(emitter, result);

    // -- an exact member is kept --
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    for (member, tag) in [
        (PhpType::Int, TAG_INT), (PhpType::Float, TAG_FLOAT), (PhpType::Str, TAG_STRING),
        (PhpType::Bool, TAG_BOOL), (PhpType::Void, TAG_NULL),
    ] {
        if has(member) {
            emit_branch_if_tag(emitter, tag, &keep);
        }
    }
    if has(PhpType::False) && !has(PhpType::Bool) {
        // -- the literal false member takes only a false boolean --
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cmp x0, #{TAG_BOOL}"));           // only a boolean can be the false member
                emitter.instruction(&format!("b.ne {not_bool}"));               // other values may still convert
                emitter.instruction(&format!("cbz {payload}, {keep}"));         // false is a member, true is not
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("cmp rax, {TAG_BOOL}"));           // only a boolean can be the false member
                emitter.instruction(&format!("jne {not_bool}"));                // other values may still convert
                emitter.instruction(&format!("test {payload}, {payload}"));     // is the boolean false?
                emitter.instruction(&format!("jz {keep}"));                     // false is a member, true is not
            }
        }
        emitter.label(&not_bool);
    }
    // -- a strict caller converts nothing but int to float --
    let flag = abi::secondary_scratch_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, flag, 16);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbnz {flag}, {strict}"));             // strict callers skip the coercive conversions
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {flag}, {flag}"));               // does the caller bind strictly?
            emitter.instruction(&format!("jnz {strict}"));                      // strict callers skip the coercive conversions
        }
    }

    // -- coercive int and float --
    if has(PhpType::Int) && has(PhpType::Float) {
        emit_branch_if_tag(emitter, TAG_STRING, &numeric_string);
        emit_branch_if_tag(emitter, TAG_BOOL, &box_int);
        abi::emit_jump(emitter, &after_numeric);
        emitter.label(&numeric_string);
        emit_numeric_string_kind(emitter, &after_numeric);
        emit_branch_if_tag(emitter, TAG_INT, &box_int);
        abi::emit_jump(emitter, &box_float);
    } else if has(PhpType::Int) || has(PhpType::Float) {
        let (helper, ty) = if has(PhpType::Int) {
            (INVOKER_INT_PARAM_HELPER, PhpType::Int)
        } else {
            (INVOKER_FLOAT_PARAM_HELPER, PhpType::Float)
        };
        abi::emit_load_temporary_stack_slot(emitter, result, 0);
        abi::emit_call_label(emitter, helper);
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cbnz {numeric_status}, {after_numeric}")); // the numeric member refuses this value
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("test {numeric_status}, {numeric_status}")); // did the numeric member refuse this value?
                emitter.instruction(&format!("jnz {after_numeric}"));           // try the remaining members
            }
        }
        emit_box_current_value_as_mixed(emitter, &ty);
        abi::emit_jump(emitter, &done);
    }
    emitter.label(&after_numeric);

    // -- coercive string: every scalar and a Stringable object --
    if has(PhpType::Str) {
        emit_unbox_argument(emitter);
        emit_branch_if_scalar(emitter, &to_string);
        scalar_param_args::emit_stringable(emitter, data, guards, &to_string, &after_string);
        abi::emit_jump(emitter, &after_string);
        emitter.label(&to_string);
        abi::emit_load_temporary_stack_slot(emitter, result, 0);
        abi::emit_owned_mixed_string(emitter, &borrowed_string, &persist_string);
        emit_box_current_owned_value_as_mixed(emitter, &PhpType::Str);
        abi::emit_jump(emitter, &done);
        emitter.label(&after_string);
    }

    // -- coercive bool: every scalar --
    if has(PhpType::Bool) {
        emit_unbox_argument(emitter);
        emit_branch_if_scalar(emitter, &to_bool);
        abi::emit_jump(emitter, &refuse);
        emitter.label(&to_bool);
        abi::emit_load_temporary_stack_slot(emitter, result, 0);
        abi::emit_call_label(emitter, "__rt_mixed_cast_bool");
        emit_box_current_value_as_mixed(emitter, &PhpType::Bool);
        abi::emit_jump(emitter, &done);
    }
    // -- refused: a null cell tells the invoker to throw --
    emitter.label(&refuse);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_jump(emitter, &done);

    // -- strict: an int still widens to a float member; tag and payload are untouched here --
    emitter.label(&strict);
    if has(PhpType::Float) && !has(PhpType::Int) {
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cbnz x0, {refuse}"));             // only an int widens
                emitter.instruction(&format!("scvtf d0, {payload}"));           // widen the int to the float member
            }
            Arch::X86_64 => {
                emitter.instruction("test rax, rax");                           // is the argument an int?
                emitter.instruction(&format!("jnz {refuse}"));                  // only an int widens
                emitter.instruction(&format!("cvtsi2sd xmm0, {payload}"));      // widen the int to the float member
            }
        }
        emit_box_current_value_as_mixed(emitter, &PhpType::Float);
        abi::emit_jump(emitter, &done);
    } else {
        abi::emit_jump(emitter, &refuse);
    }

    if has(PhpType::Int) && has(PhpType::Float) {
        // -- box the parsed number, or the integer a boolean stands for --
        emitter.label(&box_int);
        abi::emit_reg_move(emitter, result, payload);
        emit_box_current_value_as_mixed(emitter, &PhpType::Int);
        abi::emit_jump(emitter, &done);
        emitter.label(&box_float);
        match emitter.target.arch {
            Arch::AArch64 => emitter.instruction(&format!("fmov d0, {payload}")), // the parser returned the float's bits
            Arch::X86_64 => emitter.instruction(&format!("movq xmm0, {payload}")), // the parser returned the float's bits
        }
        emit_box_current_value_as_mixed(emitter, &PhpType::Float);
        abi::emit_jump(emitter, &done);
    }

    // -- a member is returned as it came, with its own reference --
    emitter.label(&keep);
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    abi::emit_incref_if_refcounted(emitter, &PhpType::Mixed);
    emitter.label(&done);
    abi::emit_release_temporary_stack(emitter, 32);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
    emitter.end_out_of_line(scope);
    label
}

/// Branches to `label` when the unboxed tag in the integer result register is `tag`.
pub(super) fn emit_branch_if_tag(emitter: &mut Emitter, tag: i64, label: &str) {
    // -- select the path of one runtime tag --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp x0, #{tag}"));                    // compare the argument's runtime tag
            emitter.instruction(&format!("b.eq {label}"));                      // take the path of that tag
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp rax, {tag}"));                    // compare the argument's runtime tag
            emitter.instruction(&format!("je {label}"));                        // take the path of that tag
        }
    }
}

/// Branches to `label` when the unboxed tag names an int, string, float or bool.
fn emit_branch_if_scalar(emitter: &mut Emitter, label: &str) {
    // -- accept every scalar tag with one unsigned range check --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #3");                                  // tags 0..3 are int, string, float and bool
            emitter.instruction(&format!("b.ls {label}"));                      // every scalar converts
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, 3");                                  // tags 0..3 are int, string, float and bool
            emitter.instruction(&format!("jbe {label}"));                       // every scalar converts
        }
    }
}

/// Reloads the borrowed argument from slot 0 and unboxes it.
fn emit_unbox_argument(emitter: &mut Emitter) {
    abi::emit_load_temporary_stack_slot(emitter, abi::int_result_reg(emitter), 0);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
}

/// Parses the unboxed string argument, leaving PHP's numeric kind as a tag (0 int, 2 float) and
/// the value's bits in the payload register, or jumps to `refuse` unless all of it is numeric.
fn emit_numeric_string_kind(emitter: &mut Emitter, refuse: &str) {
    // -- parse the string; a nonzero status means it is not numeric as a whole --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x0, x1");                                  // pass the string pointer to the numeric parser
            emitter.instruction("mov x1, x2");                                  // pass the string length
            abi::emit_call_label(emitter, "__rt_str_numeric_value");
            emitter.instruction(&format!("cbnz x2, {refuse}"));                 // the string is not numeric as a whole
        }
        Arch::X86_64 => {
            emitter.instruction("mov rsi, rdx");                                // pass the string length; the pointer is in place
            abi::emit_call_label(emitter, "__rt_str_numeric_value");
            emitter.instruction("test rdx, rdx");                               // is the string numeric as a whole?
            emitter.instruction(&format!("jnz {refuse}"));                      // the string is not numeric as a whole
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every target emits one routine per member set, reached by each invoker that binds it.
    #[test]
    fn union_routines_are_shared_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            let mut data = DataSection::new();
            let guards = InvokerScalarGuards {
                stringable: Some((1, 0)), eval_bridge: false, callee: None, strict_only: false,
            };
            let first = PhpType::Union(vec![PhpType::Int, PhpType::Float]);
            let reordered = PhpType::Union(vec![PhpType::Float, PhpType::Int]);
            let other = PhpType::Union(vec![PhpType::Str, PhpType::False]);
            let label = ensure_helper(&mut emitter, &mut data, &guards, &first);
            assert_eq!(label, ensure_helper(&mut emitter, &mut data, &guards, &reordered), "{name}");
            assert_ne!(label, ensure_helper(&mut emitter, &mut data, &guards, &other), "{name}");
            let asm = emitter.output();
            assert_eq!(asm.matches("parameter binding").count(), 2, "{name}: {asm}");
            // The numeric spelling selects the member only when both are declared.
            assert_eq!(asm.matches("__rt_str_numeric_value").count(), 1, "{name}: {asm}");
            assert_eq!(asm.matches("__rt_mixed_instanceof").count(), 1, "{name}: {asm}");
        }
    }
}
