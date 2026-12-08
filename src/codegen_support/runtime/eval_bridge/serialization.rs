//! Purpose:
//! Protects the boxed PHP serializer and parser called by Magician.
//!
//! Called from:
//! - The versioned eval runtime dispatcher for each supported target.
//!
//! Key details:
//! - The shared exception boundary converts throws from nested values into
//!   a pending throwable status while preserving the boxed arguments and result.

use super::*;
use crate::codegen_support::runtime::exceptions::emit_protected_status;
use crate::codegen_support::try_handlers::TRY_HANDLER_NATIVE_RECORD_SIZE;
use elephc_builtin_contract::RuntimeBuiltinStatus;

/// Calls the existing unary value helpers behind an exception handler on each ABI.
pub(super) fn emit_cases(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let suffix = if arm { "" } else { "_x86" };
    for name in ["serialize", "unserialize"] {
        emitter.label(&format!("__elephc_runtime_builtin_v1_{name}{suffix}"));
        if arm {
            emitter.instruction("cmp x21, #1");                                 // require one boxed PHP argument
            emitter.instruction("b.ne __elephc_runtime_builtin_v1_unsupported"); // preserve the arity fallback
            emitter.instruction("ldr x0, [x20]");                               // borrow the caller's original value cell
            emitter.instruction("mov x1, x22");                                 // pass the initialized result-out slot
        } else {
            emitter.instruction("cmp r13, 1");                                  // require one boxed PHP argument
            emitter.instruction("jne __elephc_runtime_builtin_v1_unsupported_x86"); // preserve the arity fallback
            emitter.instruction("mov rdi, QWORD PTR [r12]");                    // borrow the caller's original value cell
            emitter.instruction("mov rsi, r14");                                // pass the initialized result-out slot
        }
        let boundary = format!("__rt_eval_protected_{name}");
        abi::emit_call_label(emitter, &boundary);
        abi::emit_jump(emitter, &format!("__elephc_runtime_builtin_v1_done{suffix}"));
    }
}

/// Emits separate function symbols after the dispatcher and all its internal labels.
pub(super) fn emit_boundaries(emitter: &mut Emitter) {
    emit_protected_status(emitter, "__rt_eval_protected_serialize", serialize);
    emit_protected_status(emitter, "__rt_eval_protected_unserialize", unserialize);
}

/// Serializes the borrowed argument using the original boxed cell representation.
fn serialize(emitter: &mut Emitter) {
    call_value_helper(emitter, "serialize");
}

/// Decodes the borrowed input using the runtime's normal unserialize context.
fn unserialize(emitter: &mut Emitter) {
    call_value_helper(emitter, "unserialize");
}

/// Transfers one owned result cell on success, leaving result-out empty on failure.
fn call_value_helper(emitter: &mut Emitter, name: &str) {
    let arg = abi::int_arg_reg_name(emitter.target, 0);
    let output = abi::symbol_scratch_reg(emitter);
    let result = abi::int_result_reg(emitter);
    let fatal = format!("__rt_eval_{name}_no_result");
    let done = format!("__rt_eval_{name}_result");
    abi::emit_load_temporary_stack_slot(emitter, arg, TRY_HANDLER_NATIVE_RECORD_SIZE);
    emitter.bl_c(&format!("__elephc_eval_value_{name}"));
    abi::emit_branch_if_int_result_zero(emitter, &fatal);
    abi::emit_load_temporary_stack_slot(emitter, output, TRY_HANDLER_NATIVE_RECORD_SIZE + 8);
    abi::emit_store_to_address(emitter, result, output, 0);
    abi::emit_load_int_immediate(emitter, result, RuntimeBuiltinStatus::Success as i64);
    abi::emit_jump(emitter, &done);
    emitter.label(&fatal);
    abi::emit_load_int_immediate(emitter, result, RuntimeBuiltinStatus::RuntimeFatal as i64);
    emitter.label(&done);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every runtime dispatch arm must enter its protected callback before calling the boxed helper.
    #[test]
    fn eval_serialization_contains_nested_handle_exceptions_on_every_target() {
        for name in ["linux-x86_64", "linux-aarch64", "macos-aarch64", "ios-arm64", "ios-sim-arm64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_cases(&mut emitter);
            emit_boundaries(&mut emitter);
            let assembly = emitter.output();
            for name in ["serialize", "unserialize"] {
                let protected = format!("__rt_eval_protected_{name}");
                let definition = assembly.find(&format!("{protected}:")).unwrap();
                assert!(assembly[..definition].contains(&protected));
                let body = &assembly[definition..];
                let value = body.find(&target.extern_symbol(&format!("__elephc_eval_value_{name}"))).unwrap();
                let thrown = body.find(&format!("{protected}_throw:")).unwrap();
                assert!(value < thrown);
            }
        }
    }
}
