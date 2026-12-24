//! Purpose:
//! Emits the `__rt_callable_closure_copy` runtime helper that turns an existing callable
//! descriptor into the Closure object `Closure::fromCallable()` and `$callable(...)` return.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`, for the callable factory
//!   lowering in `crate::codegen::lower_inst::callables`.
//!
//! Key details:
//! - A descriptor with an object handle already is a Closure: PHP returns that same object, so
//!   the helper only retains it.
//! - Any other descriptor is an implicit string or array callable, an invokable object converted
//!   to a callable, or an eval callback adapter (an eval closure, invokable object or function
//!   name). PHP wraps it in a new Closure, so the helper copies the header and every capture slot
//!   into a fresh descriptor with its own handle, retains the captures descriptor release will
//!   drop, clears the `CALLABLE_DESC_ORIGIN_*` flags and turns an `ObjectInvoke` kind back into
//!   the instance-method call it performs.
//! - A descriptor with an owned string or a reference capture would need a deep copy, so it is
//!   retained unchanged. No callable a factory receives has one.
//! - The caller rejects a missing descriptor (null or the in-band null sentinel) first.

use crate::codegen_support::callable_descriptor::{
    CALLABLE_DESC_KIND_INSTANCE_METHOD, CALLABLE_DESC_KIND_MASK, CALLABLE_DESC_KIND_OBJECT_INVOKE,
    CALLABLE_DESC_ORIGIN_ARRAY, CALLABLE_DESC_ORIGIN_STRING,
};
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use elephc_memoir::callables::{capture_copy, layout::{self as callable_layout, DescriptorField}};
use elephc_memoir::callables::storage::{
    ObjectHandle, emit_allocate_initialized_descriptor_from_result_size,
    emit_copy_runtime_header,
};

/// Emits `__rt_callable_closure_copy` for the active target.
///
/// Input: `x0`/`rax` = a non-null callable descriptor. Output: `x0`/`rax` = an owned descriptor
/// that is a PHP Closure object (see the module notes).
pub(crate) fn emit_callable_closure_copy(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_callable_closure_copy_x86_64(emitter);
        return;
    }
    let origin = CALLABLE_DESC_ORIGIN_STRING | CALLABLE_DESC_ORIGIN_ARRAY;
    emitter.blank();
    emitter.comment("--- runtime: callable closure copy ---");
    emitter.label_global("__rt_callable_closure_copy");
    emitter.instruction("sub sp, sp, #48");                                     // reserve source, count, result and index slots
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address across helper calls
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the source descriptor
    emitter.instruction("bl __rt_object_handle_of");                            // x0 = the descriptor's object handle, 0 for none
    emitter.instruction("cbz x0, __rt_callable_closure_copy_shape");            // without identity it is no Closure yet

    // -- an existing Closure, or a shape this helper does not copy: share it --
    emitter.label("__rt_callable_closure_copy_retain");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the source descriptor
    elephc_memoir::reference_count::retain(emitter);                                      // the result is one more owner of the same descriptor
    emitter.instruction("ldr x0, [sp, #0]");                                    // return the shared descriptor
    emitter.instruction("b __rt_callable_closure_copy_return");                 // skip the copy

    capture_copy::emit_copy_shape(emitter);

    // -- allocate the Closure with its own object handle --
    emitter.label("__rt_callable_closure_copy_alloc");
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the capture count
    callable_layout::emit_runtime_descriptor_size(emitter, "x0", "x10");
    emit_allocate_initialized_descriptor_from_result_size(emitter, ObjectHandle::Public);
    emitter.instruction("str x0, [sp, #16]");                                   // save the new descriptor
    emitter.instruction("ldr x1, [sp, #0]");                                    // x1 = source descriptor
    emit_copy_runtime_header(emitter, "x0", "x1", "x2");

    // -- the Closure is no string, array or invokable object --
    callable_layout::emit_load_kind(emitter, "x2", "x0");
    emitter.instruction(&format!("mov x4, #{origin}"));                         // the string and array origin flags
    emitter.instruction("bic x2, x2, x4");                                      // drop the recorded string or array origin
    emitter.instruction(&format!("and x3, x2, #{CALLABLE_DESC_KIND_MASK}"));    // x3 = descriptor kind
    emitter.instruction(&format!("cmp x3, #{CALLABLE_DESC_KIND_OBJECT_INVOKE}")); // does it stand for an invokable object?
    emitter.instruction("b.ne __rt_callable_closure_copy_kind");                // other kinds already name their call
    emitter.instruction("sub x2, x2, x3");                                      // clear the invokable-object kind
    emitter.instruction(&format!("add x2, x2, #{CALLABLE_DESC_KIND_INSTANCE_METHOD}")); // the Closure calls the receiver's __invoke method
    emitter.label("__rt_callable_closure_copy_kind");
    callable_layout::emit_store_descriptor_field(
        emitter,
        "x2",
        "x0",
        DescriptorField::Kind,
    );

    capture_copy::emit_copy_and_retain(emitter);

    emitter.label("__rt_callable_closure_copy_return");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // tear down the helper frame
    emitter.instruction("ret");                                                 // return the owned Closure descriptor
}

/// Emits the Linux x86_64 `__rt_callable_closure_copy` helper (mirror of the AArch64 path).
fn emit_callable_closure_copy_x86_64(emitter: &mut Emitter) {
    let origin = CALLABLE_DESC_ORIGIN_STRING | CALLABLE_DESC_ORIGIN_ARRAY;
    emitter.blank();
    emitter.comment("--- runtime: callable closure copy (x86_64) ---");
    emitter.label_global("__rt_callable_closure_copy");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("sub rsp, 32");                                         // reserve source, count, result and index slots
    emitter.instruction("mov [rsp], rax");                                      // save the source descriptor
    emitter.instruction("call __rt_object_handle_of");                          // rax = the descriptor's object handle, 0 for none
    emitter.instruction("test rax, rax");                                       // does the descriptor already have identity?
    emitter.instruction("jz __rt_callable_closure_copy_shape");                 // without identity it is no Closure yet

    // -- an existing Closure, or a shape this helper does not copy: share it --
    emitter.label("__rt_callable_closure_copy_retain");
    emitter.instruction("mov rax, [rsp]");                                      // reload the source descriptor
    elephc_memoir::reference_count::retain(emitter);                                    // the result is one more owner of the same descriptor
    emitter.instruction("mov rax, [rsp]");                                      // return the shared descriptor
    emitter.instruction("jmp __rt_callable_closure_copy_return");               // skip the copy

    capture_copy::emit_copy_shape(emitter);

    // -- allocate the Closure with its own object handle --
    emitter.label("__rt_callable_closure_copy_alloc");
    emitter.instruction("mov r10, [rsp+8]");                                    // reload the capture count
    callable_layout::emit_runtime_descriptor_size(emitter, "rax", "r10");
    emit_allocate_initialized_descriptor_from_result_size(emitter, ObjectHandle::Public);
    emitter.instruction("mov [rsp+16], rax");                                   // save the new descriptor
    emitter.instruction("mov r9, [rsp]");                                       // r9 = source descriptor
    emit_copy_runtime_header(emitter, "rax", "r9", "rdx");

    // -- the Closure is no string, array or invokable object --
    callable_layout::emit_load_kind(emitter, "rdx", "rax");
    emitter.instruction(&format!("and rdx, {}", !origin as i64));               // drop the recorded string or array origin
    emitter.instruction("mov rcx, rdx");                                        // copy the kind word
    emitter.instruction(&format!("and rcx, {CALLABLE_DESC_KIND_MASK}"));        // rcx = descriptor kind
    emitter.instruction(&format!("cmp rcx, {CALLABLE_DESC_KIND_OBJECT_INVOKE}")); // does it stand for an invokable object?
    emitter.instruction("jne __rt_callable_closure_copy_kind");                 // other kinds already name their call
    emitter.instruction("sub rdx, rcx");                                        // clear the invokable-object kind
    emitter.instruction(&format!("add rdx, {CALLABLE_DESC_KIND_INSTANCE_METHOD}")); // the Closure calls the receiver's __invoke method
    emitter.label("__rt_callable_closure_copy_kind");
    callable_layout::emit_store_descriptor_field(
        emitter,
        "rdx",
        "rax",
        DescriptorField::Kind,
    );

    capture_copy::emit_copy_and_retain(emitter);

    emitter.label("__rt_callable_closure_copy_return");
    emitter.instruction("mov rsp, rbp");                                        // tear down the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the owned Closure descriptor
}

/// Emits `__rt_callable_closure_from_owned`: [`emit_callable_closure_copy`] for a descriptor the
/// caller owns, which it then releases. Input and output as for `__rt_callable_closure_copy`;
/// the result is the caller's only new owner whether the copy is fresh or the same Closure.
pub(crate) fn emit_callable_closure_from_owned(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: callable closure from an owned descriptor ---");
    emitter.label_global("__rt_callable_closure_from_owned");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("push rbp");                                        // save the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the helper frame
        emitter.instruction("sub rsp, 16");                                     // reserve the source and result slots
        emitter.instruction("mov [rsp], rax");                                  // save the owned source descriptor
        emitter.instruction("call __rt_callable_closure_copy");                 // rax = the Closure for the source
        emitter.instruction("mov [rsp+8], rax");                                // save the Closure
        emitter.instruction("mov rax, [rsp]");                                  // reload the owned source descriptor
        emitter.instruction("call __rt_callable_descriptor_release");           // drop the caller's owner of the source
        emitter.instruction("mov rax, [rsp+8]");                                // return the Closure
        emitter.instruction("mov rsp, rbp");                                    // tear down the helper frame
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
        emitter.instruction("ret");                                             // return the owned Closure descriptor
        return;
    }
    emitter.instruction("sub sp, sp, #32");                                     // reserve the source and result slots
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address across helper calls
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the owned source descriptor
    emitter.instruction("bl __rt_callable_closure_copy");                       // x0 = the Closure for the source
    emitter.instruction("str x0, [sp, #8]");                                    // save the Closure
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the owned source descriptor
    emitter.instruction("bl __rt_callable_descriptor_release");                 // drop the caller's owner of the source
    emitter.instruction("ldr x0, [sp, #8]");                                    // return the Closure
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // tear down the helper frame
    emitter.instruction("ret");                                                 // return the owned Closure descriptor
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Every target copies a non-Closure into a fresh handle-bearing descriptor and clears origins.
    #[test]
    fn test_callable_closure_copy_acquires_a_handle_and_clears_origin() {
        for target in [Target::new(Platform::MacOS, Arch::AArch64), Target::new(Platform::Linux, Arch::X86_64)] {
            let mut emitter = Emitter::new(target);
            emit_callable_closure_copy(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_callable_closure_copy:"), "{target:?}");
            assert!(asm.contains("__rt_object_handle_of"), "{target:?}");
            assert!(asm.contains("__rt_object_handle_acquire"), "{target:?}");
            assert!(asm.contains("__rt_callable_closure_copy_retain:"), "{target:?}");
        }
    }
}
