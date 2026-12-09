//! Purpose:
//! Shares value ownership decisions for native eval method and constructor bridges.
//!
//! Called from:
//! - Eval method and constructor argument staging and method result boxing.
//!
//! Key details:
//! - String arguments borrow their boxed owner for the duration of the native call.
//! - Return ownership is derived from emitted EIR, including by-reference exclusions.

use super::{abi, emit::Emitter, platform::Arch};
use crate::ir::{Module, Op, Ownership, Terminator, ValueDef};
use crate::types::PhpType;

/// Borrows boxed string bytes or formats a non-string scalar into the existing concat scratch.
pub(super) fn emit_borrowed_eval_string_argument(emitter: &mut Emitter, label_prefix: &str) {
    let borrowed = format!("{label_prefix}_borrowed_string_argument");
    let done = format!("{label_prefix}_string_argument_done");
    let result = abi::int_result_reg(emitter);
    abi::emit_push_reg(emitter, result);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #1");                                  // inspect the dereferenced Mixed tag
            emitter.instruction(&format!("b.eq {borrowed}"));                   // borrow bytes from the argument array's string owner
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, 1");                                  // inspect the dereferenced Mixed tag
            emitter.instruction(&format!("je {borrowed}"));                     // borrow bytes from the argument array's string owner
        }
    }
    abi::emit_pop_reg(emitter, result);
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");
    abi::emit_jump(emitter, &done);
    emitter.label(&borrowed);
    abi::emit_release_temporary_stack(emitter, 16);
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("mov rax, rdi");                                    // return the borrowed pointer while rdx retains the byte length
    }
    emitter.label(&done);
}

/// Proves that every normal method return transfers an owner that boxing can consume.
pub(super) fn native_method_returns_owned_value(
    module: &Module,
    class: &str,
    method: &str,
    is_static: bool,
) -> bool {
    // Answered from a table built while the bodies were live (one entry per method, the first
    // declaration of a key deciding as the linear search it replaces did).
    let answers = module.scan_memo("eval_value_helpers::owned_method_returns", || {
        let mut answers: crate::fast_hash::FastMap<(String, String, bool), bool> =
            crate::fast_hash::FastMap::default();
        for function in module.class_methods.iter() {
            let Some((owner, name)) = function.name.rsplit_once("::") else { continue };
            answers
                .entry((owner.to_string(), name.to_ascii_lowercase(), function.flags.is_static))
                .or_insert_with(|| function_returns_owned_value(function));
        }
        answers
    });
    answers
        .get(&(class.to_string(), method.to_ascii_lowercase(), is_static))
        .copied()
        .unwrap_or(false)
}

/// Whether every normal return of `function` transfers an owner that boxing can consume.
fn function_returns_owned_value(function: &crate::ir::Function) -> bool {
    if function.flags.by_ref_return { return false; }
    match function.return_php_type.codegen_repr() {
        PhpType::Object(_) => true,
        PhpType::Str => {
            let mut returned = false;
            for block in &function.blocks {
                if let Some(Terminator::Return { value: Some(value) }) = &block.terminator {
                    returned = true;
                    if !function.value(*value).is_some_and(|value| {
                        value.ownership == Ownership::Owned
                            || matches!(value.def, ValueDef::Instruction { inst, .. }
                                if function.instruction(inst).is_some_and(|inst| {
                                    matches!(inst.op, Op::Acquire | Op::StrPersist)
                                }))
                    }) {
                        return false;
                    }
                }
            }
            returned
        }
        _ => false,
    }
}
