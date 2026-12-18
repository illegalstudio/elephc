//! Purpose:
//! Emits the `__rt_call_object_destructor` runtime helper: given an object
//! pointer, it looks up the class's PHP `__destruct` method in the
//! `_class_destruct_ptrs` table (indexed by the object's runtime class_id) and
//! invokes it before the object's storage is released.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` (helper definition).
//! - `__rt_object_free_deep` calls `__rt_call_object_destructor` at the top of the
//!   deep-free path, so a destructor runs exactly once when refcount hits zero,
//!   before any property payloads are released.
//! - The collector calls it while graph snapshots keep cyclic peers alive, before sweeping.
//!
//! Key details:
//! - `$this` is passed in the first integer argument register and is borrowed by
//!   the callee (no incref/decref around the call), matching normal method ABI, so
//!   the call cannot double-free the receiver.
//! - An optional eval callback can claim runtime-generic objects that actually
//!   belong to eval-declared classes; when no callback is installed, the helper
//!   follows the original static destructor table path.
//! - Callback status two transfers an owned boxed Throwable after Rust returns.
//!   Native propagation then reaches the collector's bounded handler or PHP's catch.
//! - Re-entrancy guard: before calling the destructor, bit 31 of the 32-bit
//!   refcount is set. A balanced `$tmp = $this;`/scope-exit inside the body then
//!   decrements from `0x8000_0001` back to `0x8000_0000` instead of reaching zero,
//!   so it cannot re-enter the free path and double-free the object. The entry
//!   boundary checks that guard before marking persistent completion in kind bit 14.
//!   Kind bit 17 also marks current GC scan candidates, so it cannot suppress
//!   an ordinary destructor call by itself.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::abi;
use elephc_memoir::values::destructor_header;

/// Emits `__rt_call_object_destructor` for the active target.
/// Input: x0/rdi = object pointer (heap-backed, non-null, an object instance).
/// Output: none. Clobbers scratch registers; preserves the object pointer's
/// memory so the caller can continue the deep-free after the destructor returns.
pub(crate) fn emit_call_object_destructor(emitter: &mut Emitter) {
    emit_eval_throwable(emitter);
    destructor_header::emit_dispatch_guard(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_call_object_destructor_x86_64(emitter);
        return;
    }
    emit_call_object_destructor_aarch64(emitter);
}

/// Emits the ARM64 `__rt_call_object_destructor` helper.
fn emit_call_object_destructor_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: call_object_destructor ---");
    emitter.label_global("__rt_call_object_destructor_body");

    emitter.instruction("cbz x0, __rt_call_object_destructor_ret");             // null receiver → nothing to destruct
    destructor_header::emit_skip_running(emitter, "__rt_call_object_destructor_ret");
    abi::emit_symbol_address(emitter, "x10", "_elephc_eval_dynamic_object_destruct_fn");
    emitter.instruction("ldr x10, [x10]");                                      // x10 = optional eval dynamic destructor callback
    emitter.instruction("cbz x10, __rt_call_object_destructor_static");         // no eval callback installed → use static class table
    destructor_header::emit_mark_running(emitter, true);
    emitter.instruction("sub sp, sp, #32");                                     // allocate an aligned frame for the eval callback
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address before the Rust call
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the object pointer across the callback
    emitter.instruction("str xzr, [sp, #8]");                                   // initialize the owned Throwable output to null
    emitter.instruction("add x1, sp, #8");                                      // pass a writable output slot to the Rust destructor callback
    emitter.instruction("blr x10");                                             // ask eval whether it owns and destructed this object
    emitter.instruction("mov x12, x0");                                         // preserve the eval callback handled flag
    emitter.instruction("ldr x11, [sp, #8]");                                   // recover a transferred Throwable only after Rust has returned
    emitter.instruction("ldr x0, [sp, #0]");                                    // restore the object pointer after the callback
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the eval callback frame
    emitter.instruction("cmp x12, #2");                                         // status two transfers an escaping eval Throwable
    emitter.instruction("b.eq __rt_call_object_destructor_eval_throw");         // propagate only outside the Rust callback frame
    emitter.instruction("cbnz x12, __rt_call_object_destructor_ret");           // eval handled the dynamic object → skip static lookup
    destructor_header::emit_clear_running(emitter);
    emitter.instruction("b __rt_call_object_destructor_static");                // continue ordinary lookup after restoring a missed eval guard
    emitter.label("__rt_call_object_destructor_static");
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x11", "x0");
    // emit_load_symbol_to_reg uses x9 as scratch, so class_id is kept in x11.
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x10", "_class_destruct_count", 0);
    emitter.instruction("cmp x11, x10");                                        // is class_id within the destructor table?
    emitter.instruction("b.hs __rt_call_object_destructor_ret");                // out-of-range class ids have no destructor
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_class_destruct_ptrs");
    emitter.instruction("ldr x10, [x10, x11, lsl #3]");                         // x10 = destructor symbol for this class (or 0)
    emitter.instruction("cbz x10, __rt_call_object_destructor_ret");            // class defines no __destruct → done
    destructor_header::emit_mark_running(emitter, false);
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save frame pointer and return address before the user call
    emitter.instruction("mov x29, sp");                                         // establish the helper frame
    emitter.instruction("blr x10");                                             // invoke <class>::__destruct with x0 = $this (borrowed)
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore frame pointer and return address

    emitter.label("__rt_call_object_destructor_ret");
    emitter.instruction("ret");                                                 // return to __rt_object_free_deep to release the storage
    emitter.label("__rt_call_object_destructor_eval_throw");
    emitter.instruction("mov x0, x11");                                         // transfer the owned boxed Throwable into native propagation
    emitter.instruction("b __rt_throw_boxed_destructor_exception");             // the collector's local handler contains the native throw
}

/// Emits the x86_64 `__rt_call_object_destructor` helper.
fn emit_call_object_destructor_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: call_object_destructor ---");
    emitter.label_global("__rt_call_object_destructor_body");

    emitter.instruction("test rdi, rdi");                                       // null receiver → nothing to destruct
    emitter.instruction("jz __rt_call_object_destructor_ret");                  // skip the lookup for a null object
    destructor_header::emit_skip_running(emitter, "__rt_call_object_destructor_ret");
    abi::emit_symbol_address(emitter, "r10", "_elephc_eval_dynamic_object_destruct_fn");
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // r10 = optional eval dynamic destructor callback
    emitter.instruction("test r10, r10");                                       // is the eval callback installed?
    emitter.instruction("jz __rt_call_object_destructor_static_x86");           // no eval callback installed → use static class table
    destructor_header::emit_mark_running(emitter, true);
    emitter.instruction("push rbp");                                            // align the stack and save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the eval callback frame
    emitter.instruction("sub rsp, 16");                                         // reserve a spill slot for the object pointer
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the object pointer across the callback
    emitter.instruction("mov QWORD PTR [rbp - 16], 0");                         // initialize the owned Throwable output to null
    emitter.instruction("lea rsi, [rbp - 16]");                                 // pass its address as the Rust callback's second argument
    emitter.instruction("call r10");                                            // ask eval whether it owns and destructed this object
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // recover the transferred Throwable after Rust returns normally
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // restore the object pointer after the callback
    emitter.instruction("add rsp, 16");                                         // release the eval callback spill slot
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("cmp rax, 2");                                          // status two transfers an escaping eval Throwable
    emitter.instruction("je __rt_call_object_destructor_eval_throw");           // do not perform native unwinding inside Rust frames
    emitter.instruction("test rax, rax");                                       // did eval handle this dynamic object?
    emitter.instruction("jnz __rt_call_object_destructor_ret");                 // eval handled the dynamic object → skip static lookup
    destructor_header::emit_clear_running(emitter);
    emitter.instruction("jmp __rt_call_object_destructor_static_x86");          // continue static lookup after restoring a missed eval guard
    emitter.label("__rt_call_object_destructor_static_x86");
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "rax", "rdi");
    abi::emit_cmp_reg_to_symbol(emitter, "rax", "_class_destruct_count");       // is class_id within the destructor table?
    emitter.instruction("jae __rt_call_object_destructor_ret");                 // out-of-range class ids have no destructor
    abi::emit_symbol_address(emitter, "r10", "_class_destruct_ptrs");           // r10 = base of the per-class destructor symbol table
    emitter.instruction("mov r10, QWORD PTR [r10 + rax * 8]");                  // r10 = destructor symbol for this class (or 0)
    emitter.instruction("test r10, r10");                                       // class defines no __destruct?
    emitter.instruction("jz __rt_call_object_destructor_ret");                  // nothing to call → done
    destructor_header::emit_mark_running(emitter, false);
    emitter.instruction("push rbp");                                            // align the stack and save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("call r10");                                            // invoke <class>::__destruct with rdi = $this (borrowed)
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer

    emitter.label("__rt_call_object_destructor_ret");
    emitter.instruction("ret");                                                 // return to __rt_object_free_deep to release the storage
    emitter.label("__rt_call_object_destructor_eval_throw");
    emitter.instruction("mov rax, r11");                                        // pass the owned box to native exception propagation
    emitter.instruction("jmp __rt_throw_boxed_destructor_exception");           // the protected collector callback catches the native throw
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Eval callbacks receive a Throwable output slot and return before native propagation begins.
    #[test]
    fn eval_destructor_throw_status_is_handled_after_the_callback_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_call_object_destructor(&mut emitter);
            let asm = emitter.output();
            let (output, callback, status) = match target.arch {
                Arch::AArch64 => ("add x1, sp, #8", "blr x10", "cmp x12, #2"),
                Arch::X86_64 => ("lea rsi, [rbp - 16]", "call r10", "cmp rax, 2"),
            };
            assert!(asm.find(output).unwrap() < asm.find(callback).unwrap(), "{name}");
            assert!(asm.find(callback).unwrap() < asm.find(status).unwrap(), "{name}");
            assert!(asm.find(status).unwrap() < asm.find("__rt_throw_boxed_destructor_exception").unwrap(), "{name}");
        }
    }

    /// Eval Throwable publication retains the payload before consuming its source box.
    #[test]
    fn eval_destructor_throw_transfers_box_ownership_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_eval_throwable(&mut emitter);
            let asm = emitter.output();
            let unbox = asm.find("__rt_mixed_unbox").unwrap();
            let retain = asm.find("__rt_incref").unwrap();
            let retire = asm.find("__rt_decref_mixed").unwrap();
            let publish = asm.find(elephc_memoir::exception_state::ACTIVE_EXCEPTION.symbol()).unwrap();
            let propagate = asm.find("__rt_throw_current").unwrap();
            assert!(unbox < retain && retain < retire, "{name}");
            assert!(retire < publish && publish < propagate, "{name}");
        }
    }
}

/// Publishes an owned eval Throwable box before entering the native exception unwinder.
fn emit_eval_throwable(emitter: &mut Emitter) {
    emitter.label_global("__rt_destructor_throw_mixed");
    elephc_memoir::cleanup_preserve::emit_publish_owned_mixed_exception(emitter);
    abi::emit_jump(emitter, "__rt_throw_current");
}
