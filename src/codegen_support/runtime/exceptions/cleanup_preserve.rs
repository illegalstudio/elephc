//! Purpose:
//! Completes one frame-local cleanup while preserving the exception already being unwound.
//!
//! Called from:
//! - Exceptional PHP frame callbacks through the shared typed ABI cleanup helpers.
//!
//! Key details:
//! - C arguments are a unary release entry and its owned payload.
//! - Destructor exceptions join the active chain and never escape this cleanup call.
//! - The integer result reports whether this cleanup caught a new throw.
//! - A payload with another owner skips the boundary: dropping one of several owners runs no PHP.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const FRAME: usize = 64;
const ENTRY: usize = 8;
const PAYLOAD: usize = 16;
const PENDING: usize = 24;
const CAUGHT: usize = 32;

/// Emits a bounded release that republishes the accumulated Throwable and returns its caught flag.
pub fn emit_cleanup_preserve_exception(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_cleanup_preserve_exception");
    abi::emit_frame_prologue(emitter, FRAME);
    for (index, offset) in [ENTRY, PAYLOAD].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    abi::emit_load_symbol_to_reg(emitter, result, "_exc_value", 0);
    abi::store_at_offset(emitter, result, PENDING);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), ENTRY);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 1), PAYLOAD);
    abi::emit_frame_slot_address(emitter, abi::int_arg_reg_name(emitter.target, 2), PENDING);
    abi::emit_call_label(emitter, "__rt_cleanup_invoke");
    abi::store_at_offset(emitter, result, CAUGHT);
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::load_at_offset(emitter, result, CAUGHT);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Emits the release entry used for heap owners that are usually not the last one.
///
/// Arguments match `__rt_cleanup_preserve_exception`. A payload that another owner still holds
/// cannot reach a destructor, so its release entry is only a refcount decrement: it runs here
/// without the `setjmp` boundary and reports no caught throw. A last owner, a released block
/// and a non-heap word all tail-jump to the bounded release. Only valid for release entries
/// whose work on a shared payload is that decrement (`__rt_decref_{object,array,hash,mixed}`).
pub fn emit_cleanup_preserve_exception_unless_shared(emitter: &mut Emitter) {
    let payload = abi::int_arg_reg_name(emitter.target, 1);
    emitter.blank();
    emitter.label_global("__rt_cleanup_preserve_exception_unless_shared");
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- only a live heap block has a readable owner count --
            abi::emit_symbol_address(emitter, "x9", "_heap_buf");
            emitter.instruction("cmp x1, x9");                                  // is the payload below the managed heap?
            emitter.instruction("b.lo __rt_cleanup_unless_shared_bounded");     // null and static words keep the bounded release
            abi::emit_symbol_address(emitter, "x10", "_heap_off");
            emitter.instruction("ldr x10, [x10]");                              // load the live heap extent
            emitter.instruction("add x10, x9, x10");                            // compute the live heap end
            emitter.instruction("cmp x1, x10");                                 // is the payload at or past the heap end?
            emitter.instruction("b.hs __rt_cleanup_unless_shared_bounded");     // out-of-heap words, the null sentinel included, stay bounded
            // -- another owner remains, so no PHP code can run --
            emitter.instruction("ldr w9, [x1, #-12]");                          // load the owner count from the uniform heap header
            emitter.instruction("cmp w9, #1");                                  // is this the last owner, or an already released block?
            emitter.instruction("b.ls __rt_cleanup_unless_shared_bounded");     // destruction and heap diagnostics need the bounded release
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // retain the caller across the plain decrement
            emitter.instruction("mov x29, sp");                                 // establish the helper frame
            emitter.instruction("mov x9, x0");                                  // keep the release entry while installing its argument
            emitter.instruction("mov x0, x1");                                  // pass the payload in the native unary register
            emitter.instruction("blr x9");                                      // drop this owner
            emitter.instruction("mov x0, #0");                                  // report that no throw was caught
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore the caller
            emitter.instruction("ret");                                         // return without touching the pending exception
        }
        Arch::X86_64 => {
            // -- only a live heap block has a readable owner count --
            abi::emit_symbol_address(emitter, "r10", "_heap_buf");
            emitter.instruction("cmp rsi, r10");                                // is the payload below the managed heap?
            emitter.instruction("jbe __rt_cleanup_unless_shared_bounded");      // null and static words keep the bounded release
            abi::emit_symbol_address(emitter, "r11", "_heap_off");
            emitter.instruction("mov r11, QWORD PTR [r11]");                    // load the live heap extent
            emitter.instruction("add r11, r10");                                // compute the live heap end
            emitter.instruction("cmp rsi, r11");                                // is the payload at or past the heap end?
            emitter.instruction("jae __rt_cleanup_unless_shared_bounded");      // out-of-heap words, the null sentinel included, stay bounded
            // -- another owner remains, so no PHP code can run --
            emitter.instruction("cmp DWORD PTR [rsi - 12], 1");                 // is this the last owner, or an already released block?
            emitter.instruction("jbe __rt_cleanup_unless_shared_bounded");      // destruction and heap diagnostics need the bounded release
            emitter.instruction("push rbp");                                    // retain the caller and align the stack for the call
            emitter.instruction("mov rbp, rsp");                                // establish the helper frame
            emitter.instruction(&format!("mov rax, {payload}"));                // pass the payload in the native unary register
            emitter.instruction("call rdi");                                    // drop this owner
            emitter.instruction("xor eax, eax");                                // report that no throw was caught
            emitter.instruction("pop rbp");                                     // restore the caller
            emitter.instruction("ret");                                         // return without touching the pending exception
        }
    }
    emitter.label("__rt_cleanup_unless_shared_bounded");
    abi::emit_jump(emitter, "__rt_cleanup_preserve_exception");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every ABI republishes the pending chain and returns the independent newly-caught flag.
    #[test]
    fn frame_cleanup_preserves_the_pending_chain_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_cleanup_preserve_exception(&mut emitter);
            let arch = emitter.target.arch;
            let asm = emitter.output();
            let invoke = asm.find("__rt_cleanup_invoke").unwrap();
            let publish = asm.rfind("_exc_value").unwrap();
            let (caught_store, caught_reload) = match arch {
                crate::codegen_support::platform::Arch::AArch64 => (
                    "stur x0, [x29, #-32]",
                    "ldur x0, [x29, #-32]",
                ),
                crate::codegen_support::platform::Arch::X86_64 => {
                    (
                        "mov QWORD PTR [rbp - 32], rax",
                        "mov rax, QWORD PTR [rbp - 32]",
                    )
                }
            };
            let save = asm.find(caught_store).unwrap();
            let reload = asm.rfind(caught_reload).unwrap();
            assert!(asm.find("_exc_value").unwrap() < invoke, "{name}");
            assert!(invoke < save && save < publish && publish < reload, "{name}");
            assert!(!asm.contains("__rt_throw_current"), "{name}");
        }
    }

    /// A shared payload only loses one owner, while every other word keeps the bounded release.
    #[test]
    fn shared_owner_release_stays_outside_the_exception_boundary_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_cleanup_preserve_exception_unless_shared(&mut emitter);
            let arch = emitter.target.arch;
            let asm = emitter.output();
            let (owners, only_last_is_bounded, plain_call) = match arch {
                Arch::AArch64 => ("ldr w9, [x1, #-12]", "b.ls __rt_cleanup_unless_shared_bounded", "blr x9"),
                Arch::X86_64 => ("cmp DWORD PTR [rsi - 12], 1", "jbe __rt_cleanup_unless_shared_bounded", "call rdi"),
            };
            let load = asm.find(owners).unwrap_or_else(|| panic!("{name}: {asm}"));
            let branch = load + asm[load..].find(only_last_is_bounded).unwrap_or_else(|| panic!("{name}: {asm}"));
            let call = asm.find(plain_call).unwrap_or_else(|| panic!("{name}: {asm}"));
            assert!(load < branch && branch < call, "{name}: {asm}");
            for absent in ["_exc_value", "setjmp", "__rt_cleanup_invoke"] {
                assert!(!asm.contains(absent), "{name}: {absent} on the shared path:\n{asm}");
            }
        }
    }
}
