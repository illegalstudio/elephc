//! Purpose:
//! Proves when an EIR callable already transfers a stable owned string result.
//!
//! Called from:
//! - Descriptor construction for native functions and closures.
//!
//! Key details:
//! - Borrowed parameters, literals and unknown producers retain the copying invoker path.
//! - Every return must establish ownership; one owned branch cannot justify another branch.

use crate::ir::{Function, Op, Terminator, ValueDef, ValueId};
use crate::types::PhpType;

/// Proves ownership for the exact EIR method implementation selected by a descriptor wrapper.
pub(in crate::codegen) fn method_returns_owned_string(
    module: &crate::ir::Module,
    impl_class: &str,
    method_key: &str,
    is_static: bool,
) -> bool {
    compiled_class_method(module, impl_class, method_key, is_static)
        .is_some_and(function_returns_owned_string)
}

/// Finds the compiled PHP method behind `impl_class`'s `method_key`, which publishes the return
/// ownership marker on every return path; `None` for an implementation the module does not
/// compile.
pub(in crate::codegen) fn compiled_class_method<'a>(
    module: &'a crate::ir::Module,
    impl_class: &str,
    method_key: &str,
    is_static: bool,
) -> Option<&'a Function> {
    module.class_method(impl_class, method_key, is_static)
}

/// Recognizes functions whose returning paths all explicitly persist or acquire their string.
pub(crate) fn function_returns_owned_string(function: &Function) -> bool {
    // Answered up front once the callee's body may be gone (see `crate::ir::CalleeFacts`).
    match function.callee_facts.returns_owned_string {
        Some(answer) => answer,
        None => scan_function_returns_owned_string(function),
    }
}

/// Scans the live body of `function` for [`function_returns_owned_string`].
pub(crate) fn scan_function_returns_owned_string(function: &Function) -> bool {
    if function.return_php_type.codegen_repr() != PhpType::Str || function.flags.by_ref_return {
        return false;
    }
    let mut has_return = false;
    for block in &function.blocks {
        if let Some(Terminator::Return { value }) = block.terminator.as_ref() {
            has_return = true;
            if !value.is_some_and(|value| {
                owns_string_value(function, value)
                    || crate::codegen::frame::return_transfers_local_string_owner(function, value)
            }) {
                return false;
            }
        }
    }
    has_return
}

/// Follows identity operations without mistaking a borrowed local or parameter for an owner.
fn owns_string_value(function: &Function, mut value: ValueId) -> bool {
    for _ in 0..function.values.len() {
        let Some(metadata) = function.value(value) else { return false; };
        if metadata.php_type.codegen_repr() != PhpType::Str { return false; }
        let ValueDef::Instruction { inst, .. } = metadata.def else { return false; };
        let Some(inst) = function.instruction(inst) else { return false; };
        match inst.op {
            Op::StrPersist | Op::Acquire => return true,
            Op::Move | Op::Borrow => {
                let Some(source) = inst.operands.first() else { return false; };
                value = *source;
            }
            _ => return false,
        }
    }
    false
}
