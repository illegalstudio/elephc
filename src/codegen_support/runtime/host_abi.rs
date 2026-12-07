//! Purpose:
//! Emits the C-ABI shims and bootstrap that connect the host ABI bridge to the
//! compiled PHP runtime (`__rt_mixed_from_value`, `__rt_mixed_unbox`, refcounts).
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` when
//!   `RuntimeFeatures::host_abi` is selected.
//!
//! Key details:
//! - Every public shim is a C entry: on x86_64 the emitter wraps it with the
//!   SysV callee-saved shim, on AArch64 the body preserves the frame it uses.
//! - The bootstrap builds the versioned hook table on the stack and calls
//!   `elephc_host_abi_install_hooks`, which only exists when the bridge is linked.
//! - Simple boxing shims tail-call `__rt_mixed_from_value`; retain/release call
//!   `__rt_incref`/`__rt_decref_mixed` and return status 0.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// The hook table entries in struct order, with their byte offsets.
const HOOK_ENTRIES: [(&str, usize); 9] = [
    ("__elephc_host_box_null", 8),
    ("__elephc_host_box_bool", 16),
    ("__elephc_host_box_int", 24),
    ("__elephc_host_box_float", 32),
    ("__elephc_host_box_string", 40),
    ("__elephc_host_unbox", 48),
    ("__elephc_host_string_view", 56),
    ("__elephc_host_retain", 64),
    ("__elephc_host_release", 72),
];

/// Emits the host ABI shims and bootstrap for the emitter's target.
pub(crate) fn emit(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 shims and bootstrap.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- host ABI: box null ---");
    emitter.label_global_c_entry("__elephc_host_box_null", 0);
    emitter.instruction("mov x0, #8");                                          // runtime tag 8 = PHP null
    emitter.instruction("mov x1, #0");                                          // null has no low payload
    emitter.instruction("mov x2, #0");                                          // null has no high payload
    emitter.instruction("b __rt_mixed_from_value");                             // box the value and return to the host

    emitter.blank();
    emitter.comment("--- host ABI: box bool ---");
    emitter.label_global_c_entry("__elephc_host_box_bool", 0);
    emitter.instruction("mov x1, x0");                                          // move the bool payload into the value word
    emitter.instruction("mov x0, #3");                                          // runtime tag 3 = PHP bool
    emitter.instruction("mov x2, #0");                                          // bool has no high payload
    emitter.instruction("b __rt_mixed_from_value");                             // box the value and return to the host

    emitter.blank();
    emitter.comment("--- host ABI: box int ---");
    emitter.label_global_c_entry("__elephc_host_box_int", 0);
    emitter.instruction("mov x1, x0");                                          // move the integer into the value word
    emitter.instruction("mov x0, #0");                                          // runtime tag 0 = PHP int
    emitter.instruction("mov x2, #0");                                          // int has no high payload
    emitter.instruction("b __rt_mixed_from_value");                             // box the value and return to the host

    emitter.blank();
    emitter.comment("--- host ABI: box float ---");
    emitter.label_global_c_entry("__elephc_host_box_float", 0);
    emitter.instruction("fmov x1, d0");                                         // move the IEEE-754 bits into the value word
    emitter.instruction("mov x0, #2");                                          // runtime tag 2 = PHP float
    emitter.instruction("mov x2, #0");                                          // float has no high payload
    emitter.instruction("b __rt_mixed_from_value");                             // box the value and return to the host

    emitter.blank();
    emitter.comment("--- host ABI: box string ---");
    emitter.label_global_c_entry("__elephc_host_box_string", 0);
    emitter.instruction("mov x2, x1");                                          // move the length into the high payload word
    emitter.instruction("mov x1, x0");                                          // move the pointer into the low payload word
    emitter.instruction("mov x0, #1");                                          // runtime tag 1 = PHP string
    emitter.instruction("b __rt_mixed_from_value");                             // persist and box the bytes, then return to the host

    emitter.blank();
    emitter.comment("--- host ABI: unbox ---");
    emitter.label_global_c_entry("__elephc_host_unbox", 0);
    emitter.instruction("stp x29, x30, [sp, #-48]!");                           // save the frame and return address
    emitter.instruction("mov x29, sp");                                         // establish the shim frame
    emitter.instruction("stp x1, x2, [sp, #16]");                               // save out_tag and out_lo across the helper call
    emitter.instruction("str x3, [sp, #32]");                                   // save out_hi across the helper call
    emitter.instruction("bl __rt_mixed_unbox");                                 // x0=tag, x1=low, x2=high for the cell
    emitter.instruction("ldp x9, x10, [sp, #16]");                              // reload out_tag and out_lo
    emitter.instruction("str w0, [x9]");                                        // publish the public tag (u32)
    emitter.instruction("str x1, [x10]");                                       // publish the low payload word
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload out_hi
    emitter.instruction("str x2, [x9]");                                        // publish the high payload word
    emitter.instruction("ldp x29, x30, [sp], #48");                             // restore the caller frame and return address
    emitter.instruction("mov x0, #0");                                          // status OK
    emitter.instruction("ret");                                                 // return to the bridge

    emitter.blank();
    emitter.comment("--- host ABI: string view ---");
    emitter.label_global_c_entry("__elephc_host_string_view", 0);
    let not_string = "L_elephc_host_string_view_not_string";
    emitter.instruction("stp x29, x30, [sp, #-48]!");                           // save the frame and return address
    emitter.instruction("mov x29, sp");                                         // establish the shim frame
    emitter.instruction("stp x1, x2, [sp, #16]");                               // save out_ptr and out_len across the helper call
    emitter.instruction("bl __rt_mixed_unbox");                                 // x0=tag, x1=pointer, x2=length
    emitter.instruction("cmp x0, #1");                                          // is the cell a PHP string?
    emitter.instruction(&format!("b.ne {not_string}"));                         // reject every other payload kind
    emitter.instruction("ldp x9, x10, [sp, #16]");                              // reload out_ptr and out_len
    emitter.instruction("str x1, [x9]");                                        // publish the borrowed byte pointer
    emitter.instruction("str x2, [x10]");                                       // publish the byte length
    emitter.instruction("ldp x29, x30, [sp], #48");                             // restore the caller frame and return address
    emitter.instruction("mov x0, #0");                                          // status OK
    emitter.instruction("ret");                                                 // return to the bridge
    emitter.label(&not_string);
    emitter.instruction("ldp x29, x30, [sp], #48");                             // restore the caller frame and return address
    emitter.instruction("mov x0, #7");                                          // status UNSUPPORTED_TYPE
    emitter.instruction("ret");                                                 // return to the bridge

    emitter.blank();
    emitter.comment("--- host ABI: retain ---");
    emitter.label_global_c_entry("__elephc_host_retain", 0);
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save the frame and return address
    emitter.instruction("mov x29, sp");                                         // establish the shim frame
    emitter.instruction("bl __rt_incref");                                      // increment the cell reference count
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the caller frame and return address
    emitter.instruction("mov x0, #0");                                          // status OK
    emitter.instruction("ret");                                                 // return to the bridge

    emitter.blank();
    emitter.comment("--- host ABI: release ---");
    emitter.label_global_c_entry("__elephc_host_release", 0);
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save the frame and return address
    emitter.instruction("mov x29, sp");                                         // establish the shim frame
    emitter.instruction("bl __rt_decref_mixed");                                // release the cell and its payload at zero
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the caller frame and return address
    emitter.instruction("mov x0, #0");                                          // status OK
    emitter.instruction("ret");                                                 // return to the bridge

    emit_aarch64_bootstrap(emitter);
}

/// Emits the AArch64 hook-table bootstrap.
fn emit_aarch64_bootstrap(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- host ABI: bootstrap ---");
    emitter.label_global_c_entry("elephc_host_abi_bootstrap", 0);
    emitter.instruction("stp x29, x30, [sp, #-112]!");                          // save the frame and reserve the 80-byte hook table
    emitter.instruction("mov x29, sp");                                         // establish the bootstrap frame
    emitter.instruction("mov x9, #1");                                          // hook table ABI version 1
    emitter.instruction("str x9, [sp, #16]");                                   // publish version and reserved in one word
    for (symbol, offset) in HOOK_ENTRIES {
        abi::emit_local_symbol_address(emitter, "x9", symbol);
        emitter.instruction(&format!("str x9, [sp, #{}]", 16 + offset));        // publish one hook function pointer
    }
    emitter.instruction("add x0, sp, #16");                                     // pass the hook table to the bridge
    let install = emitter.target.extern_symbol("elephc_host_abi_install_hooks");
    emitter.instruction(&format!("bl {install}"));                              // install the hooks and return the bridge status
    emitter.instruction("ldp x29, x30, [sp], #112");                            // restore the caller frame and return address
    emitter.instruction("ret");                                                 // return the bridge status
}

/// Emits the x86_64 SysV shims and bootstrap.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- host ABI: box null ---");
    emitter.label_global_c_entry("__elephc_host_box_null", 0);
    emitter.instruction("mov rax, 8");                                          // runtime tag 8 = PHP null
    emitter.instruction("xor edi, edi");                                        // null has no low payload
    emitter.instruction("xor esi, esi");                                        // null has no high payload
    emitter.instruction("jmp __rt_mixed_from_value");                          // box the value and return to the host

    emitter.blank();
    emitter.comment("--- host ABI: box bool ---");
    emitter.label_global_c_entry("__elephc_host_box_bool", 0);
    emitter.instruction("mov rax, 3");                                          // runtime tag 3 = PHP bool
    emitter.instruction("xor esi, esi");                                        // bool has no high payload
    emitter.instruction("jmp __rt_mixed_from_value");                          // rdi already carries the bool payload

    emitter.blank();
    emitter.comment("--- host ABI: box int ---");
    emitter.label_global_c_entry("__elephc_host_box_int", 0);
    emitter.instruction("xor eax, eax");                                        // runtime tag 0 = PHP int
    emitter.instruction("xor esi, esi");                                        // int has no high payload
    emitter.instruction("jmp __rt_mixed_from_value");                          // rdi already carries the integer

    emitter.blank();
    emitter.comment("--- host ABI: box float ---");
    emitter.label_global_c_entry("__elephc_host_box_float", 0);
    emitter.instruction("movq rdi, xmm0");                                      // move the IEEE-754 bits into the value word
    emitter.instruction("mov rax, 2");                                          // runtime tag 2 = PHP float
    emitter.instruction("xor esi, esi");                                        // float has no high payload
    emitter.instruction("jmp __rt_mixed_from_value");                          // box the value and return to the host

    emitter.blank();
    emitter.comment("--- host ABI: box string ---");
    emitter.label_global_c_entry("__elephc_host_box_string", 0);
    emitter.instruction("mov rax, 1");                                          // runtime tag 1 = PHP string
    emitter.instruction("jmp __rt_mixed_from_value");                          // rdi=pointer and rsi=length are already in place

    emitter.blank();
    emitter.comment("--- host ABI: unbox ---");
    emitter.label_global_c_entry("__elephc_host_unbox", 0);
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the shim frame
    emitter.instruction("sub rsp, 32");                                         // reserve the out-pointer spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // save out_tag across the helper call
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save out_lo across the helper call
    emitter.instruction("mov QWORD PTR [rbp - 24], rcx");                       // save out_hi across the helper call
    emitter.instruction("mov rax, rdi");                                        // pass the cell in the helper's input register
    emitter.instruction("call __rt_mixed_unbox");                               // rax=tag, rdi=low, rdx=high for the cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload out_tag
    emitter.instruction("mov DWORD PTR [r10], eax");                            // publish the public tag (u32)
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload out_lo
    emitter.instruction("mov QWORD PTR [r10], rdi");                            // publish the low payload word
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload out_hi
    emitter.instruction("mov QWORD PTR [r10], rdx");                            // publish the high payload word
    emitter.instruction("xor eax, eax");                                        // status OK
    emitter.instruction("leave");                                               // release the shim frame
    emitter.instruction("ret");                                                 // return to the bridge

    emitter.blank();
    emitter.comment("--- host ABI: string view ---");
    emitter.label_global_c_entry("__elephc_host_string_view", 0);
    let not_string = "L_elephc_host_string_view_not_string";
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the shim frame
    emitter.instruction("sub rsp, 16");                                         // reserve the out-pointer spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // save out_ptr across the helper call
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save out_len across the helper call
    emitter.instruction("mov rax, rdi");                                        // pass the cell in the helper's input register
    emitter.instruction("call __rt_mixed_unbox");                               // rax=tag, rdi=pointer, rdx=length
    emitter.instruction("cmp rax, 1");                                          // is the cell a PHP string?
    emitter.instruction(&format!("jne {not_string}"));                          // reject every other payload kind
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload out_ptr
    emitter.instruction("mov QWORD PTR [r10], rdi");                            // publish the borrowed byte pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload out_len
    emitter.instruction("mov QWORD PTR [r10], rdx");                            // publish the byte length
    emitter.instruction("xor eax, eax");                                        // status OK
    emitter.instruction("leave");                                               // release the shim frame
    emitter.instruction("ret");                                                 // return to the bridge
    emitter.label(&not_string);
    emitter.instruction("mov eax, 7");                                          // status UNSUPPORTED_TYPE
    emitter.instruction("leave");                                               // release the shim frame
    emitter.instruction("ret");                                                 // return to the bridge

    emitter.blank();
    emitter.comment("--- host ABI: retain ---");
    emitter.label_global_c_entry("__elephc_host_retain", 0);
    emitter.instruction("mov rax, rdi");                                        // pass the cell in the helper's input register
    emitter.instruction("sub rsp, 8");                                          // keep the stack aligned at the helper call
    emitter.instruction("call __rt_incref");                                    // increment the cell reference count
    emitter.instruction("add rsp, 8");                                          // drop the alignment slot
    emitter.instruction("xor eax, eax");                                        // status OK
    emitter.instruction("ret");                                                 // return to the bridge

    emitter.blank();
    emitter.comment("--- host ABI: release ---");
    emitter.label_global_c_entry("__elephc_host_release", 0);
    emitter.instruction("mov rax, rdi");                                        // pass the cell in the helper's input register
    emitter.instruction("sub rsp, 8");                                          // keep the stack aligned at the helper call
    emitter.instruction("call __rt_decref_mixed");                              // release the cell and its payload at zero
    emitter.instruction("add rsp, 8");                                          // drop the alignment slot
    emitter.instruction("xor eax, eax");                                        // status OK
    emitter.instruction("ret");                                                 // return to the bridge

    emit_x86_64_bootstrap(emitter);
}

/// Emits the x86_64 hook-table bootstrap.
fn emit_x86_64_bootstrap(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- host ABI: bootstrap ---");
    emitter.label_global_c_entry("elephc_host_abi_bootstrap", 0);
    emitter.instruction("sub rsp, 88");                                         // reserve the 80-byte hook table plus alignment
    emitter.instruction("mov QWORD PTR [rsp], 1");                              // publish version and reserved in one word
    for (symbol, offset) in HOOK_ENTRIES {
        abi::emit_local_symbol_address(emitter, "rax", symbol);
        emitter.instruction(&format!("mov QWORD PTR [rsp + {offset}], rax"));   // publish one hook function pointer
    }
    emitter.instruction("mov rdi, rsp");                                        // pass the hook table to the bridge
    let install = emitter.target.extern_symbol("elephc_host_abi_install_hooks");
    emitter.instruction(&format!("call {install}"));                            // install the hooks and return the bridge status
    emitter.instruction("add rsp, 88");                                         // release the hook table
    emitter.instruction("ret");                                                 // return the bridge status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;
    use crate::codegen_support::runtime_features::RuntimeFeatures;
    use std::fs;
    use std::process::Command;

    /// The generated shims and bootstrap name every hook on both supported architectures.
    #[test]
    fn emits_every_hook_and_bootstrap_on_both_architectures() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit(&mut emitter);
            let asm = emitter.output();
            for (symbol, _) in HOOK_ENTRIES {
                assert!(asm.contains(&format!("{symbol}:")), "{name}: missing {symbol}");
            }
            assert!(
                asm.contains("__rt_mixed_from_value"),
                "{name}: boxing shims must tail-call the runtime boxer"
            );
            assert!(
                asm.contains("__rt_mixed_unbox"),
                "{name}: inspection shims must call the runtime unboxer"
            );
            assert!(
                asm.contains("elephc_host_abi_bootstrap:"),
                "{name}: missing bootstrap"
            );
            assert!(
                asm.contains("elephc_host_abi_install_hooks"),
                "{name}: bootstrap must call the bridge installer"
            );
        }
    }

    /// The full runtime with the host ABI enabled must assemble on every supported target.
    #[test]
    fn full_runtime_with_host_abi_assembles_for_every_target() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("host-abi-runtime-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("scratch must be creatable");
        let features = RuntimeFeatures {
            host_abi: true,
            ..RuntimeFeatures::none()
        };
        for (name, triple) in [
            ("macos-aarch64", "arm64-apple-macos11"),
            ("ios-arm64", "arm64-apple-ios13.0"),
            ("ios-sim-arm64", "arm64-apple-ios13.0-simulator"),
            ("linux-aarch64", "aarch64-linux-gnu"),
            ("linux-x86_64", "x86_64-linux-gnu"),
        ] {
            let target = Target::parse(name).unwrap();
            let runtime = crate::codegen::generate_runtime_with_features_pic(
                65_536,
                target,
                features,
                false,
            );
            let source = dir.join(format!("{name}.s"));
            fs::write(&source, runtime).expect("runtime assembly must be writable");
            let output = Command::new("clang")
                .args(["-target", triple, "-c"])
                .arg(&source)
                .arg("-o")
                .arg(source.with_extension("o"))
                .output()
                .expect("failed to spawn clang");
            assert!(
                output.status.success(),
                "{name}: host ABI runtime failed to assemble:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
