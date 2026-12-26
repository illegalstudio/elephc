//! Purpose:
//! Contains Magician's PHP diagnostics behind the shared native exception boundary, because a
//! handler installed with `set_error_handler()` may throw.
//!
//! Called from:
//! - `super::emit_eval_value_runtime()` and Magician's `warning()` / `warning_at()` hooks.
//!
//! Key details:
//! - Both entries return the protected status (0 done, 2 pending Throwable); Magician turns the
//!   latter into a throw the evaluated code can catch.
//! - The unprotected bodies stay in the per-target output modules.

use super::*;
use crate::codegen_support::runtime::exceptions::emit_protected_status;
use crate::codegen_support::try_handlers::TRY_HANDLER_SLOT_SIZE;

/// Emits `__elephc_eval_warning_v2(ptr, len)` and `__elephc_eval_warning_at_v2(ptr, len, line)`.
pub(super) fn emit(emitter: &mut Emitter) {
    for (name, body) in [
        ("__elephc_eval_warning_v2", warning_body as fn(&mut Emitter)),
        ("__elephc_eval_warning_at_v2", warning_at_body as fn(&mut Emitter)),
    ] {
        let symbol = emitter.target.extern_symbol(name);
        emit_protected_status(emitter, &symbol, body);
    }
}

/// Reports a diagnostic at the published call site.
fn warning_body(emitter: &mut Emitter) {
    call_with_arguments(emitter, 2, "__rt_eval_warning");
}

/// Reports a diagnostic at an explicit line of a scanned source.
fn warning_at_body(emitter: &mut Emitter) {
    call_with_arguments(emitter, 3, "__rt_eval_warning_at");
}

/// Reloads the retained arguments, calls the unprotected body and answers success.
fn call_with_arguments(emitter: &mut Emitter, count: usize, helper: &str) {
    for index in 0..count {
        let register = abi::int_arg_reg_name(emitter.target, index);
        abi::emit_load_temporary_stack_slot(emitter, register, TRY_HANDLER_SLOT_SIZE + index * 8);
    }
    abi::emit_call_label(emitter, helper);
    let status = abi::int_result_reg(emitter);
    abi::emit_load_int_immediate(emitter, status, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target contains both diagnostics in a protected entry.
    #[test]
    fn every_target_protects_both_diagnostics() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit(&mut emitter);
            let asm = emitter.output();
            for (symbol, helper) in [
                ("__elephc_eval_warning_v2", "__rt_eval_warning"),
                ("__elephc_eval_warning_at_v2", "__rt_eval_warning_at"),
            ] {
                let entry = asm.split_once(&format!("{}:", target.extern_symbol(symbol)));
                let (_, body) = entry.unwrap_or_else(|| panic!("{name}: {symbol}"));
                assert!(body.contains(helper), "{name}: {symbol}");
            }
        }
    }
}
