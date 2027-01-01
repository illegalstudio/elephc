//! Purpose:
//! Installs and separates the native storage of runtime-backed SPL container objects.
//! Covers the four builtin containers and every class that extends one of them.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//! - Generic object allocation and clone paths, compiled and by name.
//!
//! Key details:
//! - The per-class `_class_spl_storage` byte selects the storage: 0 is none, 1 is a fixed
//!   array, and `SPL_STORAGE_KIND_LIST + mode` is a list with that default iterator mode.
//! - Storage is installed at allocation, so a subclass constructor that never calls
//!   `parent::__construct()` still owns a usable, empty container.
//! - Container helpers mutate storage in place, so a clone must own a separate array.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

use super::{
    SPL_DLL_INITIAL_CAPACITY, SPL_DLL_ITER_INDEX_OFFSET, SPL_DLL_ITER_MODE_OFFSET,
    SPL_DLL_STORAGE_OFFSET, SPL_STORAGE_KIND_FIXED, SPL_STORAGE_KIND_LIST,
};

/// Emits the storage installation and clone-separation helpers for the current target.
pub(crate) fn emit_native_storage_runtime(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: spl native storage ---");
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_init_aarch64(emitter);
            emit_separate_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_init_x86_64(emitter);
            emit_separate_x86_64(emitter);
        }
    }
}

/// Emits `__rt_spl_storage_init` on ARM64: x0 = freshly zeroed object, returned in x0.
/// Classes without native storage return unchanged; containers receive an empty Mixed array,
/// and lists also receive their class's default iterator mode.
fn emit_init_aarch64(emitter: &mut Emitter) {
    emitter.label_global("__rt_spl_storage_init");
    emitter.instruction("ldr x9, [x0]");                                        // load the runtime class id of the new object
    abi::emit_symbol_address(emitter, "x10", "_class_spl_storage");
    emitter.instruction("ldrb w9, [x10, x9]");                                  // load the native storage kind of this class
    emitter.instruction("cbz w9, __rt_spl_storage_init_none");                  // ordinary classes own no native storage
    emitter.instruction("sub sp, sp, #32");                                     // reserve the object, storage-kind and frame spill slots
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the storage installation frame
    emitter.instruction("stp x0, x9, [sp]");                                    // save the object and its storage kind across the allocation
    emitter.instruction(&format!("mov x0, #{}", SPL_DLL_INITIAL_CAPACITY));     // initial list storage capacity
    emitter.instruction(&format!("cmp x9, #{}", SPL_STORAGE_KIND_FIXED));       // is this a fixed array?
    emitter.instruction("csel x0, xzr, x0, eq");                                // fixed arrays start without any slot
    emitter.instruction("mov x1, #8");                                          // each storage slot holds one Mixed pointer
    emitter.instruction("bl __rt_array_new");                                   // allocate the empty owned storage array
    emitter.instruction("ldr x10, [x0, #-8]");                                  // load the storage packed kind word
    emitter.instruction("orr x10, x10, #0x700");                                // mark the storage as an array of Mixed cells
    emitter.instruction("str x10, [x0, #-8]");                                  // persist the Mixed value_type tag
    emitter.instruction("ldp x11, x9, [sp]");                                   // reload the object and its storage kind
    emitter.instruction(&format!("str x0, [x11, #{}]", SPL_DLL_STORAGE_OFFSET)); // object.storage = empty Mixed array
    emitter.instruction(&format!("subs x9, x9, #{}", SPL_STORAGE_KIND_LIST));   // recover the default iterator mode of a list class
    emitter.instruction("b.lt __rt_spl_storage_init_done");                     // fixed arrays have no iterator state
    emitter.instruction(&format!("str xzr, [x11, #{}]", SPL_DLL_ITER_INDEX_OFFSET)); // iterator index starts at zero
    emitter.instruction(&format!("str x9, [x11, #{}]", SPL_DLL_ITER_MODE_OFFSET)); // seed the default iterator mode of the class
    emitter.label("__rt_spl_storage_init_done");
    emitter.instruction("mov x0, x11");                                         // return the initialized object
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the storage installation frame
    emitter.label("__rt_spl_storage_init_none");
    emitter.instruction("ret");                                                 // return the object pointer
}

/// Emits `__rt_spl_storage_init` on x86_64: rdi = freshly zeroed object, returned in rax.
/// Classes without native storage return unchanged; containers receive an empty Mixed array,
/// and lists also receive their class's default iterator mode.
fn emit_init_x86_64(emitter: &mut Emitter) {
    emitter.label_global("__rt_spl_storage_init");
    emitter.instruction("mov rax, rdi");                                        // return the object unchanged unless it owns native storage
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the runtime class id of the new object
    abi::emit_symbol_address(emitter, "r11", "_class_spl_storage");
    emitter.instruction("movzx r10d, BYTE PTR [r11 + r10]");                    // load the native storage kind of this class
    emitter.instruction("test r10d, r10d");                                     // does this class own native storage?
    emitter.instruction("jz __rt_spl_storage_init_none");                       // ordinary classes own no native storage
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the storage installation frame
    emitter.instruction("sub rsp, 16");                                         // reserve the object and storage-kind spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the object across the allocation
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // save the storage kind across the allocation
    emitter.instruction(&format!("mov edi, {}", SPL_DLL_INITIAL_CAPACITY));     // initial list storage capacity
    emitter.instruction("xor r11d, r11d");                                      // fixed arrays start without any slot
    emitter.instruction(&format!("cmp r10d, {}", SPL_STORAGE_KIND_FIXED));      // is this a fixed array?
    emitter.instruction("cmove edi, r11d");                                     // select the empty capacity for a fixed array
    emitter.instruction("mov esi, 8");                                          // each storage slot holds one Mixed pointer
    emitter.instruction("call __rt_array_new");                                 // allocate the empty owned storage array
    emitter.instruction("or QWORD PTR [rax - 8], 0x700");                       // mark the storage as an array of Mixed cells
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the object
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the storage kind
    emitter.instruction(&format!("mov QWORD PTR [r11 + {}], rax", SPL_DLL_STORAGE_OFFSET)); // object.storage = empty Mixed array
    emitter.instruction(&format!("sub r10, {}", SPL_STORAGE_KIND_LIST));        // recover the default iterator mode of a list class
    emitter.instruction("jl __rt_spl_storage_init_done");                       // fixed arrays have no iterator state
    emitter.instruction(&format!("mov QWORD PTR [r11 + {}], 0", SPL_DLL_ITER_INDEX_OFFSET)); // iterator index starts at zero
    emitter.instruction(&format!("mov QWORD PTR [r11 + {}], r10", SPL_DLL_ITER_MODE_OFFSET)); // seed the default iterator mode of the class
    emitter.label("__rt_spl_storage_init_done");
    emitter.instruction("mov rax, r11");                                        // return the initialized object
    emitter.instruction("leave");                                               // release the storage installation frame
    emitter.label("__rt_spl_storage_init_none");
    emitter.instruction("ret");                                                 // return the object pointer
}

/// Emits `__rt_spl_storage_separate` on ARM64: x0 = clone whose slots were copied and retained.
/// Replaces the storage array it shares with its source by an independent copy that shares
/// only the element cells, and rewinds a list the way PHP's clone handler does.
fn emit_separate_aarch64(emitter: &mut Emitter) {
    emitter.label_global("__rt_spl_storage_separate");
    emitter.instruction("ldr x9, [x0]");                                        // load the runtime class id of the clone
    abi::emit_symbol_address(emitter, "x10", "_class_spl_storage");
    emitter.instruction("ldrb w9, [x10, x9]");                                  // load the native storage kind of this class
    emitter.instruction("cbz w9, __rt_spl_storage_separate_none");              // ordinary classes share no native storage
    emitter.instruction("sub sp, sp, #32");                                     // reserve the clone, storage and frame spill slots
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the storage separation frame
    emitter.instruction("str x0, [sp]");                                        // save the clone across the array copy
    emitter.instruction(&format!("cmp x9, #{}", SPL_STORAGE_KIND_LIST));        // does the clone carry list iterator state?
    emitter.instruction("b.lt __rt_spl_storage_separate_copy");                 // fixed arrays have no iterator state
    emitter.instruction(&format!("str xzr, [x0, #{}]", SPL_DLL_ITER_INDEX_OFFSET)); // a cloned list starts at its first element
    emitter.label("__rt_spl_storage_separate_copy");
    emitter.instruction(&format!("ldr x0, [x0, #{}]", SPL_DLL_STORAGE_OFFSET)); // load the storage shared with the source object
    emitter.instruction("str x0, [sp, #8]");                                    // keep the shared storage for its release
    emitter.instruction("bl __rt_array_clone_shallow");                         // copy the storage and retain every element cell
    emitter.instruction("ldr x9, [sp]");                                        // reload the clone
    emitter.instruction(&format!("str x0, [x9, #{}]", SPL_DLL_STORAGE_OFFSET)); // give the clone its own storage
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the shared storage
    emitter.instruction("bl __rt_decref_any");                                  // release the reference the slot copy retained
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the storage separation frame
    emitter.label("__rt_spl_storage_separate_none");
    emitter.instruction("ret");                                                 // return with the clone independent of its source
}

/// Emits `__rt_spl_storage_separate` on x86_64: rdi = clone whose slots were copied and retained.
/// Replaces the storage array it shares with its source by an independent copy that shares
/// only the element cells, and rewinds a list the way PHP's clone handler does.
fn emit_separate_x86_64(emitter: &mut Emitter) {
    emitter.label_global("__rt_spl_storage_separate");
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the runtime class id of the clone
    abi::emit_symbol_address(emitter, "r11", "_class_spl_storage");
    emitter.instruction("movzx r10d, BYTE PTR [r11 + r10]");                    // load the native storage kind of this class
    emitter.instruction("test r10d, r10d");                                     // does this class own native storage?
    emitter.instruction("jz __rt_spl_storage_separate_none");                   // ordinary classes share no native storage
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the storage separation frame
    emitter.instruction("sub rsp, 16");                                         // reserve the clone and shared-storage spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the clone across the array copy
    emitter.instruction(&format!("cmp r10d, {}", SPL_STORAGE_KIND_LIST));       // does the clone carry list iterator state?
    emitter.instruction("jl __rt_spl_storage_separate_copy");                   // fixed arrays have no iterator state
    emitter.instruction(&format!("mov QWORD PTR [rdi + {}], 0", SPL_DLL_ITER_INDEX_OFFSET)); // a cloned list starts at its first element
    emitter.label("__rt_spl_storage_separate_copy");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rdi + {}]", SPL_DLL_STORAGE_OFFSET)); // load the storage shared with the source object
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // keep the shared storage for its release
    emitter.instruction("call __rt_array_clone_shallow");                       // copy the storage and retain every element cell
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the clone
    emitter.instruction(&format!("mov QWORD PTR [r11 + {}], rax", SPL_DLL_STORAGE_OFFSET)); // give the clone its own storage
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the shared storage
    emitter.instruction("call __rt_decref_any");                                // release the reference the slot copy retained
    emitter.instruction("leave");                                               // release the storage separation frame
    emitter.label("__rt_spl_storage_separate_none");
    emitter.instruction("ret");                                                 // return with the clone independent of its source
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits both helpers and reads the per-class storage table.
    #[test]
    fn native_storage_helpers_exist_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_native_storage_runtime(&mut emitter);
            let asm = emitter.output();
            for symbol in ["__rt_spl_storage_init", "__rt_spl_storage_separate"] {
                assert!(asm.contains(&format!("{symbol}:")), "{name}: missing {symbol}");
            }
            assert_eq!(asm.matches("__rt_array_new").count(), 1, "{name}");
            assert_eq!(asm.matches("__rt_array_clone_shallow").count(), 1, "{name}");
            assert_eq!(asm.matches("__rt_decref_any").count(), 1, "{name}");
            assert!(asm.matches("_class_spl_storage").count() >= 2, "{name}");
        }
    }
}
