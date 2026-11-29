//! Purpose:
//! Emits the `__rt_mixed_write_stdout`, `__rt_mixed_write_stdout_done` runtime helper assembly for mixed write stdout.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Mixed helpers use boxed tag/payload cells; tag constants and ownership rules are shared with type checking and codegen.
//! - Every scalar branch routes its terminal write through `__rt_stdout_write` (not a raw `write` syscall) so `--web`
//!   output capture applies: echoing a boxed `Mixed` value reaches the response body instead of the worker's stdout.
//! - Indexed and associative arrays emit PHP's warning and the fixed `Array` text.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::{abi, platform::Arch};

/// Emits the `__rt_mixed_write_stdout` runtime helper for the active target.
///
/// Takes a boxed `Mixed` pointer in `x0` (ARM64) or `rax` (x86_64) and dispatches
/// on the runtime tag to write the appropriate scalar representation to stdout.
/// Handles null, bool, int, float, array, resource, and string payloads; objects and
/// callables remain owned by their higher-level string-context dispatcher.
/// Each branch funnels its (pointer, length) into the shared emit tail, which calls
/// `__rt_stdout_write` so the `--web` capture indirection sees the bytes.
pub fn emit_mixed_write_stdout(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_mixed_write_stdout_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: mixed_write_stdout ---");
    emitter.label_global("__rt_mixed_write_stdout");

    emitter.instruction("sub sp, sp, #16");                                     // allocate a small frame so nested helper calls can preserve x30
    emitter.instruction("str x30, [sp]");                                       // save the caller return address before any nested bl instructions
    emitter.instruction("bl __rt_mixed_deref");                                 // print the current value held by a reference wrapper
    emitter.instruction("cbz x0, __rt_mixed_write_stdout_done");                // null mixed pointers print nothing
    elephc_memoir::layout::emit_load_mixed_tag(emitter, "x9", "x0");
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::NULL);
    emitter.instruction("b.eq __rt_mixed_write_stdout_done");                   // null prints nothing
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::BOOL);
    emitter.instruction("b.eq __rt_mixed_write_stdout_bool");                   // booleans need PHP echo semantics
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::INT);
    emitter.instruction("b.eq __rt_mixed_write_stdout_int");                    // integers print via itoa
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::RESOURCE);
    emitter.instruction("b.eq __rt_mixed_write_stdout_resource");               // resources print with PHP's Resource id marker
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::FLOAT);
    emitter.instruction("b.eq __rt_mixed_write_stdout_float");                  // floats print via ftoa
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::INDEXED_ARRAY);
    emitter.instruction("b.eq __rt_mixed_write_stdout_array");                  // arrays warn and print PHP's fixed Array text
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::ASSOC_ARRAY);
    emitter.instruction("b.eq __rt_mixed_write_stdout_array");                  // hashes share PHP's array stringification
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::STRING);
    emitter.instruction("b.ne __rt_mixed_write_stdout_done");                   // non-scalar boxed payloads print nothing for echo
    elephc_memoir::layout::emit_load_mixed_pair(emitter, "x1", "x2", "x0");
    emitter.instruction("b __rt_mixed_write_stdout_emit");                      // emit the boxed string through the capture-aware tail

    emitter.label("__rt_mixed_write_stdout_bool");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emitter.instruction("cbz x0, __rt_mixed_write_stdout_done");                // false prints an empty string
    emitter.instruction("bl __rt_itoa");                                        // true prints as integer 1 (string in x1/x2)
    emitter.instruction("b __rt_mixed_write_stdout_emit");                      // emit the converted bool through the capture-aware tail

    emitter.label("__rt_mixed_write_stdout_int");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emitter.instruction("bl __rt_itoa");                                        // convert the boxed integer to a decimal string (x1/x2)
    emitter.instruction("b __rt_mixed_write_stdout_emit");                      // emit the converted integer through the capture-aware tail

    emitter.label("__rt_mixed_write_stdout_resource");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emitter.instruction("bl __rt_resource_write_stdout");                       // print the resource marker through the shared (capture-aware) helper
    emitter.instruction("b __rt_mixed_write_stdout_done");                      // restore x30 and return after printing the boxed resource

    emitter.label("__rt_mixed_write_stdout_array");
    emitter.instruction("bl __rt_sprintf_warn_array_to_string");                // emit PHP's suppressible array-to-string warning
    abi::emit_symbol_address(emitter, "x1", "_iterable_array_str");
    emitter.instruction("mov x2, #5");                                          // pass the fixed Array byte length to the write tail
    emitter.instruction("b __rt_mixed_write_stdout_emit");                      // print the fixed Array text through capture-aware output

    emitter.label("__rt_mixed_write_stdout_float");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x9", "x0");
    emitter.instruction("fmov d0, x9");                                         // move the boxed float bits into the FP return register
    super::emit_nan_string_coercion_probe(emitter, "__rt_mixed_write_stdout_float_no_nan");
    emitter.instruction("bl __rt_ftoa");                                        // convert the boxed float to a printable string (x1/x2)
    emitter.instruction("b __rt_mixed_write_stdout_emit");                      // emit the converted float through the capture-aware tail

    emitter.label("__rt_mixed_write_stdout_emit");
    emitter.instruction("mov x0, x1");                                          // capture-aware write: move the string pointer into x0
    emitter.instruction("mov x1, x2");                                          // and the string length into x1 per __rt_stdout_write's ABI
    emitter.instruction("bl __rt_stdout_write");                                // route through the capture indirection (response buffer in --web)

    emitter.label("__rt_mixed_write_stdout_done");
    emitter.instruction("ldr x30, [sp]");                                       // restore the caller return address after any nested helper calls
    emitter.instruction("add sp, sp, #16");                                     // deallocate the mixed-write frame
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the x86_64 Linux variant of `__rt_mixed_write_stdout`.
///
/// Takes a boxed `Mixed` pointer in `rax` and dispatches on the runtime tag to write
/// scalar values to stdout. Each branch funnels its (pointer, length) into the shared
/// emit tail, which calls `__rt_stdout_write` (not a raw `write` syscall) so the `--web`
/// capture indirection applies. Preserves `rbp` and 16-byte alignment for nested calls.
fn emit_mixed_write_stdout_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_write_stdout ---");
    emitter.label_global("__rt_mixed_write_stdout");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before any nested helper calls
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base so nested calls stay 16-byte aligned
    emitter.instruction("call __rt_mixed_deref");                               // print the current value held by a reference wrapper
    emitter.instruction("test rax, rax");                                       // null mixed pointers print nothing
    emitter.instruction("je __rt_mixed_write_stdout_done");                     // skip printing when the mixed value is absent
    elephc_memoir::layout::emit_load_mixed_tag(emitter, "r10", "rax");
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::NULL);
    emitter.instruction("je __rt_mixed_write_stdout_done");                     // null prints nothing
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::BOOL);
    emitter.instruction("je __rt_mixed_write_stdout_bool");                     // booleans need PHP echo semantics
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::INT);
    emitter.instruction("je __rt_mixed_write_stdout_int");                      // integers print through the shared integer-to-string helper
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::RESOURCE);
    emitter.instruction("je __rt_mixed_write_stdout_resource");                 // resources print with PHP's Resource id marker
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::FLOAT);
    emitter.instruction("je __rt_mixed_write_stdout_float");                    // floats print through the shared float-to-string helper
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::INDEXED_ARRAY);
    emitter.instruction("je __rt_mixed_write_stdout_array");                    // arrays warn and print PHP's fixed Array text
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::ASSOC_ARRAY);
    emitter.instruction("je __rt_mixed_write_stdout_array");                    // hashes share PHP's array stringification
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::STRING);
    emitter.instruction("jne __rt_mixed_write_stdout_done");                    // non-scalar boxed payloads print nothing for echo
    elephc_memoir::layout::emit_load_mixed_pair(emitter, "rax", "rdx", "rax");
    emitter.instruction("jmp __rt_mixed_write_stdout_emit");                    // emit the boxed string through the capture-aware tail

    emitter.label("__rt_mixed_write_stdout_bool");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
    emitter.instruction("test rax, rax");                                       // false prints an empty string under PHP echo semantics
    emitter.instruction("je __rt_mixed_write_stdout_done");                     // skip output entirely when the boxed bool is false
    emitter.instruction("call __rt_itoa");                                      // true prints as integer 1 (pointer in rax, length in rdx)
    emitter.instruction("jmp __rt_mixed_write_stdout_emit");                    // emit the converted bool through the capture-aware tail

    emitter.label("__rt_mixed_write_stdout_int");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
    emitter.instruction("call __rt_itoa");                                      // convert the boxed integer to a decimal string (pointer rax, length rdx)
    emitter.instruction("jmp __rt_mixed_write_stdout_emit");                    // emit the converted integer through the capture-aware tail

    emitter.label("__rt_mixed_write_stdout_resource");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
    emitter.instruction("call __rt_resource_write_stdout");                     // print the resource marker through the shared (capture-aware) helper
    emitter.instruction("jmp __rt_mixed_write_stdout_done");                    // return after printing the boxed resource payload

    emitter.label("__rt_mixed_write_stdout_array");
    emitter.instruction("call __rt_sprintf_warn_array_to_string_x64");          // emit PHP's suppressible array-to-string warning
    abi::emit_symbol_address(emitter, "rax", "_iterable_array_str");
    emitter.instruction("mov edx, 5");                                          // pass the fixed Array byte length to the write tail
    emitter.instruction("jmp __rt_mixed_write_stdout_emit");                    // print the fixed Array text through capture-aware output

    emitter.label("__rt_mixed_write_stdout_float");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "r10", "rax");
    emitter.instruction("movq xmm0, r10");                                      // move the boxed float bits into the standard x86_64 float argument register
    super::emit_nan_string_coercion_probe(emitter, "__rt_mixed_write_stdout_float_no_nan_linux_x86_64");
    emitter.instruction("call __rt_ftoa");                                      // convert the boxed float to a printable string (pointer rax, length rdx)
    emitter.instruction("jmp __rt_mixed_write_stdout_emit");                    // emit the converted float through the capture-aware tail

    emitter.label("__rt_mixed_write_stdout_emit");
    emitter.instruction("mov rdi, rax");                                        // capture-aware write: move the string pointer into the first arg register
    emitter.instruction("mov rsi, rdx");                                        // move the string length into the second arg register
    emitter.instruction("call __rt_stdout_write");                              // route through the capture indirection (response buffer in --web)

    emitter.label("__rt_mixed_write_stdout_done");
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning from the mixed echo helper
    emitter.instruction("ret");                                                 // return to the caller after the mixed echo path completes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Emits the mixed stdout helper for one supported target.
    fn emit_for(target: Target) -> String {
        let mut emitter = Emitter::new(target);
        emit_mixed_write_stdout(&mut emitter);
        emitter.output()
    }

    /// Verifies both target families warn and print boxed indexed and associative arrays.
    #[test]
    fn test_mixed_write_stdout_dispatches_array_tags_on_both_targets() {
        let arm64 = emit_for(Target::new(Platform::MacOS, Arch::AArch64));
        assert!(arm64.contains("cmp x9, #4\n    b.eq __rt_mixed_write_stdout_array"));
        assert!(arm64.contains("cmp x9, #5\n    b.eq __rt_mixed_write_stdout_array"));
        assert!(arm64.contains("bl __rt_sprintf_warn_array_to_string"));
        assert!(arm64.contains("_iterable_array_str"));

        let x64 = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        assert!(x64.contains("cmp r10, 4\n    je __rt_mixed_write_stdout_array"));
        assert!(x64.contains("cmp r10, 5\n    je __rt_mixed_write_stdout_array"));
        assert!(x64.contains("call __rt_sprintf_warn_array_to_string_x64"));
        assert!(x64.contains("_iterable_array_str"));
    }
}
