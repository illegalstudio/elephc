//! Purpose:
//! Delivers framed mbstring parameter diagnostics through the runtime's stderr/suppression path.
//!
//! Called from:
//! - The protected MbInvokeHostV1 diagnostic callback.
//!
//! Key details:
//! - The coordinator provides validated PHP warning/deprecation levels and binary message bytes.
//! - Prefix and message are buffered as fragments before one complete warning dispatch.
//! - The PHP error handler runs before the next argument conversion.

use elephc_memoir::protected_callback::ProtectedCallbackFrame;
use super::*;

/// Emits the diagnostic body inside an already installed protected callback frame.
pub(super) fn body(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::AArch64 {
        ProtectedCallbackFrame::emit_load_argument(emitter, 1, "x9");
        emitter.instruction("cmp x9, #8192");                                   // deprecations use their own PHP message prefix
        emitter.instruction("b.eq __rt_mbstring_diagnostic_deprecated");        // select the deprecation prefix before writing the payload
        abi::emit_symbol_address(emitter, "x1", "_mbstring_warning_prefix");
        emitter.instruction("mov x2, #9");                                      // include the complete Warning prefix and trailing space
        emitter.instruction("b __rt_mbstring_diagnostic_prefix");               // share binary message delivery across diagnostic levels
        emitter.label("__rt_mbstring_diagnostic_deprecated");
        abi::emit_symbol_address(emitter, "x1", "_mbstring_deprecated_prefix");
        emitter.instruction("mov x2, #12");                                     // include the complete Deprecated prefix and trailing space
        emitter.label("__rt_mbstring_diagnostic_prefix");
        emitter.instruction("bl __rt_diag_warning_fragment");                   // buffer the warning prefix for one PHP handler invocation
        emitter.instruction(&format!("ldp x1, x2, [sp, #{}]", ProtectedCallbackFrame::ARG2.bytes())); // recover the original diagnostic bytes and length
        emitter.instruction("bl __rt_diag_warning_fragment");                   // append binary payload before dispatching the warning
        abi::emit_symbol_address(emitter, "x1", "_mbstring_diagnostic_newline");
        emitter.instruction("mov x2, #1");                                      // terminate the complete diagnostic with exactly one newline
        emitter.instruction("bl __rt_diag_warning");                            // finish delivery before any later argument conversion
    } else {
        emitter.instruction(&format!("cmp QWORD PTR [rsp + {}], 8192", ProtectedCallbackFrame::ARG1.bytes())); // distinguish the validated diagnostic level
        emitter.instruction("je __rt_mbstring_diagnostic_deprecated");          // select PHP's deprecation prefix
        abi::emit_symbol_address(emitter, "rdi", "_mbstring_warning_prefix");
        emitter.instruction("mov esi, 9");                                      // include the Warning prefix and its trailing space
        emitter.instruction("jmp __rt_mbstring_diagnostic_prefix");             // share binary payload delivery across levels
        emitter.label("__rt_mbstring_diagnostic_deprecated");
        abi::emit_symbol_address(emitter, "rdi", "_mbstring_deprecated_prefix");
        emitter.instruction("mov esi, 12");                                     // include the Deprecated prefix and its trailing space
        emitter.label("__rt_mbstring_diagnostic_prefix");
        emitter.instruction("call __rt_diag_warning_fragment");                 // buffer the prefix for one PHP handler invocation
        ProtectedCallbackFrame::emit_load_argument(emitter, 2, "rdi");
        ProtectedCallbackFrame::emit_load_argument(emitter, 3, "rsi");
        emitter.instruction("call __rt_diag_warning_fragment");                 // append the complete binary message before dispatch
        abi::emit_symbol_address(emitter, "rdi", "_mbstring_diagnostic_newline");
        emitter.instruction("mov esi, 1");                                      // terminate the complete diagnostic with one newline
        emitter.instruction("call __rt_diag_warning");                          // complete delivery inside the protected callback boundary
    }
}
