//! Purpose:
//! Invokes PHP error handlers with exception-safe suspension of the active registration.
//!
//! Called from:
//! - AOT trigger lowering and the eval error-handler bridge.
//!
//! Key details:
//! - A native cleanup activation restores suspended ownership during unwinding.
//! - A callback-installed replacement survives; otherwise the old handler is restored.

use elephc_memoir::handler_owners;

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Reports whether the active PHP error handler is registered for E_WARNING.
pub(super) fn emit_has_warning_handler(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let (result, scratch) = if arm { ("x0", "x14") } else { ("rax", "r11") };
    let name = emitter.target.extern_symbol("elephc_runtime_has_warning_handler");
    emitter.label_global(&name);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_php_error_handler_callable", 0);
    if arm {
        emitter.instruction("cbz x14, __rt_has_warning_handler_done");          // leave the result false without a registered handler
        abi::emit_load_symbol_to_reg(emitter, scratch, "_php_error_handler_mask", 0);
        emitter.instruction("tst x14, #2");                                     // test the E_WARNING bit in the active mask
        emitter.instruction("cset x0, ne");                                     // return a normalized predicate
    } else {
        emitter.instruction("test r11, r11");                                   // check for a registered handler
        emitter.instruction("jz __rt_has_warning_handler_done");                // leave the result false when none is installed
        abi::emit_load_symbol_to_reg(emitter, scratch, "_php_error_handler_mask", 0);
        emitter.instruction("test r11, 2");                                     // test the E_WARNING bit in the active mask
        emitter.instruction("setne al");                                        // preserve the cleared upper bits of the result
    }
    emitter.label("__rt_has_warning_handler_done");
    emitter.instruction("ret");                                                 // return whether E_WARNING would dispatch to PHP
}

/// Invokes a PHP handler while preserving the diagnostic location of this caller.
pub(super) fn emit_error_handler_invoke(emitter: &mut Emitter) {
    handler_owners::emit_error_handler_invoke(
        emitter, ["_php_diagnostic_file", "_php_diagnostic_file_len"],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// Every target publishes a cleanup activation and restores suspended owners.
    #[test]
    fn error_handler_invocation_has_unwind_cleanup_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_error_handler_invoke(&mut emitter);
            let asm = emitter.output();
            for symbol in [
                "__rt_error_handler_invoke:", "__rt_error_handler_restore:",
                elephc_memoir::exception_state::CALL_FRAME_CHAIN.symbol(), "__rt_callable_descriptor_release",
                "_php_error_handler_context_release",
            ] {
                assert!(asm.contains(symbol), "missing {symbol} for {target:?}");
            }
        }
    }
}
